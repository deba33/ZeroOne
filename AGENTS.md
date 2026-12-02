# AGENTS.md: instructions for AI coding agents

You are working on **ZeroOne**, an offline Windows desktop planner (ToDo kanban, Reminders, Pomodoro) written in Rust with GPUI via GPUI Kit. Read this whole file before making changes. Human-facing guidelines are in [`CONTRIBUTING.md`](CONTRIBUTING.md); this file is the authoritative rule set for agents.

## Hard rules

1. **No network access in the app.** Never add HTTP clients, telemetry, crash reporting, update checks, cloud sync or accounts.
2. **Design first.** Do not invent or restyle UI on your own. If a task needs UI that isn't specified, ask the user for the design (or propose one and wait for approval) before writing code.
3. **Theme:**
   - Obsidian-dark only. Never add a light theme or theme switching.
   - Accent `#8A5CF5`. Red is never a theme or accent color; the only red is the *Urgent* priority dot.
   - Bahnschrift, square corners (no rounded containers), native title bar.
   - Use the palette constants in `src/ui/theme.rs`.
4. **Ask before outward-facing actions.** Do not push, open PRs, create releases, or delete branches unless the user explicitly asks.
5. **Never commit personal data:** names, emails, absolute user paths, the SQLite database, exported backups, screenshots. Commits must use a GitHub *noreply* author email. `.designs/`, `.tmp/` and `graphify-out/` are private and git-ignored; keep them that way.
6. **Don't run the GUI app to "preview" it** unless the user asks. Verify with `cargo check` and `cargo test`, then tell the user the command to run (`cargo run`).

## Codebase navigation: graphify

This project uses [graphify](https://github.com/safishamsi/graphify) to keep a knowledge graph of the code (modules, types, call relationships, communities). Use it to orient yourself before large or cross-cutting changes instead of reading every file.

1. **Check whether it is available:** run `graphify --help`. Claude Code users may also have the `/graphify` skill.
2. **If it is available:**
   - If `graphify-out/graph.json` doesn't exist yet, build it with `graphify update .` (code only, no LLM or API key needed).
   - Before changing something, query it: `graphify query "<question>"`, `graphify explain "<Symbol>"`, `graphify path "<A>" "<B>"`. Read `graphify-out/GRAPH_REPORT.md` for the big picture.
   - After code changes, refresh it with `graphify update .`.
   - `graphify-out/` is git-ignored. Never commit it.
3. **If it is not available,** don't install it yourself. Tell the human owner it's recommended and give them these steps, then continue without it:
   ```powershell
   # needs Python's `uv` (or use `pipx install graphifyy`)
   uv tool install graphifyy
   graphify install --platform claude   # optional: adds the /graphify skill to Claude Code
   graphify update .                     # build the graph for this repo
   ```
   For other agents, `graphify install --platform <name>` supports e.g. `codex`, `cursor`, `gemini`, `aider`. See `graphify --help`.

## Verify every change

```powershell
cargo check   # must produce zero warnings
cargo test    # all tests must pass
```

Report results honestly. If you couldn't verify something visually, say so.

## Architecture

| Path | Responsibility |
|---|---|
| `src/model.rs` | Plain data types (`Todo`, `Subtask`, `Reminder`, `PocketItem`, `Settings`, …) and pure helpers (time parsing, recurrence, URLs) |
| `src/habit.rs` | `Habit` / `HabitTick` and the habit rules: ranges, late ticks (after noon next day, worth 0.75), strict completion, streaks, graph levels, daily reminder timing |
| `src/db.rs` | In-memory SQLite: schema, migrations (`SCHEMA_VERSION`), CRUD, `apply_backup`; every write re-saves the encrypted vault |
| `src/crypto.rs` | Argon2id key derivation, XChaCha20-Poly1305 sealed file format, atomic writes, password strength |
| `src/vault.rs` | Encrypted database file: first-run setup (incl. migrating the old plain `zeroone.db`), unlock |
| `src/export.rs` | Versioned JSON backup (`BACKUP_SCHEMA_VERSION`); exported encrypted as `.zob` |
| `src/store.rs` | `Store` entity: single source of truth, scheduler tick (timer, reminders, tray) |
| `src/pomodoro.rs` | Pure Pomodoro state machine |
| `src/assets.rs` | Icon asset source (`ExtraIcons`) |
| `src/platform/` | Windows integration: toasts, tray, autostart, single instance |
| `src/ui/` | Views: `root`, `todos_view`, `task_modal`, `reminders_view`, `pomodoro_view`, `habits_view` + `habit_modal`, `pocket_view` + `pocket_modal`, `settings_view`, `security_view` (create password / unlock), shared `calendar`, `theme` |

Views observe the `Store` and mutate it only through `Store` methods. Keep business logic out of views when it can live in `model`/`store` with a unit test.

## GPUI / GPUI Kit pitfalls (learned the hard way)

- **Duplicate style refinements panic.** Calling `.hover(…)` twice on one element crashes with `hover style already set`. Merge into a single `.hover(|s| s.a().b())`. The same applies to `.active(…)`.
- **Icons outside the default set render blank, silently.** Add every new `IconName::X` to `ExtraIcons` in `src/assets.rs`. The test `every_icon_used_in_source_is_bundled` enforces this.
- **Stock `Button` / `Switch` ignore the theme** (e.g. white text on white). Build controls with `div`/`h_flex` in the app style. See `button()` / `switch()` in `settings_view.rs` and the helpers in `ui/mod.rs`.
- **Name clash:** GPUI exports its own `Priority`. In files that glob-import `gpui_kit::*`, import `crate::model::Priority` explicitly.
- **`#[test]` clash:** `use super::*` in a module that glob-imports `gpui_kit::*` pulls in GPUI's `test` macro. In test modules, import the specific items you need.
- **Overlays:** dropdowns inside a modal must use `deferred(…).with_priority(n)` with `n` higher than the modal overlay (2), or they draw behind it.
- **Rust 2024 `impl Trait` capture:** helper fns that return `impl IntoElement` and take `cx` keep `cx` borrowed. Return `AnyElement` when the result is stored before more `cx` use.

## Data rules

- Schema changes: add a `if version < N` block in `Db::migrate`, bump `SCHEMA_VERSION`, and add a test that migrates an older database (see `migrates_v1_todos`).
- Backup changes: bump `BACKUP_SCHEMA_VERSION`, keep `Backup::normalized` able to upgrade older files, add an import test (see `imports_v1_backup`).
- Timestamps are Unix seconds (UTC); convert to local time only for display. Task dates are `NaiveDate`, times are minutes after midnight.

## Encryption rules (do not weaken)

- **Nothing user-related is written to disk unencrypted.** The database only reaches disk through `Db::persist` (sealed with `VAULT_MAGIC`); backups only as `.zob` (sealed with `BACKUP_MAGIC`). Never add plain exports, debug dumps, logs of task data, or `VACUUM INTO` plain copies.
- **Every `Db` method that writes must end with `self.persist()`**, or the change is lost on restart.
- **No password recovery, no backdoor, no stored or cached password/key on disk** (no "remember me", no DPAPI key cache). A forgotten password means the data is gone; that is intended.
- **Argon2 runs off the UI thread** (`cx.background_executor().spawn`), since it takes about 0.5 s by design. Don't lower `KdfParams::DEFAULT`; use `KdfParams::TEST` only in tests.
- Don't change the sealed file header layout without a new magic (`ZOVAULT2` / `ZOBACKP2`) and a migration path for the old one, with tests.
- Before the first unlock, `Store` holds an empty scratch `Db` that is never saved. Don't let any code path write user data before `Store::attach_db`.

## Behavior rules worth preserving

- Kanban cards sort by priority (Urgent → Relaxed), then time, then creation.
- Checking the first subtask moves a *To Do* task to *In Progress*. Nothing ever moves a task to *Done* automatically.
- Unfinished tasks from earlier days trigger a one-time carry-over prompt; "No" marks them `carry_declined`.
- Weeks run Sunday → Saturday.
- Habits: "Track for" is at least 7 days; future days can't be ticked; a tick made after noon the next day is late (orange, worth 0.75); only all-on-time is *Completed*; anything less asks Restart / Skip. Habit reminders are derived from the habit (not stored as `Reminder` rows) and skip ticked days.
- Pocket: never fetch links or read file contents (file items are a path only). No built-in categories; texts are capped at 100,000 characters.
- Closing the window hides to the tray when a tray icon exists.

## Commits and PRs

- Small, focused commits; imperative subject line; explain *why* in the body.
- Fill in `.github/pull_request_template.md`.
- Do not bypass hooks or force-push shared branches.

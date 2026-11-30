# Contributing to ZeroOne

Thanks for your interest! ZeroOne is a personal, offline desktop planner. Its scope and design are curated by the maintainer, so the smoothest path for any change is:

1. **Open an issue first** describing the bug or idea. For UI changes, include a sketch or mockup.
2. Wait for a 👍 on the direction, then send a pull request.

Small, focused PRs (one fix or feature each) are much easier to review than large ones.

> Using an AI coding agent? Point it at [`AGENTS.md`](AGENTS.md); it contains the same rules written as instructions.

---

## Principles

These are non-negotiable and a PR that breaks them won't be merged:

- **Fully offline.** No network calls, accounts, analytics or telemetry. All data stays in the local SQLite file.
- **Lightweight.** Prefer the standard library and the existing dependencies. Every new crate needs a reason.
- **One look.** Obsidian-dark only, no light theme.
  - Accent is Obsidian purple `#8A5CF5`.
  - Red is never a theme color (it only marks the *Urgent* priority dot).
  - Font is Bahnschrift, corners are square, and the app uses the native Windows title bar.
- **Design first.** UI changes are agreed on (mockup or design) *before* they are coded.

---

## Development setup

Requirements (Windows 10/11):

- [Rust](https://rustup.rs) stable, MSVC toolchain
- Visual Studio Build Tools with *MSVC x64/x86 build tools* and the *Windows 11 SDK*

```powershell
cargo run            # debug build with a console for logs
cargo test           # unit tests
cargo check          # must finish with no warnings
cargo fmt            # format before committing
```

The first build compiles GPUI and takes several minutes.

---

## Code guidelines

- **State lives in `Store`** (`src/store.rs`). Views read from it and call its methods; they don't touch the database directly.
- **UI colors come from `src/ui/theme.rs`.** Don't hard-code new colors in views.
- **Use the app's own controls.** Buttons, switches, chips and dropdowns are drawn with plain `div`s in the app style. The component library's stock `Button` and `Switch` don't follow the theme.
- **Icons:** any `IconName::…` that isn't in GPUI Kit's default set must be added to `ExtraIcons` in `src/assets.rs`. The test `every_icon_used_in_source_is_bundled` fails otherwise. Without this the icon silently renders blank.
- **GPUI gotcha:** calling `.hover(…)` (or `.active(…)`) twice on the same element panics at runtime ("hover style already set"). Combine the styles into one call.
- **Database changes** need a new migration step in `Db::migrate` (bump `SCHEMA_VERSION`) and a test that upgrades an old database.
- **Backup format changes** bump `BACKUP_SCHEMA_VERSION` in `src/export.rs`. Older backups must still import, with a test for it.
- Add or update unit tests for logic you change (`model`, `db`, `export`, `pomodoro`, `store` helpers).

---

## Pull requests

- Branch from `master`, keep the PR focused, and fill in the PR template.
- `cargo test` passes and `cargo check` shows **no warnings**.
- For UI changes, attach before/after screenshots.
- Write commit messages in the imperative ("Add weekly view"). Explain *why* in the body when it isn't obvious.
- Don't commit personal data: real names, emails, local paths, your database or exported backups. Use GitHub's private *noreply* email for commits.

---

## License of contributions

By submitting a contribution, you agree that it is licensed under the project's [PolyForm Noncommercial License 1.0.0](LICENSE.md), and that the maintainer may also offer it to others under separate commercial license terms.

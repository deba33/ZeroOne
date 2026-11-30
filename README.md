# ZeroOne

A small, fast, **fully offline** desktop planner for Windows — to-dos, reminders and a Pomodoro timer in one obsidian-dark window.

Built in **Rust** with **[GPUI](https://gpui.rs)** (the GPU-accelerated UI framework behind the Zed editor), so it starts instantly and stays light on memory — no Electron, no browser engine, no account, no cloud.

---

## Features

### ✅ ToDo
- **Daily kanban** — *To Do · In Progress · Done* columns for any day, cards auto-sorted by priority (then time).
- **Weekly view** — seven Sun → Sat columns with compact cards; drag a card to another day to reschedule it, click a day header to open that day.
- **Five priorities** — Relaxed, Low, Medium, High, Urgent, shown as a colored stripe on each card.
- **Optional time and reminder** per task (*at task time*, *5 / 15 / 30 min* or *1 hour before*).
- **Subtasks** — just a name and a checkbox. Ticking the first one moves a card to *In Progress*; nothing ever moves to *Done* on its own.
- **Drag & drop** between columns, **double-click** to edit, **right-click** for Edit / Start Pomodoro / Delete.
- **Carry-over** — unfinished tasks from earlier days? ZeroOne asks once whether to bring them to today.

### ⏰ Reminders
- Timeline of upcoming reminders grouped by day, with live countdowns and the *next up* one highlighted.
- Repeat **once, daily, on weekdays, weekly or every N minutes**, with an optional note.
- Task reminders from ToDo show up here too, with a link back to the task.
- Native **Windows notifications**, even while the app sits in the tray; missed reminders fire once at next start.

### 🍅 Pomodoro
- Focus / short break / long break cycle with a big timer, progress bar and cycle tracker.
- Link the timer to a task — finished focus sessions are counted on the task.
- **Today** panel with focus stats and a session log; timer lengths and auto-start right next to the timer.

### 🖥️ App
- Lives in the **system tray** (closing the window hides it); optional **start with Windows**.
- Single instance — launching it again brings the existing window forward.
- **Export / import** a versioned JSON backup (merge or replace) for reinstalls or moving PCs.

---

## Your data stays on your PC

There is no server, login or telemetry. Everything lives in one SQLite file:

```
%APPDATA%\ZeroOne\data\zeroone.db
```

**Settings → Your data** shows the exact path, opens the folder, and exports / imports backups. Replacing data on import first saves a `.bak` copy of the database next to it.

---

## Building from source

**Requirements (Windows 10/11)**
- [Rust](https://rustup.rs) (stable, MSVC toolchain): `winget install Rustlang.Rustup`
- Visual Studio **Build Tools** with *MSVC x64/x86 build tools* and the *Windows 11 SDK*

```powershell
git clone https://github.com/deba33/ZeroOne.git
cd ZeroOne

cargo run              # debug build (keeps a console for logs)
cargo run --release    # optimized build, no console window
cargo test             # unit tests
```

The first build compiles GPUI and takes several minutes; later builds are incremental. The release binary ends up at `target\release\zeroone.exe`.

---

## Project layout

```
src/
├── main.rs            app start-up: single instance, window, tray, theme
├── model.rs           tasks, subtasks, reminders, settings, time helpers
├── db.rs              SQLite schema + migrations, CRUD, backup apply
├── export.rs          versioned JSON backup format
├── store.rs           app state: tasks, reminders, timer, scheduler, tray
├── pomodoro.rs        Pomodoro state machine
├── assets.rs          bundled icon set
├── platform/          Windows bits: toasts, tray, autostart, single instance
└── ui/
    ├── root.rs            tab bar + page switching
    ├── todos_view.rs      daily kanban + weekly view
    ├── task_modal.rs      add / edit task (with subtasks)
    ├── reminders_view.rs  reminders timeline + add / edit panel
    ├── pomodoro_view.rs   timer, working-on, today panel
    ├── settings_view.rs   general toggles, backup
    ├── calendar.rs        shared month calendar dropdown
    └── theme.rs           obsidian-dark palette
```

**Tech:** Rust 2024 · GPUI + [GPUI Kit](https://github.com/longbridge/gpui-kit) · SQLite (`rusqlite`, bundled) · `tray-icon` · WinRT toast notifications.

---

## Roadmap

Phase 1 (ToDo, Reminders, Pomodoro) is complete. Ideas for later phases are welcome as issues.

---

## License

ZeroOne is released under the [PolyForm Noncommercial License 1.0.0](LICENSE.md).

- ✅ **Free** for personal use, study, hobby projects, and use by charities, schools and public-research or government bodies.
- ✅ You may **modify** it and **share** your changes for noncommercial purposes, as long as you include the license and its `Required Notice` line.
- ❌ **Commercial use**, including use inside a company or in a paid product or service, needs a separate commercial license. Ask by [opening an issue](https://github.com/deba33/ZeroOne/issues).

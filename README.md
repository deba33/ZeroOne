<p align="center">
  <img src="assets/logo.png" alt="ZeroOne logo" width="128" height="128">
</p>

<h1 align="center">ZeroOne</h1>

<p align="center">
  A small, fast, <b>fully offline</b> desktop planner for Windows — to-dos, reminders, a Pomodoro timer, habits and a pocket for links, notes and files in one obsidian-dark window.
</p>

<p align="center">
  <img alt="Platform: Windows 10/11" src="https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-592cff">
  <img alt="Built with Rust" src="https://img.shields.io/badge/built%20with-Rust-592cff">
  <a href="LICENSE.md"><img alt="License: PolyForm Noncommercial 1.0.0" src="https://img.shields.io/badge/license-PolyForm%20Noncommercial-592cff"></a>
</p>

Built in **Rust** with **[GPUI](https://gpui.rs)** (the GPU-accelerated UI framework behind the Zed editor), so it starts instantly and stays light on memory — no Electron, no browser engine, no account, no cloud.

**Contents:** [Features](#features) · [Your data](#your-data-stays-on-your-pc) · [Install](#install) · [Building from source](#building-from-source) · [Project layout](#project-layout) · [License](#license)

---

## Features

### ✅ ToDo
- **Daily kanban** — *To Do · In Progress · Done* columns for any day, cards auto-sorted by priority (then time).
- **Weekly view** — seven Sun → Sat columns with compact cards; drag a card to another day to reschedule it, **Alt + drag** to copy it there, click a day header to open that day.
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

### 📅 Habits
- **Month grid** — your habits down the side, the days of the month across; click today or an earlier day to tick it.
- Each habit runs for a set number of days (at least 7; quick picks 21 / 63 / 183), with an optional **daily reminder** that shows up in Reminders and skips days you've already ticked.
- **Late ticks** — a day ticked after noon the next day shows orange and counts as ¾. Only a habit with every day ticked on time is *Completed*; otherwise ZeroOne asks whether to **restart** it or keep it as incomplete.
- **Progress** page — a year-long activity graph, best streak, on-time rate, and lists of running and finished habits.

### 📌 Pocket
- Save **links** (opened in your browser, never fetched by ZeroOne), **texts** (up to 100,000 characters) and **shortcuts to local files**.
- Name, optional description and your own **categories**; newest first, filter by type or category, **search** everything (Ctrl+F).
- Files are only linked, never copied. If one is moved or deleted, Pocket marks it and offers **Relocate** or **Remove**.

### 🔒 Security
- **Encrypted at rest** — the database is encrypted with your password; ZeroOne asks for it each time it starts.
- **Auto-lock** after 5 / 15 / 30 / 60 minutes of inactivity (or off), plus **Lock now**. Reminders and the timer keep running while locked.
- **Change password** any time in Settings.
- **Encrypted backups** (`.zob`) with their own password.

### 🖥️ App
- Lives in the **system tray** (closing the window hides it); optional **start with Windows**.
- Single instance — launching it again brings the existing window forward.
- **Export / import** an encrypted backup (merge or replace) for reinstalls or moving PCs. Older unencrypted `.json` backups still import.

---

## Your data stays on your PC

There is no server, login or telemetry. Everything lives in one encrypted file:

```
%APPDATA%\ZeroOne\data\zeroone.vault
```

- **Encryption:** your password is turned into a key with **Argon2id** (memory-hard, ~0.5 s per attempt), and the database is sealed with **XChaCha20-Poly1305**, which also detects any tampering. While unlocked, the data lives in memory; every change is written back encrypted and atomically.
- **⚠️ No recovery:** there is no server and no reset. If you forget your password, the data can't be decrypted — not even by reinstalling. Keep it somewhere safe.
- **Upgrading from an older version:** on first launch you create a password and your existing plain database is encrypted; the plain file is removed.
- **Settings → Your data** shows the exact path, opens the folder, and exports / imports backups. Replacing data on import first saves an encrypted `.vault.bak` copy next to the database.

---

## Install

There are no prebuilt downloads yet; build ZeroOne from source (below), then either:

- **Install it** — build the installer and run `ZeroOne-Setup-<version>.exe`. You get a Start menu entry, an optional desktop shortcut and an uninstaller in *Settings → Apps*.
- **Run it portably** — copy `zeroone.exe` anywhere (a folder, a USB stick) and double-click it. Nothing else needs to be installed.

Either way your data lives in `%APPDATA%\ZeroOne`, so switching between the two keeps your tasks.

> **SmartScreen:** the exe isn't code-signed, so Windows may show *"Windows protected your PC"* the first time. Click **More info → Run anyway**.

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

The first build compiles GPUI and takes several minutes; later builds are incremental. The release binary ends up at `target\release\zeroone.exe`. It is fully self-contained (C runtime linked statically, icon embedded), so it also runs as a portable app on any Windows 10/11 PC.

### Building the installer

The installer is built with [Inno Setup 6](https://jrsoftware.org/isinfo.php) (`winget install JRSoftware.InnoSetup`):

```powershell
cargo build --release
& "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe" installer\zeroone.iss
```

This produces `target\installer\ZeroOne-Setup-<version>.exe`. It installs per user without an admin prompt, adds a Start menu entry, an optional desktop shortcut, an optional "start with Windows" entry, and an uninstaller. Uninstalling keeps your data in `%APPDATA%\ZeroOne`.

---

## Project layout

```
assets/                logo.png (source) and zeroone.ico (embedded in the exe)
installer/zeroone.iss  Inno Setup script
build.rs               embeds the icon and version info into the exe
src/
├── main.rs            app start-up: single instance, window, tray, theme
├── model.rs           tasks, subtasks, reminders, Pocket items, settings, time helpers
├── habit.rs           habit rules: ranges, late ticks, scores, streaks, reminders
├── db.rs              in-memory SQLite: schema + migrations, CRUD, encrypted save
├── crypto.rs          Argon2id key derivation, XChaCha20-Poly1305 file format
├── vault.rs           encrypted database file: setup, unlock, migration
├── export.rs          versioned JSON backup format (encrypted as .zob)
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
    ├── habits_view.rs     habit month grid, Progress page, restart / skip prompt
    ├── habit_modal.rs     add / edit habit
    ├── pocket_view.rs     Pocket list, filters, search, detail panel
    ├── pocket_modal.rs    add / edit Pocket item
    ├── security_view.rs   create-password and unlock screens
    ├── settings_view.rs   general toggles, security, encrypted backups
    ├── calendar.rs        shared month calendar dropdown
    └── theme.rs           obsidian-dark palette
```

**Tech:** Rust 2024 · GPUI + [GPUI Kit](https://github.com/longbridge/gpui-kit) · SQLite (`rusqlite`, bundled) · `tray-icon` · WinRT toast notifications.

---

## Roadmap

Phase 1 (ToDo, Reminders, Pomodoro) is complete; Phase 2 adds Habits and Pocket. Ideas for later phases are welcome as issues.

---

## License

ZeroOne is released under the [PolyForm Noncommercial License 1.0.0](LICENSE.md).

- ✅ **Free** for personal use, study, hobby projects, and use by charities, schools and public-research or government bodies.
- ✅ You may **modify** it and **share** your changes for noncommercial purposes, as long as you include the license and its `Required Notice` line.
- ❌ **Commercial use**, including use inside a company or in a paid product or service, needs a separate commercial license. Ask by [opening an issue](https://github.com/deba33/ZeroOne/issues).

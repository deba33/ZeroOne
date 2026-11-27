//! Central application state. Lives for the whole process (even while the
//! window is closed to the tray) and owns the database, cached data, the
//! Pomodoro timer, the reminder scheduler and the tray icon.

use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use chrono::{Local, NaiveTime, TimeZone};
use gpui_kit::*;

use crate::db::Db;
use crate::export::Backup;
use crate::model::*;
use crate::platform::{autostart, notify, tray::{Tray, TrayAction}};
use crate::pomodoro::{Pomodoro, TimerStatus, format_mmss};

const TICK: Duration = Duration::from_millis(250);

pub struct Store {
    db: Db,
    pub todos: Vec<Todo>,
    pub reminders: Vec<Reminder>,
    pub settings: Settings,
    pub pomodoro: Pomodoro,
    pub focus_today: i64,
    /// Short message shown in the status bar (e.g. "Exported to ...").
    pub flash: Option<(SharedString, Instant)>,
    /// Backup loaded from disk awaiting the user's Merge / Replace choice.
    pub pending_import: Option<(PathBuf, Backup)>,
    tray: Option<Tray>,
    show_requests: Option<Receiver<()>>,
    last_rendered_second: u64,
    last_tray_label: String,
    _ticker: Option<Task<()>>,
}

/// Global handle so any view can reach the store.
pub struct StoreHandle(pub Entity<Store>);
impl Global for StoreHandle {}

pub fn store(cx: &App) -> Entity<Store> {
    cx.global::<StoreHandle>().0.clone()
}

pub enum StoreEvent {
    /// The tray or a second launch asked to show the window.
    ShowWindow,
    Quit,
}
impl EventEmitter<StoreEvent> for Store {}

impl Store {
    pub fn new(db: Db, show_requests: Option<Receiver<()>>, cx: &mut Context<Self>) -> Self {
        let settings = db.load_settings().unwrap_or_default();
        let pomodoro = Pomodoro::new(&settings);
        let tray = match Tray::new() {
            Ok(t) => Some(t),
            Err(e) => {
                eprintln!("tray unavailable: {e:#}");
                None
            }
        };
        let mut this = Self {
            db,
            todos: vec![],
            reminders: vec![],
            settings,
            pomodoro,
            focus_today: 0,
            flash: None,
            pending_import: None,
            tray,
            show_requests,
            last_rendered_second: u64::MAX,
            last_tray_label: String::new(),
            _ticker: None,
        };
        this.reload();
        this._ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                if this.update(cx, |store, cx| store.tick(cx)).is_err() {
                    break;
                }
            }
        }));
        this
    }

    pub fn has_tray(&self) -> bool {
        self.tray.is_some()
    }

    fn reload(&mut self) {
        self.todos = self.db.list_todos().unwrap_or_default();
        self.reminders = self.db.list_reminders().unwrap_or_default();
        self.focus_today = self.db.focus_count_since(start_of_today()).unwrap_or(0);
    }

    fn report<T>(&mut self, r: anyhow::Result<T>) -> Option<T> {
        match r {
            Ok(v) => Some(v),
            Err(e) => {
                self.set_flash(format!("Error: {e:#}"));
                None
            }
        }
    }

    pub fn set_flash(&mut self, msg: impl Into<SharedString>) {
        self.flash = Some((msg.into(), Instant::now()));
    }

    // ------------------------------------------------------------------
    // Ticking: timer, reminders, tray, single-instance requests
    // ------------------------------------------------------------------

    fn tick(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();

        if let Some(tray) = &self.tray {
            for action in tray.poll() {
                match action {
                    TrayAction::Show => cx.emit(StoreEvent::ShowWindow),
                    TrayAction::TogglePomodoro => self.toggle_timer(cx),
                    TrayAction::Quit => cx.emit(StoreEvent::Quit),
                }
            }
        }
        if let Some(rx) = &self.show_requests {
            while rx.try_recv().is_ok() {
                cx.emit(StoreEvent::ShowWindow);
            }
        }

        if let Some(done) = self.pomodoro.tick(now, &self.settings) {
            self.on_phase_finished(done);
            cx.notify();
        }

        self.check_reminders(cx);

        if let Some((_, at)) = &self.flash
            && at.elapsed() > Duration::from_secs(6)
        {
            self.flash = None;
            cx.notify();
        }

        // Re-render once per displayed second while the timer runs.
        let sec = self.pomodoro.remaining(now).as_secs();
        if self.pomodoro.status == TimerStatus::Running && sec != self.last_rendered_second {
            self.last_rendered_second = sec;
            cx.notify();
        }
        self.update_tray(now);
    }

    fn update_tray(&mut self, now: Instant) {
        let Some(tray) = &self.tray else { return };
        let label = match self.pomodoro.status {
            TimerStatus::Running => "Pause Pomodoro",
            TimerStatus::Paused => "Resume Pomodoro",
            TimerStatus::Idle => "Start Pomodoro",
        };
        let tooltip = match self.pomodoro.status {
            TimerStatus::Idle => "ZeroOne".to_string(),
            _ => format!(
                "ZeroOne - {} {}{}",
                self.pomodoro.kind.label(),
                format_mmss(self.pomodoro.remaining(now)),
                if self.pomodoro.status == TimerStatus::Paused { " (paused)" } else { "" }
            ),
        };
        let key = format!("{label}|{tooltip}");
        if key != self.last_tray_label {
            tray.set_status(&tooltip, label);
            self.last_tray_label = key;
        }
    }

    fn on_phase_finished(&mut self, done: crate::pomodoro::PhaseFinished) {
        let session = PomodoroSession {
            id: new_id(),
            todo_id: done.todo_id.clone(),
            kind: done.kind,
            started_at: done.started_at,
            ended_at: now_ts(),
            completed: true,
        };
        let r = self.db.insert_session(&session);
        self.report(r);
        if done.kind == PomodoroKind::Focus
            && let Some(id) = &done.todo_id
        {
            let r = self.db.increment_pomodoros(id);
            self.report(r);
        }
        self.reload();

        let task = done
            .todo_id
            .as_ref()
            .and_then(|id| self.todos.iter().find(|t| &t.id == id))
            .map(|t| format!(" on \"{}\"", t.title))
            .unwrap_or_default();
        let (title, body) = match done.kind {
            PomodoroKind::Focus => (
                "Focus session complete 🍅".to_string(),
                format!("Nice work{task}. Time for a {}.", done.next.label().to_lowercase()),
            ),
            _ => ("Break is over".to_string(), "Ready for the next focus session?".to_string()),
        };
        notify::toast(title, body, self.settings.sound);
    }

    fn check_reminders(&mut self, cx: &mut Context<Self>) {
        let now = now_ts();
        let due: Vec<usize> = self
            .reminders
            .iter()
            .enumerate()
            .filter(|(_, r)| r.enabled && r.remind_at <= now)
            .map(|(i, _)| i)
            .collect();
        if due.is_empty() {
            return;
        }
        for i in due {
            let mut r = self.reminders[i].clone();
            let missed = now - r.remind_at > 120;
            let title = if missed { format!("Missed reminder: {}", r.title) } else { format!("⏰ {}", r.title) };
            let mut body = if r.notes.is_empty() {
                to_local(r.remind_at).format("%a %d %b, %H:%M").to_string()
            } else {
                r.notes.clone()
            };
            if let Some(todo) = r.todo_id.as_ref().and_then(|id| self.todos.iter().find(|t| &t.id == id)) {
                body = format!("{body}\nTask: {}", todo.title);
            }
            notify::toast(title, body, self.settings.sound);

            r.last_fired_at = Some(now);
            match r.recurrence.next_after(r.remind_at, now) {
                Some(next) => r.remind_at = next,
                None => r.enabled = false,
            }
            r.updated_at = now;
            let res = self.db.upsert_reminder(&r);
            self.report(res);
        }
        self.reload();
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Todos
    // ------------------------------------------------------------------

    pub fn add_todo(&mut self, title: &str, priority: i64, due_at: Option<Timestamp>, cx: &mut Context<Self>) {
        let title = title.trim();
        if title.is_empty() {
            return;
        }
        let mut t = Todo::new(title);
        t.priority = priority;
        t.due_at = due_at;
        let r = self.db.upsert_todo(&t);
        self.report(r);
        self.reload();
        cx.notify();
    }

    pub fn update_todo(&mut self, id: &str, cx: &mut Context<Self>, f: impl FnOnce(&mut Todo)) {
        let Some(mut t) = self.todos.iter().find(|t| t.id == id).cloned() else { return };
        f(&mut t);
        t.updated_at = now_ts();
        let r = self.db.upsert_todo(&t);
        self.report(r);
        self.reload();
        cx.notify();
    }

    pub fn toggle_todo(&mut self, id: &str, cx: &mut Context<Self>) {
        self.update_todo(id, cx, |t| {
            t.completed_at = if t.completed_at.is_some() { None } else { Some(now_ts()) };
        });
    }

    pub fn delete_todo(&mut self, id: &str, cx: &mut Context<Self>) {
        let r = self.db.delete_todo(id);
        self.report(r);
        if self.pomodoro.todo_id.as_deref() == Some(id) {
            self.pomodoro.todo_id = None;
        }
        self.reload();
        cx.notify();
    }

    pub fn todo_title(&self, id: &str) -> Option<&str> {
        self.todos.iter().find(|t| t.id == id).map(|t| t.title.as_str())
    }

    // ------------------------------------------------------------------
    // Pomodoro
    // ------------------------------------------------------------------

    pub fn focus_on(&mut self, todo_id: Option<String>, cx: &mut Context<Self>) {
        self.pomodoro.focus_on(todo_id, &self.settings, Instant::now());
        cx.notify();
    }

    pub fn toggle_timer(&mut self, cx: &mut Context<Self>) {
        self.pomodoro.toggle(Instant::now());
        cx.notify();
    }

    pub fn reset_timer(&mut self, cx: &mut Context<Self>) {
        self.pomodoro.reset();
        cx.notify();
    }

    pub fn skip_phase(&mut self, cx: &mut Context<Self>) {
        self.pomodoro.skip(&self.settings);
        cx.notify();
    }

    pub fn unlink_task(&mut self, cx: &mut Context<Self>) {
        self.pomodoro.todo_id = None;
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Reminders
    // ------------------------------------------------------------------

    pub fn add_reminder(&mut self, r: Reminder, cx: &mut Context<Self>) {
        let res = self.db.upsert_reminder(&r);
        if self.report(res).is_some() {
            self.set_flash(format!(
                "Reminder set for {}",
                to_local(r.remind_at).format("%a %d %b, %H:%M")
            ));
        }
        self.reload();
        cx.notify();
    }

    pub fn set_reminder_enabled(&mut self, id: &str, enabled: bool, cx: &mut Context<Self>) {
        let Some(mut r) = self.reminders.iter().find(|r| r.id == id).cloned() else { return };
        r.enabled = enabled;
        let now = now_ts();
        // Re-enabling a past reminder: move recurring ones forward, give one-shots a minute.
        if enabled && r.remind_at <= now {
            r.remind_at = r.recurrence.next_after(r.remind_at, now).unwrap_or(now + 60);
        }
        r.updated_at = now;
        let res = self.db.upsert_reminder(&r);
        self.report(res);
        self.reload();
        cx.notify();
    }

    pub fn delete_reminder(&mut self, id: &str, cx: &mut Context<Self>) {
        let r = self.db.delete_reminder(id);
        self.report(r);
        self.reload();
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Settings
    // ------------------------------------------------------------------

    pub fn update_settings(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Settings)) {
        let before = self.settings.clone();
        f(&mut self.settings);
        if before.start_with_windows != self.settings.start_with_windows {
            if let Err(e) = autostart::set_enabled(self.settings.start_with_windows) {
                self.settings.start_with_windows = before.start_with_windows;
                self.set_flash(format!("Could not change startup setting: {e}"));
            }
        }
        let r = self.db.save_settings(&self.settings);
        self.report(r);
        self.pomodoro.apply_settings(&self.settings);
        cx.notify();
    }

    /// Keep the stored flag in sync with the registry (user may remove it elsewhere).
    pub fn sync_autostart_flag(&mut self) {
        self.settings.start_with_windows = autostart::is_enabled();
    }

    // ------------------------------------------------------------------
    // Export / import
    // ------------------------------------------------------------------

    pub fn data_path(&self) -> Option<PathBuf> {
        self.db.path().map(|p| p.to_path_buf())
    }

    pub fn export_to(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let res = self.db.snapshot().and_then(|b| b.write_to(&path));
        if self.report(res).is_some() {
            self.set_flash(format!("Exported to {}", path.display()));
        }
        cx.notify();
    }

    pub fn load_import(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let res = Backup::read_from(&path);
        if let Some(b) = self.report(res) {
            self.pending_import = Some((path, b));
        }
        cx.notify();
    }

    pub fn cancel_import(&mut self, cx: &mut Context<Self>) {
        self.pending_import = None;
        cx.notify();
    }

    pub fn confirm_import(&mut self, replace: bool, cx: &mut Context<Self>) {
        let Some((_, backup)) = self.pending_import.take() else { return };
        if replace {
            let r = self.db.backup_file();
            if self.report(r).is_none() {
                cx.notify();
                return;
            }
        }
        let res = self.db.apply_backup(&backup, replace);
        if self.report(res).is_some() {
            if replace {
                self.settings = backup.settings.clone();
                // the registry, not the backup, decides autostart on this machine
                self.sync_autostart_flag();
                let r = self.db.save_settings(&self.settings);
                self.report(r);
                self.pomodoro = Pomodoro::new(&self.settings);
            }
            self.set_flash(format!(
                "Imported {} todos, {} reminders, {} sessions ({})",
                backup.todos.len(),
                backup.reminders.len(),
                backup.pomodoro_sessions.len(),
                if replace { "replaced" } else { "merged" }
            ));
        }
        self.reload();
        cx.notify();
    }
}

pub fn start_of_today() -> Timestamp {
    let today = Local::now().date_naive().and_time(NaiveTime::MIN);
    Local.from_local_datetime(&today).earliest().map(|d| d.timestamp()).unwrap_or(0)
}

pub fn end_of_today() -> Timestamp {
    start_of_today() + 86_400 - 1
}

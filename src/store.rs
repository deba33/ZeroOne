//! Central application state. Lives for the whole process (even while the
//! window is closed to the tray) and owns the database, cached data, the
//! Pomodoro timer, the reminder scheduler and the tray icon.

use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use chrono::{Local, NaiveDate, NaiveTime, TimeZone};
use gpui_kit::*;

use crate::db::Db;
use crate::export::Backup;
use crate::model::*;
use crate::model::Priority;
use crate::platform::{autostart, notify, tray::{Tray, TrayAction}};
use crate::pomodoro::{Pomodoro, TimerStatus, format_mmss};

const TICK: Duration = Duration::from_millis(250);

/// What the Add / Edit Task modal submits.
#[derive(Debug, Clone)]
pub struct TaskInput {
    pub title: String,
    pub priority: Priority,
    pub date: NaiveDate,
    pub time_min: Option<i64>,
    pub reminder_offset: Option<i64>,
}

/// One subtask row as edited in the task modal (`id` is `None` for new rows).
#[derive(Debug, Clone)]
pub struct SubtaskDraft {
    pub id: Option<String>,
    pub title: String,
    pub done: bool,
}

pub struct Store {
    db: Db,
    pub todos: Vec<Todo>,
    pub subtasks: Vec<Subtask>,
    pub reminders: Vec<Reminder>,
    pub settings: Settings,
    pub pomodoro: Pomodoro,
    pub focus_today: i64,
    /// Completed Pomodoro sessions (focus and breaks) started today, oldest first.
    pub sessions_today: Vec<PomodoroSession>,
    /// Short message shown in the status bar (e.g. "Exported to ...").
    pub flash: Option<(SharedString, Instant)>,
    /// Backup loaded from disk awaiting the user's Merge / Replace choice.
    pub pending_import: Option<(PathBuf, Backup)>,
    tray: Option<Tray>,
    show_requests: Option<Receiver<()>>,
    last_rendered_second: u64,
    last_tray_label: String,
    last_day: NaiveDate,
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

/// Kanban ordering inside a column: priority (urgent first), then time, then creation.
pub fn board_order(a: &Todo, b: &Todo) -> std::cmp::Ordering {
    b.priority
        .cmp(&a.priority)
        .then(a.time_min.unwrap_or(i64::MAX).cmp(&b.time_min.unwrap_or(i64::MAX)))
        .then(a.created_at.cmp(&b.created_at))
}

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
            subtasks: vec![],
            reminders: vec![],
            settings,
            pomodoro,
            focus_today: 0,
            sessions_today: vec![],
            flash: None,
            pending_import: None,
            tray,
            show_requests,
            last_rendered_second: u64::MAX,
            last_tray_label: String::new(),
            last_day: today(),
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
        self.subtasks = self.db.list_subtasks().unwrap_or_default();
        self.reminders = self.db.list_reminders().unwrap_or_default();
        self.focus_today = self.db.focus_count_since(start_of_today()).unwrap_or(0);
        self.sessions_today = self.db.sessions_since(start_of_today()).unwrap_or_default();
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
        self.check_task_reminders(cx);

        // Midnight: today's board and the carry-over prompt change.
        if today() != self.last_day {
            self.last_day = today();
            self.reload();
            cx.notify();
        }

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
            .and_then(|id| self.todo(id))
            .map(|t| format!(" on \"{}\"", t.title))
            .unwrap_or_default();
        let (title, body) = match done.kind {
            PomodoroKind::Focus => (
                "Focus session complete".to_string(),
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
            let title = if missed { format!("Missed reminder: {}", r.title) } else { r.title.clone() };
            let mut body = if r.notes.is_empty() {
                to_local(r.remind_at).format("%a %d %b, %H:%M").to_string()
            } else {
                r.notes.clone()
            };
            if let Some(todo) = r.todo_id.as_ref().and_then(|id| self.todo(id)) {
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

    /// Reminders attached to tasks ("15 min before" etc.). Each fires once.
    fn check_task_reminders(&mut self, cx: &mut Context<Self>) {
        let now = now_ts();
        let due: Vec<Todo> = self
            .todos
            .iter()
            .filter(|t| !t.is_done() && t.reminder_fired_at.is_none())
            .filter(|t| t.reminder_at().is_some_and(|at| at <= now))
            .cloned()
            .collect();
        if due.is_empty() {
            return;
        }
        for mut t in due {
            let at = t.reminder_at().unwrap_or(now);
            let when = t.time_min.map(format_time_min).unwrap_or_default();
            let title = if now - at > 120 { format!("Missed: {}", t.title) } else { t.title.clone() };
            let body = match t.reminder_offset {
                Some(0) | None => format!("Starts now ({when})"),
                Some(m) => format!("Starts at {when} (in {m} min) · {}", t.prio().label()),
            };
            notify::toast(title, body, self.settings.sound);
            t.reminder_fired_at = Some(now);
            let r = self.db.upsert_todo(&t);
            self.report(r);
        }
        self.reload();
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Tasks
    // ------------------------------------------------------------------

    pub fn todo(&self, id: &str) -> Option<&Todo> {
        self.todos.iter().find(|t| t.id == id)
    }

    pub fn todo_title(&self, id: &str) -> Option<&str> {
        self.todo(id).map(|t| t.title.as_str())
    }

    pub fn subtasks_of<'a>(&'a self, todo_id: &'a str) -> impl Iterator<Item = &'a Subtask> + 'a {
        self.subtasks.iter().filter(move |s| s.todo_id == todo_id)
    }

    /// Tasks for one day and column, in board order.
    pub fn column(&self, date: NaiveDate, status: TaskStatus) -> Vec<Todo> {
        let mut v: Vec<Todo> =
            self.todos.iter().filter(|t| t.date == date && t.status == status).cloned().collect();
        v.sort_by(board_order);
        v
    }

    /// All tasks of one day for the Weekly view: open first (board order), Done last.
    pub fn day_tasks(&self, date: NaiveDate) -> Vec<Todo> {
        let mut v: Vec<Todo> = self.todos.iter().filter(|t| t.date == date).cloned().collect();
        v.sort_by(|a, b| a.is_done().cmp(&b.is_done()).then(board_order(a, b)));
        v
    }

    /// Move a task to another day, keeping its status, time and subtasks.
    pub fn reschedule(&mut self, id: &str, date: NaiveDate, cx: &mut Context<Self>) {
        if self.todo(id).is_none_or(|t| t.date == date) {
            return;
        }
        self.update_todo(id, cx, |t| {
            t.date = date;
            t.reminder_fired_at = None;
            t.carry_declined = false;
        });
    }

    /// Returns the new task's id.
    pub fn add_task(&mut self, input: TaskInput, cx: &mut Context<Self>) -> Option<String> {
        let title = input.title.trim();
        if title.is_empty() {
            return None;
        }
        let mut t = Todo::new(title, input.date);
        t.priority = input.priority as i64;
        t.time_min = input.time_min;
        t.reminder_offset = input.time_min.and(input.reminder_offset);
        let r = self.db.upsert_todo(&t);
        let ok = self.report(r).is_some();
        self.reload();
        cx.notify();
        ok.then_some(t.id)
    }

    /// Replace a task's subtasks with the list edited in the task modal:
    /// rows without an id are created, missing ones deleted, the rest updated
    /// (title, done, order). Checking a subtask moves a To Do task to In Progress.
    pub fn save_subtasks(&mut self, todo_id: &str, drafts: Vec<SubtaskDraft>, cx: &mut Context<Self>) {
        let existing: Vec<Subtask> = self.subtasks_of(todo_id).cloned().collect();
        let keep: std::collections::HashSet<&str> = drafts
            .iter()
            .filter(|d| !d.title.trim().is_empty())
            .filter_map(|d| d.id.as_deref())
            .collect();
        for s in existing.iter().filter(|s| !keep.contains(s.id.as_str())) {
            let r = self.db.delete_subtask(&s.id);
            self.report(r);
        }
        let now = now_ts();
        let mut newly_done = false;
        let rows = drafts.iter().filter(|d| !d.title.trim().is_empty());
        for (order, d) in rows.enumerate() {
            let title = d.title.trim().to_string();
            let old = d.id.as_ref().and_then(|id| existing.iter().find(|s| &s.id == id));
            let row = match old {
                Some(old) if old.title == title && old.done == d.done && old.sort_order == order as i64 => continue,
                Some(old) => {
                    newly_done |= d.done && !old.done;
                    Subtask { title, done: d.done, sort_order: order as i64, updated_at: now, ..old.clone() }
                }
                None => {
                    newly_done |= d.done;
                    Subtask { done: d.done, ..Subtask::new(todo_id, title, order as i64) }
                }
            };
            let r = self.db.upsert_subtask(&row);
            self.report(r);
        }
        if newly_done && self.todo(todo_id).is_some_and(|t| t.status == TaskStatus::Todo) {
            self.set_status(todo_id, TaskStatus::InProgress, cx);
        }
        self.reload();
        cx.notify();
    }

    pub fn edit_task(&mut self, id: &str, input: TaskInput, cx: &mut Context<Self>) {
        self.update_todo(id, cx, |t| {
            let schedule_changed = t.date != input.date
                || t.time_min != input.time_min
                || t.reminder_offset != input.reminder_offset;
            t.title = input.title.trim().to_string();
            t.priority = input.priority as i64;
            t.date = input.date;
            t.time_min = input.time_min;
            t.reminder_offset = input.time_min.and(input.reminder_offset);
            if schedule_changed {
                t.reminder_fired_at = None;
            }
        });
    }

    fn update_todo(&mut self, id: &str, cx: &mut Context<Self>, f: impl FnOnce(&mut Todo)) {
        let Some(mut t) = self.todo(id).cloned() else { return };
        f(&mut t);
        t.updated_at = now_ts();
        let r = self.db.upsert_todo(&t);
        self.report(r);
        self.reload();
        cx.notify();
    }

    pub fn set_status(&mut self, id: &str, status: TaskStatus, cx: &mut Context<Self>) {
        if self.todo(id).is_some_and(|t| t.status == status) {
            return;
        }
        self.update_todo(id, cx, |t| {
            t.status = status;
            t.completed_at = (status == TaskStatus::Done).then(now_ts);
        });
    }

    pub fn delete_task(&mut self, id: &str, cx: &mut Context<Self>) {
        let r = self.db.delete_todo(id);
        self.report(r);
        if self.pomodoro.todo_id.as_deref() == Some(id) {
            self.pomodoro.todo_id = None;
        }
        self.reload();
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Subtasks
    // ------------------------------------------------------------------

    pub fn add_subtask(&mut self, todo_id: &str, title: &str, cx: &mut Context<Self>) {
        let title = title.trim();
        if title.is_empty() || self.todo(todo_id).is_none() {
            return;
        }
        let order = self.subtasks_of(todo_id).map(|s| s.sort_order + 1).max().unwrap_or(0);
        let s = Subtask::new(todo_id, title, order);
        let r = self.db.upsert_subtask(&s);
        self.report(r);
        self.reload();
        cx.notify();
    }

    /// Checking the first subtask of a To Do card moves it to In Progress.
    /// Nothing ever moves a card to Done automatically.
    pub fn toggle_subtask(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(mut s) = self.subtasks.iter().find(|s| s.id == id).cloned() else { return };
        s.done = !s.done;
        s.updated_at = now_ts();
        let r = self.db.upsert_subtask(&s);
        self.report(r);
        if s.done && self.todo(&s.todo_id).is_some_and(|t| t.status == TaskStatus::Todo) {
            self.set_status(&s.todo_id.clone(), TaskStatus::InProgress, cx);
        }
        self.reload();
        cx.notify();
    }

    pub fn delete_subtask(&mut self, id: &str, cx: &mut Context<Self>) {
        let r = self.db.delete_subtask(id);
        self.report(r);
        self.reload();
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Carry-over of unfinished tasks from earlier days
    // ------------------------------------------------------------------

    /// Unfinished tasks from before today that the user hasn't declined to carry over.
    pub fn carry_over_candidates(&self) -> Vec<&Todo> {
        let today = today();
        self.todos.iter().filter(|t| t.date < today && !t.is_done() && !t.carry_declined).collect()
    }

    /// `true`: move them to today. `false`: leave them on their old day for good.
    pub fn resolve_carry_over(&mut self, carry: bool, cx: &mut Context<Self>) {
        let today = today();
        let now = now_ts();
        let ids: Vec<String> = self.carry_over_candidates().iter().map(|t| t.id.clone()).collect();
        for id in ids {
            let Some(mut t) = self.todo(&id).cloned() else { continue };
            if carry {
                t.date = today;
                t.reminder_fired_at = None;
            } else {
                t.carry_declined = true;
            }
            t.updated_at = now;
            let r = self.db.upsert_todo(&t);
            self.report(r);
        }
        self.reload();
        cx.notify();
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

    /// Phase switcher: go to a phase immediately (resets the current one).
    pub fn switch_phase(&mut self, kind: PomodoroKind, cx: &mut Context<Self>) {
        self.pomodoro.switch_to(kind, &self.settings);
        cx.notify();
    }

    /// Focus on another task without touching the running timer.
    pub fn link_task(&mut self, todo_id: &str, cx: &mut Context<Self>) {
        self.pomodoro.todo_id = Some(todo_id.to_string());
        cx.notify();
    }

    /// Minutes spent in completed focus sessions today.
    pub fn focus_minutes_today(&self) -> i64 {
        self.sessions_today
            .iter()
            .filter(|s| s.kind == PomodoroKind::Focus && s.completed)
            .map(|s| (s.ended_at - s.started_at).max(0))
            .sum::<i64>()
            / 60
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

    /// Save an edited reminder (no flash message).
    pub fn save_reminder(&mut self, mut r: Reminder, cx: &mut Context<Self>) {
        r.updated_at = now_ts();
        let res = self.db.upsert_reminder(&r);
        self.report(res);
        self.reload();
        cx.notify();
    }

    pub fn reminder(&self, id: &str) -> Option<&Reminder> {
        self.reminders.iter().find(|r| r.id == id)
    }

    /// Task reminders that haven't fired yet, with when they fire.
    pub fn pending_task_reminders(&self) -> Vec<(Todo, Timestamp)> {
        self.todos
            .iter()
            .filter(|t| !t.is_done() && t.reminder_fired_at.is_none())
            .filter_map(|t| t.reminder_at().map(|at| (t.clone(), at)))
            .collect()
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
        if before.start_with_windows != self.settings.start_with_windows
            && let Err(e) = autostart::set_enabled(self.settings.start_with_windows)
        {
            self.settings.start_with_windows = before.start_with_windows;
            self.set_flash(format!("Could not change startup setting: {e}"));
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
                "Imported {} tasks, {} subtasks, {} reminders, {} sessions ({})",
                backup.todos.len(),
                backup.subtasks.len(),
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

#[cfg(test)]
mod tests {
    // Not `super::*`: that glob brings in GPUI's `test` macro.
    use super::board_order;
    use crate::model::{Priority, Todo, today};

    #[test]
    fn board_order_priority_then_time() {
        let d = today();
        let mut a = Todo::new("low early", d);
        a.priority = Priority::Low as i64;
        a.time_min = Some(60);
        let mut b = Todo::new("urgent no time", d);
        b.priority = Priority::Urgent as i64;
        let mut c = Todo::new("urgent at 9", d);
        c.priority = Priority::Urgent as i64;
        c.time_min = Some(540);
        let mut v = vec![a, b, c];
        v.sort_by(board_order);
        let titles: Vec<_> = v.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, ["urgent at 9", "urgent no time", "low early"]);
    }
}

//! Central application state. Lives for the whole process (even while the
//! window is closed to the tray) and owns the database, cached data, the
//! Pomodoro timer, the reminder scheduler and the tray icon.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use chrono::{Local, NaiveDate, NaiveTime, TimeZone};
use gpui_kit::*;

use crate::crypto::SecretKey;
use crate::db::Db;
use crate::export::Backup;
use crate::habit::{Habit, HabitState, Ticks};
use crate::model::Priority;
use crate::model::*;
use crate::platform::{
    autostart, notify,
    tray::{Tray, TrayAction},
};
use crate::pomodoro::{Pomodoro, TimerStatus, format_mmss};
use crate::vault::Startup;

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

/// What the Add / Edit Habit modal submits.
#[derive(Debug, Clone)]
pub struct HabitInput {
    pub name: String,
    pub start: NaiveDate,
    pub days: i64,
    pub reminder_min: Option<i64>,
}

/// Ticks of a habit that has none.
static NO_TICKS: Ticks = BTreeMap::new();

/// One subtask row as edited in the task modal (`id` is `None` for new rows).
#[derive(Debug, Clone)]
pub struct SubtaskDraft {
    pub id: Option<String>,
    pub title: String,
    pub done: bool,
}

/// Whether the data is available.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// First run: a password must be created (`legacy`: an older plain
    /// database will be encrypted).
    Setup { legacy: bool },
    /// The encrypted database hasn't been opened yet this session.
    Locked,
    /// Data is decrypted in memory. The UI may still be idle-locked
    /// (`Store::ui_locked`), but reminders and the timer keep running.
    Unlocked,
}

pub struct Store {
    /// Until unlocked this is an empty scratch database that is never saved.
    db: Db,
    pub access: Access,
    /// Idle lock / "Lock now": the UI asks for the password again while the
    /// data stays open in memory.
    pub ui_locked: bool,
    last_activity: Instant,
    pub todos: Vec<Todo>,
    pub subtasks: Vec<Subtask>,
    pub reminders: Vec<Reminder>,
    pub habits: Vec<Habit>,
    /// Habit id → its ticks.
    habit_ticks: HashMap<String, Ticks>,
    pub pocket: Vec<PocketItem>,
    pub settings: Settings,
    pub pomodoro: Pomodoro,
    pub focus_today: i64,
    /// Completed Pomodoro sessions (focus and breaks) started today, oldest first.
    pub sessions_today: Vec<PomodoroSession>,
    /// Short message shown in the status bar (e.g. "Exported to ...").
    pub flash: Option<(SharedString, Instant)>,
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
    /// Starts without data: [`Store::attach_db`] brings it in after the
    /// password is entered (or created).
    pub fn new(startup: Startup, show_requests: Option<Receiver<()>>, cx: &mut Context<Self>) -> Self {
        let db = Db::in_memory().expect("in-memory SQLite");
        let access = match startup {
            Startup::Setup { legacy } => Access::Setup { legacy },
            Startup::Locked => Access::Locked,
        };
        let settings = Settings::default();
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
            access,
            ui_locked: false,
            last_activity: Instant::now(),
            todos: vec![],
            subtasks: vec![],
            reminders: vec![],
            habits: vec![],
            habit_ticks: HashMap::new(),
            pocket: vec![],
            settings,
            pomodoro,
            focus_today: 0,
            sessions_today: vec![],
            flash: None,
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

    // ------------------------------------------------------------------
    // Security: unlock, idle lock, password change
    // ------------------------------------------------------------------

    /// Take over the decrypted database after setup or unlock.
    pub fn attach_db(&mut self, db: Db, cx: &mut Context<Self>) {
        self.db = db;
        self.settings = self.db.load_settings().unwrap_or_default();
        self.sync_autostart_flag();
        self.pomodoro = Pomodoro::new(&self.settings);
        self.access = Access::Unlocked;
        self.ui_locked = false;
        self.last_activity = Instant::now();
        self.last_day = today();
        self.reload();
        cx.notify();
    }

    /// The app is usable (data open and UI not idle-locked).
    pub fn is_open(&self) -> bool {
        self.access == Access::Unlocked && !self.ui_locked
    }

    /// Any input in the window keeps the idle lock away.
    pub fn note_activity(&mut self) {
        self.last_activity = Instant::now();
    }

    pub fn lock_now(&mut self, cx: &mut Context<Self>) {
        if self.access == Access::Unlocked {
            self.ui_locked = true;
            cx.notify();
        }
    }

    /// Leave the idle lock (after the password was checked).
    pub fn unlock_ui(&mut self, cx: &mut Context<Self>) {
        self.ui_locked = false;
        self.last_activity = Instant::now();
        cx.notify();
    }

    /// The key the database is encrypted with, to check a password against
    /// (off the UI thread: the check is slow on purpose).
    pub fn vault_key(&self) -> Option<SecretKey> {
        self.db.key().cloned()
    }

    /// Switch to a new password: re-encrypts and saves the database.
    pub fn set_vault_key(&mut self, key: SecretKey, cx: &mut Context<Self>) -> bool {
        let r = self.db.set_key(key);
        let ok = self.report(r).is_some();
        if ok {
            self.set_flash("Password changed. Your data is re-encrypted with it.");
        }
        cx.notify();
        ok
    }

    fn reload(&mut self) {
        self.todos = self.db.list_todos().unwrap_or_default();
        self.subtasks = self.db.list_subtasks().unwrap_or_default();
        self.reminders = self.db.list_reminders().unwrap_or_default();
        self.habits = self.db.list_habits().unwrap_or_default();
        self.habit_ticks.clear();
        for t in self.db.list_habit_ticks().unwrap_or_default() {
            self.habit_ticks.entry(t.habit_id).or_default().insert(t.date, t.ticked_at);
        }
        self.pocket = self.db.list_pocket().unwrap_or_default();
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
                    // No data before the first unlock: show the unlock screen instead.
                    TrayAction::TogglePomodoro if self.access != Access::Unlocked => cx.emit(StoreEvent::ShowWindow),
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
        self.check_habit_reminders(cx);

        // Idle lock: hide the UI behind the password, keep everything running.
        let idle_limit = Duration::from_secs(self.settings.auto_lock_minutes as u64 * 60);
        if self.is_open() && !idle_limit.is_zero() && self.last_activity.elapsed() >= idle_limit {
            self.ui_locked = true;
            cx.notify();
        }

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
            _ if self.access != Access::Unlocked => "ZeroOne (locked)".to_string(),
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

    /// Daily habit reminders. A day that is already ticked is skipped quietly.
    fn check_habit_reminders(&mut self, cx: &mut Context<Self>) {
        let now = now_ts();
        let due: Vec<(Habit, Timestamp)> =
            self.habits.iter().filter_map(|h| h.due_reminder(now).map(|at| (h.clone(), at))).collect();
        if due.is_empty() {
            return;
        }
        let today = today();
        for (mut h, at) in due {
            if !self.ticks_of(&h.id).contains_key(&today) {
                let title = if now - at > 120 { format!("Missed: {}", h.name) } else { h.name.clone() };
                let day_n = (today - h.start).num_days() + 1;
                let body = format!("Habit · day {day_n} of {} · tick it in Habits", h.days);
                notify::toast(title, body, self.settings.sound);
            }
            h.reminder_fired_on = Some(today);
            let r = self.db.upsert_habit(&h);
            self.report(r);
        }
        self.reload();
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Habits
    // ------------------------------------------------------------------

    pub fn habit(&self, id: &str) -> Option<&Habit> {
        self.habits.iter().find(|h| h.id == id)
    }

    pub fn ticks_of(&self, habit_id: &str) -> &Ticks {
        self.habit_ticks.get(habit_id).unwrap_or(&NO_TICKS)
    }

    pub fn habit_state(&self, h: &Habit) -> HabitState {
        h.state(self.ticks_of(&h.id), today())
    }

    /// Habits that ended below 100% and wait for Restart / Skip, oldest end first.
    pub fn unfinished_habits(&self) -> Vec<Habit> {
        let mut v: Vec<Habit> =
            self.habits.iter().filter(|h| self.habit_state(h) == HabitState::Unfinished).cloned().collect();
        v.sort_by_key(|h| h.end());
        v
    }

    /// Habit reminders still to come, with when they fire next.
    pub fn pending_habit_reminders(&self) -> Vec<(Habit, Timestamp)> {
        let now = now_ts();
        self.habits
            .iter()
            .filter_map(|h| h.next_reminder(self.ticks_of(&h.id), now).map(|at| (h.clone(), at)))
            .collect()
    }

    pub fn add_habit(&mut self, input: HabitInput, cx: &mut Context<Self>) {
        let name = input.name.trim();
        if name.is_empty() {
            return;
        }
        let mut h = Habit::new(name, input.start, input.days);
        h.reminder_min = input.reminder_min;
        h.settle_reminder(now_ts());
        let r = self.db.upsert_habit(&h);
        if self.report(r).is_some() {
            self.set_flash(format!(
                "Tracking \"{}\" for {} days, until {}",
                h.name,
                h.days,
                h.end().format("%a %-d %b")
            ));
        }
        self.reload();
        cx.notify();
    }

    pub fn edit_habit(&mut self, id: &str, input: HabitInput, cx: &mut Context<Self>) {
        let Some(mut h) = self.habit(id).cloned() else { return };
        let reminder_changed = h.reminder_min != input.reminder_min || h.start != input.start;
        h.name = input.name.trim().to_string();
        h.start = input.start;
        h.days = input.days.clamp(1, crate::habit::MAX_DAYS);
        h.reminder_min = input.reminder_min;
        if reminder_changed {
            h.settle_reminder(now_ts());
        }
        h.updated_at = now_ts();
        let r = self.db.upsert_habit(&h);
        self.report(r);
        self.reload();
        cx.notify();
    }

    pub fn delete_habit(&mut self, id: &str, cx: &mut Context<Self>) {
        let r = self.db.delete_habit(id);
        self.report(r);
        self.reload();
        cx.notify();
    }

    /// Tick or untick a day. Only today and earlier days inside the habit's
    /// range can be ticked; a closed (incomplete) habit stays as it is.
    pub fn toggle_habit_day(&mut self, habit_id: &str, date: NaiveDate, cx: &mut Context<Self>) {
        let Some(h) = self.habit(habit_id) else { return };
        if !h.contains(date) || date > today() || h.closed_incomplete {
            return;
        }
        let ticked = self.ticks_of(habit_id).contains_key(&date);
        let r = self.db.set_habit_tick(habit_id, date, (!ticked).then(now_ts));
        self.report(r);
        self.reload();
        cx.notify();
    }

    /// Unfinished habit: keep it as incomplete history.
    pub fn skip_habit(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(mut h) = self.habit(id).cloned() else { return };
        h.closed_incomplete = true;
        h.updated_at = now_ts();
        let r = self.db.upsert_habit(&h);
        if self.report(r).is_some() {
            self.set_flash(format!("Saved \"{}\" as incomplete", h.name));
        }
        self.reload();
        cx.notify();
    }

    /// Unfinished habit: keep this run as incomplete and start it again today.
    pub fn restart_habit(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(mut old) = self.habit(id).cloned() else { return };
        let now = now_ts();
        old.closed_incomplete = true;
        old.updated_at = now;
        let new = old.restart(today(), now);
        let r = self.db.upsert_habit(&old).and_then(|_| self.db.upsert_habit(&new));
        if self.report(r).is_some() {
            self.set_flash(format!(
                "Restarted \"{}\" for {} days, until {}",
                new.name,
                new.days,
                new.end().format("%a %-d %b")
            ));
        }
        self.reload();
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Pocket
    // ------------------------------------------------------------------

    pub fn pocket_item(&self, id: &str) -> Option<&PocketItem> {
        self.pocket.iter().find(|p| p.id == id)
    }

    /// Categories in use, sorted, each spelled as first typed. There are no
    /// built-in ones: a category exists while an item uses it.
    pub fn pocket_categories(&self) -> Vec<String> {
        let mut v: Vec<String> = Vec::new();
        for p in self.pocket.iter().rev() {
            let cat = p.category.trim();
            if !cat.is_empty() && !v.iter().any(|c| c.eq_ignore_ascii_case(cat)) {
                v.push(cat.to_string());
            }
        }
        v.sort_by_key(|c| c.to_lowercase());
        v
    }

    /// Reuse an existing category's spelling when only the case differs.
    fn canonical_category(&self, cat: &str) -> String {
        let cat = cat.trim();
        self.pocket_categories().into_iter().find(|c| c.eq_ignore_ascii_case(cat)).unwrap_or_else(|| cat.to_string())
    }

    /// Insert or update a Pocket item; returns its id.
    pub fn save_pocket(&mut self, mut item: PocketItem, cx: &mut Context<Self>) -> Option<String> {
        item.name = item.name.trim().to_string();
        item.description = item.description.trim().to_string();
        item.category = self.canonical_category(&item.category);
        if self.pocket_item(&item.id).is_some() {
            item.updated_at = now_ts();
        }
        let r = self.db.upsert_pocket(&item);
        let ok = self.report(r).is_some();
        self.reload();
        cx.notify();
        ok.then_some(item.id)
    }

    pub fn delete_pocket(&mut self, id: &str, cx: &mut Context<Self>) {
        let r = self.db.delete_pocket(id);
        self.report(r);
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
        let mut v: Vec<Todo> = self.todos.iter().filter(|t| t.date == date && t.status == status).cloned().collect();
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

    /// Alt + drag in the Weekly view: a fresh copy of the task (and its
    /// subtasks, unchecked) on `date`.
    pub fn duplicate_task(&mut self, id: &str, date: NaiveDate, cx: &mut Context<Self>) {
        let Some(src) = self.todo(id).cloned() else { return };
        let copy = src.fresh_copy(date);
        let subs: Vec<Subtask> = self.subtasks_of(id).cloned().collect();
        let r = self.db.upsert_todo(&copy);
        if self.report(r).is_some() {
            for s in subs {
                let r = self.db.upsert_subtask(&Subtask::new(&copy.id, s.title, s.sort_order));
                self.report(r);
            }
            self.set_flash(format!("Copied \"{}\" to {}", copy.title, date.format("%a %-d %b")));
        }
        self.reload();
        cx.notify();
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
        let keep: std::collections::HashSet<&str> =
            drafts.iter().filter(|d| !d.title.trim().is_empty()).filter_map(|d| d.id.as_deref()).collect();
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
            let schedule_changed =
                t.date != input.date || t.time_min != input.time_min || t.reminder_offset != input.reminder_offset;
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
            self.set_flash(format!("Reminder set for {}", to_local(r.remind_at).format("%a %d %b, %H:%M")));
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

    /// Everything as backup JSON (encrypted by the caller before writing).
    pub fn backup_json(&self) -> anyhow::Result<zeroize::Zeroizing<String>> {
        Ok(zeroize::Zeroizing::new(self.db.snapshot()?.to_json()?))
    }

    /// Apply a backup that was read (and decrypted) by the Settings page.
    pub fn import_backup(&mut self, backup: Backup, replace: bool, cx: &mut Context<Self>) {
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
                "Imported {} tasks, {} subtasks, {} reminders, {} sessions, {} habits, {} Pocket items ({})",
                backup.todos.len(),
                backup.subtasks.len(),
                backup.reminders.len(),
                backup.pomodoro_sessions.len(),
                backup.habits.len(),
                backup.pocket_items.len(),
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

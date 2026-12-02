//! Versioned JSON backup file for export / import.

use anyhow::{Result, bail};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::habit::{Habit, HabitTick};
use crate::model::*;

/// 1 = flat todos; 2 = kanban tasks (status, date, time, reminder offset) + subtasks;
/// 3 = habits with their ticks, and Pocket items.
pub const BACKUP_SCHEMA_VERSION: u32 = 3;
const APP_TAG: &str = "ZeroOne";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Backup {
    pub app: String,
    pub schema_version: u32,
    pub exported_at: Timestamp,
    #[serde(default)]
    pub todos: Vec<Todo>,
    #[serde(default)]
    pub subtasks: Vec<Subtask>,
    #[serde(default)]
    pub pomodoro_sessions: Vec<PomodoroSession>,
    #[serde(default)]
    pub reminders: Vec<Reminder>,
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub habits: Vec<Habit>,
    #[serde(default)]
    pub habit_ticks: Vec<HabitTick>,
    #[serde(default)]
    pub pocket_items: Vec<PocketItem>,
}

impl Backup {
    pub fn new(
        todos: Vec<Todo>,
        subtasks: Vec<Subtask>,
        pomodoro_sessions: Vec<PomodoroSession>,
        reminders: Vec<Reminder>,
        settings: Settings,
    ) -> Self {
        Self {
            app: APP_TAG.into(),
            schema_version: BACKUP_SCHEMA_VERSION,
            exported_at: now_ts(),
            todos,
            subtasks,
            pomodoro_sessions,
            reminders,
            settings,
            habits: vec![],
            habit_ticks: vec![],
            pocket_items: vec![],
        }
    }

    /// Upgrade rows from older schema versions so they can be written as-is.
    pub fn normalized(&self) -> Backup {
        let mut b = self.clone();
        if b.schema_version < 2 {
            for t in &mut b.todos {
                // v1: 0=none,1=low,2=medium,3=high; done was "has completed_at"
                if t.priority == 0 {
                    t.priority = Priority::Medium as i64;
                }
                if t.completed_at.is_some() {
                    t.status = TaskStatus::Done;
                }
            }
        }
        for t in &mut b.todos {
            if t.date == NaiveDate::default() {
                t.date = to_local(t.due_at.unwrap_or(t.created_at)).date_naive();
            }
            if t.origin_date == NaiveDate::default() {
                t.origin_date = t.date;
            }
        }
        b
    }

    pub fn to_json(&self) -> Result<String> {
        Ok(serde_json::to_string_pretty(self)?)
    }

    pub fn from_json(s: &str) -> Result<Self> {
        let b: Backup = serde_json::from_str(s)?;
        if b.app != APP_TAG {
            bail!("This file is not a ZeroOne backup.");
        }
        if b.schema_version > BACKUP_SCHEMA_VERSION {
            bail!("Backup was made by a newer ZeroOne (schema {}). Please update the app.", b.schema_version);
        }
        Ok(b)
    }

    pub fn default_file_name() -> String {
        format!("zeroone-backup-{}.zob", chrono::Local::now().format("%Y%m%d"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;

    fn day() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, 29).unwrap()
    }

    fn sample_db() -> Db {
        let db = Db::open_in_memory().unwrap();
        let mut t = Todo::new("task", day());
        t.time_min = Some(540);
        t.reminder_offset = Some(5);
        t.status = TaskStatus::InProgress;
        db.upsert_todo(&t).unwrap();
        db.upsert_subtask(&Subtask::new(&t.id, "step one", 0)).unwrap();
        let mut r = Reminder::new("drink water", 5000, Recurrence::Daily);
        r.todo_id = Some(t.id.clone());
        db.upsert_reminder(&r).unwrap();
        db.insert_session(&PomodoroSession {
            id: new_id(),
            todo_id: Some(t.id.clone()),
            kind: PomodoroKind::Focus,
            started_at: 1,
            ended_at: 2,
            completed: true,
        })
        .unwrap();
        db.save_settings(&Settings { focus_minutes: 40, ..Default::default() }).unwrap();
        let mut h = Habit::new("walk", day(), 21);
        h.reminder_min = Some(420);
        db.upsert_habit(&h).unwrap();
        db.set_habit_tick(&h.id, day(), Some(1_764_400_000)).unwrap();
        let mut p = PocketItem::new(PocketKind::Link, "docs", "https://gpui.rs");
        p.category = "Learning".into();
        db.upsert_pocket(&p).unwrap();
        db
    }

    #[test]
    fn roundtrip_replace() {
        let src = sample_db();
        let json = src.snapshot().unwrap().to_json().unwrap();
        let backup = Backup::from_json(&json).unwrap();

        let mut dst = Db::open_in_memory().unwrap();
        dst.upsert_todo(&Todo::new("will be wiped", day())).unwrap();
        dst.apply_backup(&backup, true).unwrap();

        let a = src.snapshot().unwrap();
        let b = dst.snapshot().unwrap();
        assert_eq!(a.todos, b.todos);
        assert_eq!(a.subtasks, b.subtasks);
        assert_eq!(a.reminders, b.reminders);
        assert_eq!(a.pomodoro_sessions, b.pomodoro_sessions);
        assert_eq!(b.settings.focus_minutes, 40);
        assert_eq!((a.habits.len(), a.habit_ticks.len(), a.pocket_items.len()), (1, 1, 1));
        assert_eq!(a.habits, b.habits);
        assert_eq!(a.habit_ticks, b.habit_ticks);
        assert_eq!(a.pocket_items, b.pocket_items);
    }

    #[test]
    fn imports_v2_backup_without_phase_2_data() {
        let json = r#"{"app":"ZeroOne","schema_version":2,"exported_at":0,"todos":[],"settings":{}}"#;
        let b = Backup::from_json(json).unwrap();
        assert!(b.habits.is_empty() && b.habit_ticks.is_empty() && b.pocket_items.is_empty());
        let mut db = sample_db();
        db.apply_backup(&b, false).unwrap();
        assert_eq!(db.list_habits().unwrap().len(), 1);
    }

    #[test]
    fn merge_keeps_newer_rows() {
        let src = sample_db();
        let backup = src.snapshot().unwrap();

        let mut dst = Db::open_in_memory().unwrap();
        let mut local = backup.todos[0].clone();
        local.title = "edited locally later".into();
        local.updated_at += 100;
        dst.upsert_todo(&local).unwrap();
        let extra = Todo::new("only local", day());
        dst.upsert_todo(&extra).unwrap();

        dst.apply_backup(&backup, false).unwrap();
        let todos = dst.list_todos().unwrap();
        assert_eq!(todos.len(), 2);
        assert!(todos.iter().any(|t| t.title == "edited locally later"));
        assert!(todos.iter().any(|t| t.title == "only local"));
        assert_eq!(dst.list_subtasks().unwrap().len(), 1);
        assert_eq!(dst.list_reminders().unwrap().len(), 1);
    }

    #[test]
    fn imports_v1_backup() {
        let json = r#"{"app":"ZeroOne","schema_version":1,"exported_at":0,
            "todos":[{"id":"x","title":"old","priority":0,"due_at":null,"completed_at":10,
                      "pomodoros_done":2,"sort_order":0,"created_at":1764400000,"updated_at":1764400000}]}"#;
        let b = Backup::from_json(json).unwrap();
        let mut db = Db::open_in_memory().unwrap();
        db.apply_backup(&b, true).unwrap();
        let t = &db.list_todos().unwrap()[0];
        assert_eq!(t.status, TaskStatus::Done);
        assert_eq!(t.prio(), Priority::Medium);
        assert_eq!(t.date, to_local(1764400000).date_naive());
        assert_eq!(t.pomodoros_done, 2);
    }

    #[test]
    fn rejects_foreign_or_future_files() {
        assert!(Backup::from_json(r#"{"app":"Other","schema_version":1,"exported_at":0}"#).is_err());
        assert!(Backup::from_json(r#"{"app":"ZeroOne","schema_version":99,"exported_at":0}"#).is_err());
        assert!(Backup::from_json(r#"{"app":"ZeroOne","schema_version":1,"exported_at":0}"#).is_ok());
    }
}

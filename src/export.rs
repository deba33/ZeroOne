//! Versioned JSON backup file for export / import.

use std::path::Path;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

use crate::model::*;

pub const BACKUP_SCHEMA_VERSION: u32 = 1;
const APP_TAG: &str = "ZeroOne";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Backup {
    pub app: String,
    pub schema_version: u32,
    pub exported_at: Timestamp,
    #[serde(default)]
    pub todos: Vec<Todo>,
    #[serde(default)]
    pub pomodoro_sessions: Vec<PomodoroSession>,
    #[serde(default)]
    pub reminders: Vec<Reminder>,
    #[serde(default)]
    pub settings: Settings,
}

impl Backup {
    pub fn new(
        todos: Vec<Todo>,
        pomodoro_sessions: Vec<PomodoroSession>,
        reminders: Vec<Reminder>,
        settings: Settings,
    ) -> Self {
        Self {
            app: APP_TAG.into(),
            schema_version: BACKUP_SCHEMA_VERSION,
            exported_at: now_ts(),
            todos,
            pomodoro_sessions,
            reminders,
            settings,
        }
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
            bail!(
                "Backup was made by a newer ZeroOne (schema {}). Please update the app.",
                b.schema_version
            );
        }
        Ok(b)
    }

    pub fn write_to(&self, path: &Path) -> Result<()> {
        std::fs::write(path, self.to_json()?)?;
        Ok(())
    }

    pub fn read_from(path: &Path) -> Result<Self> {
        Self::from_json(&std::fs::read_to_string(path)?)
    }

    pub fn default_file_name() -> String {
        format!("zeroone-backup-{}.json", chrono::Local::now().format("%Y%m%d"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;

    fn sample_db() -> Db {
        let db = Db::open_in_memory().unwrap();
        let t = Todo::new("task");
        db.upsert_todo(&t).unwrap();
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
        db
    }

    #[test]
    fn roundtrip_replace() {
        let src = sample_db();
        let json = src.snapshot().unwrap().to_json().unwrap();
        let backup = Backup::from_json(&json).unwrap();

        let mut dst = Db::open_in_memory().unwrap();
        dst.upsert_todo(&Todo::new("will be wiped")).unwrap();
        dst.apply_backup(&backup, true).unwrap();

        let a = src.snapshot().unwrap();
        let b = dst.snapshot().unwrap();
        assert_eq!(a.todos, b.todos);
        assert_eq!(a.reminders, b.reminders);
        assert_eq!(a.pomodoro_sessions, b.pomodoro_sessions);
        assert_eq!(b.settings.focus_minutes, 40);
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
        let extra = Todo::new("only local");
        dst.upsert_todo(&extra).unwrap();

        dst.apply_backup(&backup, false).unwrap();
        let todos = dst.list_todos().unwrap();
        assert_eq!(todos.len(), 2);
        assert!(todos.iter().any(|t| t.title == "edited locally later"));
        assert!(todos.iter().any(|t| t.title == "only local"));
        assert_eq!(dst.list_reminders().unwrap().len(), 1);
    }

    #[test]
    fn rejects_foreign_or_future_files() {
        assert!(Backup::from_json(r#"{"app":"Other","schema_version":1,"exported_at":0}"#).is_err());
        assert!(Backup::from_json(r#"{"app":"ZeroOne","schema_version":99,"exported_at":0}"#).is_err());
        assert!(Backup::from_json(r#"{"app":"ZeroOne","schema_version":1,"exported_at":0}"#).is_ok());
    }
}

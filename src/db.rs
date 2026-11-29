//! SQLite persistence. One file at `%APPDATA%\ZeroOne\data\zeroone.db`.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use chrono::NaiveDate;
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::model::*;

const SCHEMA_VERSION: i64 = 2;

pub struct Db {
    conn: Connection,
    path: Option<PathBuf>,
}

pub fn data_dir() -> PathBuf {
    directories::ProjectDirs::from("", "", "ZeroOne")
        .map(|d| d.data_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."))
}

const TODO_COLS: &str = "id,title,notes,priority,status,date,origin_date,time_min,reminder_offset,reminder_fired_at,\
     carry_declined,completed_at,pomodoros_done,sort_order,created_at,updated_at";

impl Db {
    pub fn open_default() -> Result<Self> {
        let dir = data_dir();
        std::fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
        Self::open(&dir.join("zeroone.db"))
    }

    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        let mut db = Self { conn, path: Some(path.to_path_buf()) };
        db.migrate()?;
        Ok(db)
    }

    #[cfg(test)]
    pub fn open_in_memory() -> Result<Self> {
        let mut db = Self { conn: Connection::open_in_memory()?, path: None };
        db.migrate()?;
        Ok(db)
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    fn migrate(&mut self) -> Result<()> {
        self.conn.pragma_update(None, "journal_mode", "WAL")?;
        self.conn.pragma_update(None, "foreign_keys", "ON")?;
        let version: i64 = self.conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        let tx = self.conn.transaction()?;
        if version < 1 {
            tx.execute_batch(
                r#"
                CREATE TABLE IF NOT EXISTS todos (
                    id TEXT PRIMARY KEY,
                    title TEXT NOT NULL,
                    notes TEXT NOT NULL DEFAULT '',
                    priority INTEGER NOT NULL DEFAULT 0,
                    due_at INTEGER,
                    completed_at INTEGER,
                    pomodoros_done INTEGER NOT NULL DEFAULT 0,
                    sort_order INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS pomodoro_sessions (
                    id TEXT PRIMARY KEY,
                    todo_id TEXT REFERENCES todos(id) ON DELETE SET NULL,
                    kind TEXT NOT NULL,
                    started_at INTEGER NOT NULL,
                    ended_at INTEGER NOT NULL,
                    completed INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS reminders (
                    id TEXT PRIMARY KEY,
                    title TEXT NOT NULL,
                    notes TEXT NOT NULL DEFAULT '',
                    remind_at INTEGER NOT NULL,
                    recurrence TEXT NOT NULL DEFAULT 'none',
                    recurrence_n INTEGER NOT NULL DEFAULT 0,
                    todo_id TEXT REFERENCES todos(id) ON DELETE SET NULL,
                    enabled INTEGER NOT NULL DEFAULT 1,
                    last_fired_at INTEGER,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE TABLE IF NOT EXISTS settings (
                    key TEXT PRIMARY KEY,
                    value TEXT NOT NULL
                );
                "#,
            )?;
        }
        if version < 2 {
            // Kanban tasks: status, planned day, time, reminder offset, subtasks.
            // Old priorities were 0=none,1=low,2=medium,3=high; "none" becomes medium.
            tx.execute_batch(
                r#"
                ALTER TABLE todos ADD COLUMN status TEXT NOT NULL DEFAULT 'todo';
                ALTER TABLE todos ADD COLUMN date TEXT NOT NULL DEFAULT '';
                ALTER TABLE todos ADD COLUMN origin_date TEXT NOT NULL DEFAULT '';
                ALTER TABLE todos ADD COLUMN time_min INTEGER;
                ALTER TABLE todos ADD COLUMN reminder_offset INTEGER;
                ALTER TABLE todos ADD COLUMN reminder_fired_at INTEGER;
                ALTER TABLE todos ADD COLUMN carry_declined INTEGER NOT NULL DEFAULT 0;
                UPDATE todos SET status = 'done' WHERE completed_at IS NOT NULL;
                UPDATE todos SET priority = 2 WHERE priority = 0;
                UPDATE todos SET date = date(COALESCE(due_at, created_at), 'unixepoch', 'localtime') WHERE date = '';
                UPDATE todos SET origin_date = date WHERE origin_date = '';
                CREATE TABLE IF NOT EXISTS subtasks (
                    id TEXT PRIMARY KEY,
                    todo_id TEXT NOT NULL REFERENCES todos(id) ON DELETE CASCADE,
                    title TEXT NOT NULL,
                    done INTEGER NOT NULL DEFAULT 0,
                    sort_order INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_todos_date ON todos(date);
                CREATE INDEX IF NOT EXISTS idx_subtasks_todo ON subtasks(todo_id);
                "#,
            )?;
        }
        tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        tx.commit()?;
        Ok(())
    }

    // ---------- todos ----------

    pub fn list_todos(&self) -> Result<Vec<Todo>> {
        let mut st = self.conn.prepare(&format!("SELECT {TODO_COLS} FROM todos ORDER BY date, created_at"))?;
        let rows = st.query_map([], todo_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn upsert_todo(&self, t: &Todo) -> Result<()> {
        upsert_todo(&self.conn, t)
    }

    pub fn delete_todo(&self, id: &str) -> Result<()> {
        self.conn.execute("DELETE FROM todos WHERE id=?1", [id])?;
        Ok(())
    }

    pub fn increment_pomodoros(&self, todo_id: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE todos SET pomodoros_done = pomodoros_done + 1, updated_at=?2 WHERE id=?1",
            params![todo_id, now_ts()],
        )?;
        Ok(())
    }

    // ---------- subtasks ----------

    pub fn list_subtasks(&self) -> Result<Vec<Subtask>> {
        let mut st = self.conn.prepare(
            "SELECT id,todo_id,title,done,sort_order,created_at,updated_at FROM subtasks ORDER BY sort_order, created_at",
        )?;
        let rows = st.query_map([], subtask_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn upsert_subtask(&self, s: &Subtask) -> Result<()> {
        upsert_subtask(&self.conn, s)
    }

    pub fn delete_subtask(&self, id: &str) -> Result<()> {
        self.conn.execute("DELETE FROM subtasks WHERE id=?1", [id])?;
        Ok(())
    }

    // ---------- pomodoro sessions ----------

    pub fn insert_session(&self, s: &PomodoroSession) -> Result<()> {
        upsert_session(&self.conn, s)
    }

    pub fn list_sessions(&self) -> Result<Vec<PomodoroSession>> {
        let mut st = self.conn.prepare(
            "SELECT id,todo_id,kind,started_at,ended_at,completed FROM pomodoro_sessions ORDER BY started_at",
        )?;
        let rows = st.query_map([], session_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Sessions started at or after `since`, oldest first.
    pub fn sessions_since(&self, since: Timestamp) -> Result<Vec<PomodoroSession>> {
        let mut st = self.conn.prepare(
            "SELECT id,todo_id,kind,started_at,ended_at,completed FROM pomodoro_sessions
             WHERE started_at >= ?1 ORDER BY started_at",
        )?;
        let rows = st.query_map([since], session_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Completed focus sessions that ended at or after `since`.
    pub fn focus_count_since(&self, since: Timestamp) -> Result<i64> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM pomodoro_sessions WHERE kind='focus' AND completed=1 AND ended_at>=?1",
            [since],
            |r| r.get(0),
        )?)
    }

    // ---------- reminders ----------

    pub fn list_reminders(&self) -> Result<Vec<Reminder>> {
        let mut st = self.conn.prepare(
            "SELECT id,title,notes,remind_at,recurrence,recurrence_n,todo_id,enabled,last_fired_at,created_at,updated_at
             FROM reminders ORDER BY enabled DESC, remind_at",
        )?;
        let rows = st.query_map([], reminder_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn upsert_reminder(&self, r: &Reminder) -> Result<()> {
        upsert_reminder(&self.conn, r)
    }

    pub fn delete_reminder(&self, id: &str) -> Result<()> {
        self.conn.execute("DELETE FROM reminders WHERE id=?1", [id])?;
        Ok(())
    }

    // ---------- settings ----------

    pub fn load_settings(&self) -> Result<Settings> {
        let json: Option<String> = self
            .conn
            .query_row("SELECT value FROM settings WHERE key='app'", [], |r| r.get(0))
            .optional()?;
        Ok(json
            .and_then(|j| serde_json::from_str(&j).ok())
            .unwrap_or_default())
    }

    pub fn save_settings(&self, s: &Settings) -> Result<()> {
        save_settings(&self.conn, s)
    }

    // ---------- bulk (export / import) ----------

    pub fn snapshot(&self) -> Result<crate::export::Backup> {
        Ok(crate::export::Backup::new(
            self.list_todos()?,
            self.list_subtasks()?,
            self.list_sessions()?,
            self.list_reminders()?,
            self.load_settings()?,
        ))
    }

    /// Apply a backup. `replace` wipes everything first; otherwise rows are
    /// merged by id and the newer `updated_at` wins.
    pub fn apply_backup(&mut self, b: &crate::export::Backup, replace: bool) -> Result<()> {
        let b = b.normalized();
        let tx = self.conn.transaction()?;
        if replace {
            tx.execute_batch(
                "DELETE FROM pomodoro_sessions; DELETE FROM reminders; DELETE FROM subtasks; DELETE FROM todos; DELETE FROM settings;",
            )?;
        }
        for t in &b.todos {
            let existing: Option<i64> = tx
                .query_row("SELECT updated_at FROM todos WHERE id=?1", [&t.id], |r| r.get(0))
                .optional()?;
            if existing.is_none_or(|u| t.updated_at >= u) {
                upsert_todo(&tx, t)?;
            }
        }
        for s in &b.subtasks {
            let parent_exists: bool = tx
                .query_row("SELECT 1 FROM todos WHERE id=?1", [&s.todo_id], |_| Ok(true))
                .optional()?
                .unwrap_or(false);
            if !parent_exists {
                continue;
            }
            let existing: Option<i64> = tx
                .query_row("SELECT updated_at FROM subtasks WHERE id=?1", [&s.id], |r| r.get(0))
                .optional()?;
            if existing.is_none_or(|u| s.updated_at >= u) {
                upsert_subtask(&tx, s)?;
            }
        }
        for r in &b.reminders {
            let existing: Option<i64> = tx
                .query_row("SELECT updated_at FROM reminders WHERE id=?1", [&r.id], |row| row.get(0))
                .optional()?;
            if existing.is_none_or(|u| r.updated_at >= u) {
                upsert_reminder(&tx, r)?;
            }
        }
        for s in &b.pomodoro_sessions {
            // A session may point at a todo that no longer exists.
            let mut s = s.clone();
            if let Some(tid) = &s.todo_id {
                let exists: bool = tx
                    .query_row("SELECT 1 FROM todos WHERE id=?1", [tid], |_| Ok(true))
                    .optional()?
                    .unwrap_or(false);
                if !exists {
                    s.todo_id = None;
                }
            }
            upsert_session(&tx, &s)?;
        }
        if replace {
            save_settings(&tx, &b.settings)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Copy the live database file next to itself as a `.bak`.
    pub fn backup_file(&self) -> Result<Option<PathBuf>> {
        let Some(path) = &self.path else { return Ok(None) };
        let bak = path.with_extension(format!("{}.bak", chrono::Local::now().format("%Y%m%d-%H%M%S")));
        self.conn.execute("VACUUM INTO ?1", [bak.to_string_lossy()])?;
        Ok(Some(bak))
    }
}

fn date_str(d: NaiveDate) -> String {
    d.format("%Y-%m-%d").to_string()
}

fn parse_date(s: &str) -> NaiveDate {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap_or_else(|_| today())
}

fn upsert_todo(conn: &Connection, t: &Todo) -> Result<()> {
    conn.execute(
        &format!(
            "INSERT INTO todos ({TODO_COLS}) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)
             ON CONFLICT(id) DO UPDATE SET title=excluded.title, notes=excluded.notes, priority=excluded.priority,
               status=excluded.status, date=excluded.date, origin_date=excluded.origin_date,
               time_min=excluded.time_min, reminder_offset=excluded.reminder_offset,
               reminder_fired_at=excluded.reminder_fired_at, carry_declined=excluded.carry_declined,
               completed_at=excluded.completed_at, pomodoros_done=excluded.pomodoros_done,
               sort_order=excluded.sort_order, created_at=excluded.created_at, updated_at=excluded.updated_at"
        ),
        params![
            t.id,
            t.title,
            t.notes,
            t.priority,
            t.status.as_str(),
            date_str(t.date),
            date_str(t.origin_date),
            t.time_min,
            t.reminder_offset,
            t.reminder_fired_at,
            t.carry_declined,
            t.completed_at,
            t.pomodoros_done,
            t.sort_order,
            t.created_at,
            t.updated_at
        ],
    )?;
    Ok(())
}

fn upsert_subtask(conn: &Connection, s: &Subtask) -> Result<()> {
    conn.execute(
        "INSERT INTO subtasks (id,todo_id,title,done,sort_order,created_at,updated_at) VALUES (?1,?2,?3,?4,?5,?6,?7)
         ON CONFLICT(id) DO UPDATE SET todo_id=excluded.todo_id, title=excluded.title, done=excluded.done,
           sort_order=excluded.sort_order, created_at=excluded.created_at, updated_at=excluded.updated_at",
        params![s.id, s.todo_id, s.title, s.done, s.sort_order, s.created_at, s.updated_at],
    )?;
    Ok(())
}

fn upsert_session(conn: &Connection, s: &PomodoroSession) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO pomodoro_sessions (id,todo_id,kind,started_at,ended_at,completed)
         VALUES (?1,?2,?3,?4,?5,?6)",
        params![s.id, s.todo_id, s.kind.as_str(), s.started_at, s.ended_at, s.completed],
    )?;
    Ok(())
}

fn upsert_reminder(conn: &Connection, r: &Reminder) -> Result<()> {
    conn.execute(
        "INSERT INTO reminders (id,title,notes,remind_at,recurrence,recurrence_n,todo_id,enabled,last_fired_at,created_at,updated_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)
         ON CONFLICT(id) DO UPDATE SET title=excluded.title, notes=excluded.notes, remind_at=excluded.remind_at,
           recurrence=excluded.recurrence, recurrence_n=excluded.recurrence_n, todo_id=excluded.todo_id,
           enabled=excluded.enabled, last_fired_at=excluded.last_fired_at, created_at=excluded.created_at,
           updated_at=excluded.updated_at",
        params![
            r.id, r.title, r.notes, r.remind_at, r.recurrence.kind_str(), r.recurrence.n(), r.todo_id,
            r.enabled, r.last_fired_at, r.created_at, r.updated_at
        ],
    )?;
    Ok(())
}

fn save_settings(conn: &Connection, s: &Settings) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO settings (key,value) VALUES ('app', ?1)",
        [serde_json::to_string(s)?],
    )?;
    Ok(())
}

fn todo_from_row(r: &Row) -> rusqlite::Result<Todo> {
    Ok(Todo {
        id: r.get(0)?,
        title: r.get(1)?,
        notes: r.get(2)?,
        priority: r.get(3)?,
        status: TaskStatus::parse(&r.get::<_, String>(4)?),
        date: parse_date(&r.get::<_, String>(5)?),
        origin_date: parse_date(&r.get::<_, String>(6)?),
        time_min: r.get(7)?,
        reminder_offset: r.get(8)?,
        reminder_fired_at: r.get(9)?,
        carry_declined: r.get(10)?,
        due_at: None,
        completed_at: r.get(11)?,
        pomodoros_done: r.get(12)?,
        sort_order: r.get(13)?,
        created_at: r.get(14)?,
        updated_at: r.get(15)?,
    })
}

fn subtask_from_row(r: &Row) -> rusqlite::Result<Subtask> {
    Ok(Subtask {
        id: r.get(0)?,
        todo_id: r.get(1)?,
        title: r.get(2)?,
        done: r.get(3)?,
        sort_order: r.get(4)?,
        created_at: r.get(5)?,
        updated_at: r.get(6)?,
    })
}

fn session_from_row(r: &Row) -> rusqlite::Result<PomodoroSession> {
    Ok(PomodoroSession {
        id: r.get(0)?,
        todo_id: r.get(1)?,
        kind: PomodoroKind::parse(&r.get::<_, String>(2)?),
        started_at: r.get(3)?,
        ended_at: r.get(4)?,
        completed: r.get(5)?,
    })
}

fn reminder_from_row(r: &Row) -> rusqlite::Result<Reminder> {
    let kind: String = r.get(4)?;
    let n: u32 = r.get(5)?;
    Ok(Reminder {
        id: r.get(0)?,
        title: r.get(1)?,
        notes: r.get(2)?,
        remind_at: r.get(3)?,
        recurrence: Recurrence::from_parts(&kind, n),
        todo_id: r.get(6)?,
        enabled: r.get(7)?,
        last_fired_at: r.get(8)?,
        created_at: r.get(9)?,
        updated_at: r.get(10)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, 29).unwrap()
    }

    #[test]
    fn todo_crud() {
        let db = Db::open_in_memory().unwrap();
        let mut t = Todo::new("write code", day());
        t.time_min = Some(600);
        t.reminder_offset = Some(15);
        db.upsert_todo(&t).unwrap();
        t.title = "write more code".into();
        t.status = TaskStatus::InProgress;
        db.upsert_todo(&t).unwrap();
        db.increment_pomodoros(&t.id).unwrap();
        let all = db.list_todos().unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].title, "write more code");
        assert_eq!(all[0].status, TaskStatus::InProgress);
        assert_eq!(all[0].date, day());
        assert_eq!(all[0].time_min, Some(600));
        assert_eq!(all[0].reminder_offset, Some(15));
        assert_eq!(all[0].pomodoros_done, 1);
        db.delete_todo(&t.id).unwrap();
        assert!(db.list_todos().unwrap().is_empty());
    }

    #[test]
    fn subtasks_cascade_with_parent() {
        let db = Db::open_in_memory().unwrap();
        let t = Todo::new("parent", day());
        db.upsert_todo(&t).unwrap();
        let mut s = Subtask::new(&t.id, "child", 0);
        db.upsert_subtask(&s).unwrap();
        s.done = true;
        db.upsert_subtask(&s).unwrap();
        assert_eq!(db.list_subtasks().unwrap(), vec![s]);
        db.delete_todo(&t.id).unwrap();
        assert!(db.list_subtasks().unwrap().is_empty());
    }

    #[test]
    fn migrates_v1_todos() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE todos (id TEXT PRIMARY KEY, title TEXT NOT NULL, notes TEXT NOT NULL DEFAULT '',
               priority INTEGER NOT NULL DEFAULT 0, due_at INTEGER, completed_at INTEGER,
               pomodoros_done INTEGER NOT NULL DEFAULT 0, sort_order INTEGER NOT NULL DEFAULT 0,
               created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL);
             CREATE TABLE pomodoro_sessions (id TEXT PRIMARY KEY, todo_id TEXT, kind TEXT NOT NULL,
               started_at INTEGER NOT NULL, ended_at INTEGER NOT NULL, completed INTEGER NOT NULL);
             CREATE TABLE reminders (id TEXT PRIMARY KEY, title TEXT NOT NULL, notes TEXT NOT NULL DEFAULT '',
               remind_at INTEGER NOT NULL, recurrence TEXT NOT NULL DEFAULT 'none', recurrence_n INTEGER NOT NULL DEFAULT 0,
               todo_id TEXT, enabled INTEGER NOT NULL DEFAULT 1, last_fired_at INTEGER,
               created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL);
             CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             INSERT INTO todos (id,title,priority,completed_at,created_at,updated_at) VALUES ('a','old done',0,5,1,1);
             INSERT INTO todos (id,title,priority,created_at,updated_at) VALUES ('b','old open',3,1,1);
             PRAGMA user_version = 1;",
        )
        .unwrap();
        let mut db = Db { conn, path: None };
        db.migrate().unwrap();
        let todos = db.list_todos().unwrap();
        let a = todos.iter().find(|t| t.id == "a").unwrap();
        let b = todos.iter().find(|t| t.id == "b").unwrap();
        assert_eq!(a.status, TaskStatus::Done);
        assert_eq!(a.prio(), Priority::Medium);
        assert_eq!(b.status, TaskStatus::Todo);
        assert_eq!(b.prio(), Priority::High);
        assert_eq!(b.date, b.origin_date);
    }

    #[test]
    fn reminder_roundtrip_keeps_recurrence() {
        let db = Db::open_in_memory().unwrap();
        let r = Reminder::new("stretch", 1000, Recurrence::EveryNMinutes(45));
        db.upsert_reminder(&r).unwrap();
        assert_eq!(db.list_reminders().unwrap()[0], r);
    }

    #[test]
    fn settings_default_then_saved() {
        let db = Db::open_in_memory().unwrap();
        assert_eq!(db.load_settings().unwrap(), Settings::default());
        let s = Settings { focus_minutes: 50, ..Default::default() };
        db.save_settings(&s).unwrap();
        assert_eq!(db.load_settings().unwrap().focus_minutes, 50);
    }

    #[test]
    fn deleting_todo_unlinks_sessions() {
        let db = Db::open_in_memory().unwrap();
        let t = Todo::new("x", day());
        db.upsert_todo(&t).unwrap();
        db.insert_session(&PomodoroSession {
            id: new_id(),
            todo_id: Some(t.id.clone()),
            kind: PomodoroKind::Focus,
            started_at: 0,
            ended_at: 1500,
            completed: true,
        })
        .unwrap();
        db.delete_todo(&t.id).unwrap();
        assert_eq!(db.list_sessions().unwrap()[0].todo_id, None);
        assert_eq!(db.focus_count_since(0).unwrap(), 1);
    }
}

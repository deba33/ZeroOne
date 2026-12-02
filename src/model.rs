//! Plain data types shared by the database, export file and UI.
//!
//! All timestamps are Unix seconds (UTC). They are converted to local time
//! only for display and input.

use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, TimeZone, Weekday};
use serde::{Deserialize, Serialize};

pub type Timestamp = i64;

pub fn now_ts() -> Timestamp {
    chrono::Utc::now().timestamp()
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

pub fn to_local(ts: Timestamp) -> DateTime<Local> {
    Local.timestamp_opt(ts, 0).single().unwrap_or_else(Local::now)
}

pub fn today() -> NaiveDate {
    Local::now().date_naive()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Priority {
    Relaxed = 0,
    Low = 1,
    Medium = 2,
    High = 3,
    Urgent = 4,
}

impl Priority {
    pub const ALL: [Priority; 5] = [Self::Relaxed, Self::Low, Self::Medium, Self::High, Self::Urgent];

    pub fn from_i64(v: i64) -> Self {
        match v {
            i64::MIN..=0 => Self::Relaxed,
            1 => Self::Low,
            2 => Self::Medium,
            3 => Self::High,
            _ => Self::Urgent,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Relaxed => "Relaxed",
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
            Self::Urgent => "Urgent",
        }
    }

    /// 0xRRGGBB
    pub fn color(self) -> u32 {
        match self {
            Self::Relaxed => 0x3FA34D,
            Self::Low => 0x3B82C4,
            Self::Medium => 0xD4A72C,
            Self::High => 0xE07A1F,
            Self::Urgent => 0xE5302A,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    #[default]
    Todo,
    InProgress,
    Done,
}

impl TaskStatus {
    pub const ALL: [TaskStatus; 3] = [Self::Todo, Self::InProgress, Self::Done];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Todo => "todo",
            Self::InProgress => "in_progress",
            Self::Done => "done",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "in_progress" => Self::InProgress,
            "done" => Self::Done,
            _ => Self::Todo,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Todo => "To Do",
            Self::InProgress => "In Progress",
            Self::Done => "Done",
        }
    }
}

/// Reminder choices offered in the task modal: minutes before the task time.
pub const REMINDER_OFFSETS: [i64; 5] = [0, 5, 15, 30, 60];

pub fn reminder_label(offset: Option<i64>) -> String {
    match offset {
        None => "None".into(),
        Some(0) => "At task time".into(),
        Some(60) => "1 hour before".into(),
        Some(m) => format!("{m} min before"),
    }
}

pub fn format_time_min(m: i64) -> String {
    format!("{:02}:{:02}", m / 60, m % 60)
}

/// Parse "9:05", "09:05" or "0905" into minutes after midnight.
pub fn parse_time_min(s: &str) -> Option<i64> {
    let s = s.trim();
    let (h, m) = match s.split_once(':') {
        Some((h, m)) => (h.trim().parse::<i64>().ok()?, m.trim().parse::<i64>().ok()?),
        None if s.len() == 4 && s.chars().all(|c| c.is_ascii_digit()) => (s[..2].parse().ok()?, s[2..].parse().ok()?),
        _ => return None,
    };
    ((0..24).contains(&h) && (0..60).contains(&m)).then_some(h * 60 + m)
}

/// Whether `s` is a 24-hour time being typed: a prefix of `HH:MM`, `H:MM` or
/// `HHMM` that can still become valid. Used to reject keystrokes in time inputs.
pub fn is_partial_time(s: &str) -> bool {
    let digits_ok = |p: &str| p.chars().all(|c| c.is_ascii_digit());
    let num = |p: &str| p.parse::<u32>().unwrap_or(0);
    let minutes_ok = |m: &str| match m.len() {
        0 => true,
        1 => num(m) <= 5,
        2 => num(m) <= 59,
        _ => false,
    };
    match s.split_once(':') {
        Some((h, m)) => digits_ok(h) && digits_ok(m) && (1..=2).contains(&h.len()) && num(h) <= 23 && minutes_ok(m),
        None => {
            digits_ok(s)
                && match s.len() {
                    0 | 1 => true,
                    2..=4 => num(&s[..2]) <= 23 && minutes_ok(&s[2..]),
                    _ => false,
                }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Todo {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub notes: String,
    /// See [`Priority`]: 0 = relaxed .. 4 = urgent
    #[serde(default = "medium")]
    pub priority: i64,
    #[serde(default)]
    pub status: TaskStatus,
    /// The day this task is planned for.
    #[serde(default)]
    pub date: NaiveDate,
    /// The day it was first planned for (differs after a carry-over).
    #[serde(default)]
    pub origin_date: NaiveDate,
    /// Minutes after midnight.
    #[serde(default)]
    pub time_min: Option<i64>,
    /// Minutes before `time_min` to notify; requires a time.
    #[serde(default)]
    pub reminder_offset: Option<i64>,
    #[serde(default)]
    pub reminder_fired_at: Option<Timestamp>,
    /// The user chose not to carry this unfinished task to a later day.
    #[serde(default)]
    pub carry_declined: bool,
    /// Legacy (backup schema 1) due date; only read on import.
    #[serde(default, skip_serializing)]
    pub due_at: Option<Timestamp>,
    #[serde(default)]
    pub completed_at: Option<Timestamp>,
    #[serde(default)]
    pub pomodoros_done: i64,
    #[serde(default)]
    pub sort_order: i64,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

fn medium() -> i64 {
    Priority::Medium as i64
}

impl Todo {
    pub fn new(title: impl Into<String>, date: NaiveDate) -> Self {
        let now = now_ts();
        Self {
            id: new_id(),
            title: title.into(),
            notes: String::new(),
            priority: medium(),
            status: TaskStatus::Todo,
            date,
            origin_date: date,
            time_min: None,
            reminder_offset: None,
            reminder_fired_at: None,
            carry_declined: false,
            due_at: None,
            completed_at: None,
            pomodoros_done: 0,
            sort_order: 0,
            created_at: now,
            updated_at: now,
        }
    }

    pub fn is_done(&self) -> bool {
        self.status == TaskStatus::Done
    }

    /// A new task for `date` with the same title, priority, time and reminder,
    /// starting over in To Do (Alt + drag duplicate in the Weekly view).
    pub fn fresh_copy(&self, date: NaiveDate) -> Todo {
        let mut t = Todo::new(self.title.clone(), date);
        t.notes = self.notes.clone();
        t.priority = self.priority;
        t.time_min = self.time_min;
        t.reminder_offset = self.reminder_offset;
        t
    }

    pub fn prio(&self) -> Priority {
        Priority::from_i64(self.priority)
    }

    /// When the reminder should fire, if it has one.
    pub fn reminder_at(&self) -> Option<Timestamp> {
        let (time, offset) = (self.time_min?, self.reminder_offset?);
        let naive = self.date.and_hms_opt(0, 0, 0)? + Duration::minutes(time - offset);
        Local.from_local_datetime(&naive).earliest().map(|d| d.timestamp())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Subtask {
    pub id: String,
    pub todo_id: String,
    pub title: String,
    #[serde(default)]
    pub done: bool,
    #[serde(default)]
    pub sort_order: i64,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl Subtask {
    pub fn new(todo_id: impl Into<String>, title: impl Into<String>, sort_order: i64) -> Self {
        let now = now_ts();
        Self {
            id: new_id(),
            todo_id: todo_id.into(),
            title: title.into(),
            done: false,
            sort_order,
            created_at: now,
            updated_at: now,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PomodoroKind {
    Focus,
    ShortBreak,
    LongBreak,
}

impl PomodoroKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Focus => "focus",
            Self::ShortBreak => "short_break",
            Self::LongBreak => "long_break",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "short_break" => Self::ShortBreak,
            "long_break" => Self::LongBreak,
            _ => Self::Focus,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Focus => "Focus",
            Self::ShortBreak => "Short break",
            Self::LongBreak => "Long break",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PomodoroSession {
    pub id: String,
    #[serde(default)]
    pub todo_id: Option<String>,
    pub kind: PomodoroKind,
    pub started_at: Timestamp,
    pub ended_at: Timestamp,
    pub completed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "n", rename_all = "snake_case")]
pub enum Recurrence {
    None,
    Daily,
    Weekdays,
    Weekly,
    EveryNMinutes(u32),
}

impl Recurrence {
    pub fn kind_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Daily => "daily",
            Self::Weekdays => "weekdays",
            Self::Weekly => "weekly",
            Self::EveryNMinutes(_) => "every_n_minutes",
        }
    }

    pub fn n(self) -> u32 {
        match self {
            Self::EveryNMinutes(n) => n,
            _ => 0,
        }
    }

    pub fn from_parts(kind: &str, n: u32) -> Self {
        match kind {
            "daily" => Self::Daily,
            "weekdays" => Self::Weekdays,
            "weekly" => Self::Weekly,
            "every_n_minutes" => Self::EveryNMinutes(n.max(1)),
            _ => Self::None,
        }
    }

    pub fn label(self) -> String {
        match self {
            Self::None => "Once".into(),
            Self::Daily => "Daily".into(),
            Self::Weekdays => "Weekdays".into(),
            Self::Weekly => "Weekly".into(),
            Self::EveryNMinutes(n) => format!("Every {n} min"),
        }
    }

    /// The first occurrence strictly after `now`, starting from `from`.
    /// Returns `None` for one-shot reminders.
    pub fn next_after(self, from: Timestamp, now: Timestamp) -> Option<Timestamp> {
        let step_simple = |secs: i64| -> Timestamp {
            if from > now {
                return from;
            }
            let missed = (now - from) / secs + 1;
            from + missed * secs
        };
        match self {
            Self::None => None,
            Self::EveryNMinutes(n) => Some(step_simple(n.max(1) as i64 * 60)),
            Self::Daily | Self::Weekly | Self::Weekdays => {
                // Step in local calendar days so DST changes keep the wall-clock time.
                let mut t = to_local(from);
                let days = if self == Self::Weekly { 7 } else { 1 };
                loop {
                    t += Duration::days(days);
                    if t.timestamp() <= now {
                        continue;
                    }
                    if self == Self::Weekdays && matches!(t.weekday(), Weekday::Sat | Weekday::Sun) {
                        continue;
                    }
                    return Some(t.timestamp());
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reminder {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub notes: String,
    pub remind_at: Timestamp,
    pub recurrence: Recurrence,
    #[serde(default)]
    pub todo_id: Option<String>,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub last_fired_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

fn yes() -> bool {
    true
}

impl Reminder {
    pub fn new(title: impl Into<String>, remind_at: Timestamp, recurrence: Recurrence) -> Self {
        let now = now_ts();
        Self {
            id: new_id(),
            title: title.into(),
            notes: String::new(),
            remind_at,
            recurrence,
            todo_id: None,
            enabled: true,
            last_fired_at: None,
            created_at: now,
            updated_at: now,
        }
    }
}

/// What a Pocket item holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PocketKind {
    /// A web address, opened in the browser (never fetched by ZeroOne).
    Link,
    /// Plain text stored in the database.
    Text,
    /// The path of a local file (the file itself isn't copied or read).
    File,
}

impl PocketKind {
    pub const ALL: [PocketKind; 3] = [Self::Link, Self::Text, Self::File];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Link => "link",
            Self::Text => "text",
            Self::File => "file",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "text" => Self::Text,
            "file" => Self::File,
            _ => Self::Link,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Link => "Link",
            Self::Text => "Text",
            Self::File => "File",
        }
    }

    pub fn plural(self) -> &'static str {
        match self {
            Self::Link => "Links",
            Self::Text => "Texts",
            Self::File => "Files",
        }
    }
}

/// Longest text a Pocket text item may hold (SQLite itself allows ~1 GB).
pub const POCKET_TEXT_MAX: usize = 100_000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PocketItem {
    pub id: String,
    pub kind: PocketKind,
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// User-defined label; empty = none.
    #[serde(default)]
    pub category: String,
    /// The URL, the text, or the file path.
    pub content: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl PocketItem {
    pub fn new(kind: PocketKind, name: impl Into<String>, content: impl Into<String>) -> Self {
        let now = now_ts();
        Self {
            id: new_id(),
            kind,
            name: name.into(),
            description: String::new(),
            category: String::new(),
            content: content.into(),
            created_at: now,
            updated_at: now,
        }
    }

    /// Search: every word of `query` appears (ignoring case) in the name,
    /// description, category, or the URL / text / path.
    pub fn matches(&self, query: &str) -> bool {
        let hay = [&self.name, &self.description, &self.category, &self.content].map(|s| s.to_lowercase());
        query.to_lowercase().split_whitespace().all(|word| hay.iter().any(|h| h.contains(word)))
    }
}

/// "gpui.rs" → "https://gpui.rs"; anything with a scheme stays as typed.
pub fn normalize_url(s: &str) -> String {
    let s = s.trim();
    if s.is_empty() || s.contains("://") || s.starts_with("mailto:") { s.to_string() } else { format!("https://{s}") }
}

/// A URL without its scheme and trailing slash, for compact display.
pub fn short_url(s: &str) -> String {
    let s = s.split_once("://").map_or(s, |(_, rest)| rest);
    s.trim_end_matches('/').to_string()
}

/// Number of characters as the user sees them.
pub fn char_count(s: &str) -> usize {
    s.chars().count()
}

/// A file name without its extension ("Tax return 2025.pdf" → "Tax return 2025").
pub fn file_stem_name(path: &str) -> String {
    std::path::Path::new(path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub focus_minutes: u32,
    pub short_break_minutes: u32,
    pub long_break_minutes: u32,
    pub long_break_every: u32,
    pub auto_start_next: bool,
    pub start_with_windows: bool,
    pub sound: bool,
    /// Lock the window after this many idle minutes (0 = never).
    pub auto_lock_minutes: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            focus_minutes: 25,
            short_break_minutes: 5,
            long_break_minutes: 15,
            long_break_every: 4,
            auto_start_next: false,
            start_with_windows: false,
            sound: true,
            auto_lock_minutes: 15,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_n_minutes_skips_missed_occurrences() {
        let r = Recurrence::EveryNMinutes(10);
        // due at t=0, now is t=25min -> next should be 30min
        assert_eq!(r.next_after(0, 25 * 60), Some(30 * 60));
        // future start stays as is
        assert_eq!(r.next_after(1000, 10), Some(1000));
    }

    #[test]
    fn daily_moves_past_now() {
        let start = Local.with_ymd_and_hms(2026, 1, 5, 9, 0, 0).unwrap().timestamp();
        let now = start + 3 * 86400 + 60;
        let next = Recurrence::Daily.next_after(start, now).unwrap();
        assert!(next > now);
        assert_eq!(to_local(next).format("%H:%M").to_string(), "09:00");
    }

    #[test]
    fn weekdays_skip_weekend() {
        // 2026-01-09 is a Friday
        let fri = Local.with_ymd_and_hms(2026, 1, 9, 9, 0, 0).unwrap().timestamp();
        let next = Recurrence::Weekdays.next_after(fri, fri).unwrap();
        assert_eq!(to_local(next).weekday(), Weekday::Mon);
    }

    #[test]
    fn parses_times() {
        assert_eq!(parse_time_min("09:05"), Some(545));
        assert_eq!(parse_time_min("9:05"), Some(545));
        assert_eq!(parse_time_min("2359"), Some(1439));
        assert_eq!(parse_time_min("24:00"), None);
        assert_eq!(parse_time_min("abc"), None);
        assert_eq!(format_time_min(545), "09:05");
    }

    #[test]
    fn partial_times() {
        for ok in ["", "0", "2", "9", "09", "23", "09:", "9:", "09:3", "09:30", "9:05", "093", "0930", "2359"] {
            assert!(is_partial_time(ok), "{ok:?} should be accepted");
        }
        for bad in ["a", "24", "25:00", "09:6", "09:60", "09:300", "12345", "9:3a", "::", "123:00", "2400"] {
            assert!(!is_partial_time(bad), "{bad:?} should be rejected");
        }
    }

    #[test]
    fn fresh_copy_resets_progress() {
        let d = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        let mut t = Todo::new("gym", d);
        t.priority = Priority::High as i64;
        t.time_min = Some(19 * 60);
        t.reminder_offset = Some(15);
        t.status = TaskStatus::Done;
        t.completed_at = Some(5);
        t.pomodoros_done = 3;
        t.reminder_fired_at = Some(9);
        let next = d.succ_opt().unwrap();
        let c = t.fresh_copy(next);
        assert_ne!(c.id, t.id);
        assert_eq!(
            (c.title.as_str(), c.priority, c.time_min, c.reminder_offset),
            ("gym", t.priority, t.time_min, Some(15))
        );
        assert_eq!((c.date, c.origin_date, c.status), (next, next, TaskStatus::Todo));
        assert_eq!((c.completed_at, c.pomodoros_done, c.reminder_fired_at), (None, 0, None));
    }

    #[test]
    fn task_reminder_time() {
        let d = NaiveDate::from_ymd_opt(2026, 11, 29).unwrap();
        let mut t = Todo::new("x", d);
        assert_eq!(t.reminder_at(), None);
        t.time_min = Some(10 * 60);
        t.reminder_offset = Some(15);
        let at = t.reminder_at().unwrap();
        assert_eq!(to_local(at).format("%Y-%m-%d %H:%M").to_string(), "2026-11-29 09:45");
    }

    #[test]
    fn pocket_search_matches_all_words_anywhere() {
        let mut p = PocketItem::new(PocketKind::Link, "Rust async book", "https://rust-lang.github.io/async-book/");
        p.description = "Async programming".into();
        p.category = "Learning".into();
        assert!(p.matches("rust"));
        assert!(p.matches("ASYNC learning"));
        assert!(p.matches("github.io"));
        assert!(p.matches("   "));
        assert!(!p.matches("rust python"));
    }

    #[test]
    fn urls() {
        assert_eq!(normalize_url(" gpui.rs "), "https://gpui.rs");
        assert_eq!(normalize_url("http://x.org/a"), "http://x.org/a");
        assert_eq!(normalize_url("mailto:me@x.org"), "mailto:me@x.org");
        assert_eq!(short_url("https://rust-lang.github.io/async-book/"), "rust-lang.github.io/async-book");
    }

    #[test]
    fn file_names_without_extension() {
        assert_eq!(file_stem_name(r"D:\Documents\Taxes\Tax return 2025.pdf"), "Tax return 2025");
        assert_eq!(file_stem_name(r"C:\notes"), "notes");
        assert_eq!(char_count("héllo"), 5);
    }

    #[test]
    fn once_has_no_next() {
        assert_eq!(Recurrence::None.next_after(0, 10), None);
    }
}

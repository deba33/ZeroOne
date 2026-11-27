//! Plain data types shared by the database, export file and UI.
//!
//! All timestamps are Unix seconds (UTC). They are converted to local time
//! only for display and input.

use chrono::{DateTime, Datelike, Duration, Local, TimeZone, Weekday};
use serde::{Deserialize, Serialize};

pub type Timestamp = i64;

pub fn now_ts() -> Timestamp {
    chrono::Utc::now().timestamp()
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

pub fn to_local(ts: Timestamp) -> DateTime<Local> {
    Local
        .timestamp_opt(ts, 0)
        .single()
        .unwrap_or_else(Local::now)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Todo {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub notes: String,
    /// 0 = none, 1 = low, 2 = medium, 3 = high
    #[serde(default)]
    pub priority: i64,
    #[serde(default)]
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

impl Todo {
    pub fn new(title: impl Into<String>) -> Self {
        let now = now_ts();
        Self {
            id: new_id(),
            title: title.into(),
            notes: String::new(),
            priority: 0,
            due_at: None,
            completed_at: None,
            pomodoros_done: 0,
            sort_order: 0,
            created_at: now,
            updated_at: now,
        }
    }

    pub fn is_done(&self) -> bool {
        self.completed_at.is_some()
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
    pub dark_mode: bool,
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
            dark_mode: true,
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
    fn once_has_no_next() {
        assert_eq!(Recurrence::None.next_after(0, 10), None);
    }
}

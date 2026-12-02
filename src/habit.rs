//! Habit tracking rules, kept free of UI so they can be unit-tested: date
//! ranges, late ticks, scores, outcomes, streaks, the activity graph and the
//! daily reminder.
//!
//! - A habit runs for `days` days from `start` (start day included).
//! - A day can be ticked on that day or later, never before.
//! - A tick made more than 12 hours after its day ended (after noon the next
//!   day) is *late*: it counts 0.75 instead of 1.
//! - Only a habit with every day ticked on time is *Completed*. Anything less
//!   ends as *Unfinished* until the user restarts or skips it.

use std::collections::BTreeMap;

use chrono::{Duration, Local, NaiveDate, NaiveTime, TimeZone};
use serde::{Deserialize, Serialize};

use crate::model::{Timestamp, new_id, now_ts, to_local};

/// "Track for" can't be shorter than this.
pub const MIN_DAYS: i64 = 7;
/// Upper bound for "Track for", to keep dates sane.
pub const MAX_DAYS: i64 = 3650;
/// Quick picks in the Add Habit modal.
pub const PRESET_DAYS: [i64; 3] = [21, 63, 183];
/// A tick made more than this many hours after its day ended is late.
pub const LATE_AFTER_HOURS: i64 = 12;
/// What a late tick is worth towards the score (on time = 1).
pub const LATE_WEIGHT: f64 = 0.75;

/// Ticks of one habit: day → when it was ticked.
pub type Ticks = BTreeMap<NaiveDate, Timestamp>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Habit {
    pub id: String,
    pub name: String,
    pub start: NaiveDate,
    /// Length in days, start day included.
    pub days: i64,
    /// Daily reminder, minutes after midnight.
    #[serde(default)]
    pub reminder_min: Option<i64>,
    /// Day the reminder last fired, or was skipped because the day was ticked.
    #[serde(default)]
    pub reminder_fired_on: Option<NaiveDate>,
    /// Closed below 100%: the user chose Skip, or Restart (which starts a new run).
    #[serde(default)]
    pub closed_incomplete: bool,
    /// The earlier run this one restarts.
    #[serde(default)]
    pub restarted_from: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HabitTick {
    pub habit_id: String,
    pub date: NaiveDate,
    pub ticked_at: Timestamp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HabitState {
    /// Starts on a later day.
    Upcoming,
    Active,
    /// Can't reach 100% any more and its last day has come: waits for the
    /// user to restart or skip it.
    Unfinished,
    /// Every day ticked on time.
    Completed,
    /// Closed below 100%.
    Incomplete,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DayMark {
    OnTime,
    Late,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Progress {
    pub on_time: i64,
    pub late: i64,
    pub days: i64,
}

impl Progress {
    /// Days ticked, on time or late (the "x" of "x/y").
    pub fn ticked(&self) -> i64 {
        self.on_time + self.late
    }

    /// Weighted share of the habit done, 0..=1.
    pub fn score(&self) -> f64 {
        if self.days <= 0 {
            return 0.0;
        }
        (self.on_time as f64 + LATE_WEIGHT * self.late as f64) / self.days as f64
    }

    /// Score in whole percent. Only an all-on-time habit shows 100.
    pub fn percent(&self) -> i64 {
        let p = (self.score() * 100.0).round() as i64;
        if self.on_time >= self.days { 100 } else { p.min(99) }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Streak {
    pub days: i64,
    pub from: NaiveDate,
    pub to: NaiveDate,
}

/// Unix time of `minutes` after local midnight on `date`.
pub fn local_ts(date: NaiveDate, minutes: i64) -> Timestamp {
    let naive = date.and_time(NaiveTime::MIN) + Duration::minutes(minutes);
    Local
        .from_local_datetime(&naive)
        .earliest()
        // inside a DST gap: the same wall-clock time an hour later exists
        .or_else(|| Local.from_local_datetime(&(naive + Duration::hours(1))).earliest())
        .map(|d| d.timestamp())
        .unwrap_or_else(|| naive.and_utc().timestamp())
}

/// When `date` ends in local time (midnight starting the next day).
pub fn day_end(date: NaiveDate) -> Timestamp {
    local_ts(date + Duration::days(1), 0)
}

/// A tick made more than 12 hours after its day ended.
pub fn is_late(date: NaiveDate, ticked_at: Timestamp) -> bool {
    ticked_at > day_end(date) + LATE_AFTER_HOURS * 3600
}

pub fn mark(ticks: &Ticks, date: NaiveDate) -> Option<DayMark> {
    ticks.get(&date).map(|&at| if is_late(date, at) { DayMark::Late } else { DayMark::OnTime })
}

/// What a day is worth: 1 on time, 0.75 late, 0 not ticked.
pub fn weight(ticks: &Ticks, date: NaiveDate) -> f64 {
    match mark(ticks, date) {
        Some(DayMark::OnTime) => 1.0,
        Some(DayMark::Late) => LATE_WEIGHT,
        None => 0.0,
    }
}

/// Weighted share of the habits running on `date` that were done, or `None`
/// when none ran that day.
pub fn day_share<'a>(habits: impl IntoIterator<Item = (&'a Habit, &'a Ticks)>, date: NaiveDate) -> Option<f64> {
    let (mut n, mut sum) = (0usize, 0.0);
    for (h, ticks) in habits {
        if h.contains(date) {
            n += 1;
            sum += weight(ticks, date);
        }
    }
    (n > 0).then(|| sum / n as f64)
}

/// Activity graph shade 0..=4 for a day's share (0 = nothing done).
pub fn level(share: Option<f64>) -> u8 {
    match share {
        None => 0,
        Some(s) if s <= 0.0 => 0,
        Some(s) if s < 0.4 => 1,
        Some(s) if s < 0.7 => 2,
        Some(s) if s < 1.0 - 1e-9 => 3,
        Some(_) => 4,
    }
}

impl Habit {
    pub fn new(name: impl Into<String>, start: NaiveDate, days: i64) -> Self {
        let now = now_ts();
        Self {
            id: new_id(),
            name: name.into(),
            start,
            days: days.clamp(1, MAX_DAYS),
            reminder_min: None,
            reminder_fired_on: None,
            closed_incomplete: false,
            restarted_from: None,
            created_at: now,
            updated_at: now,
        }
    }

    /// Last day of the habit.
    pub fn end(&self) -> NaiveDate {
        self.start + Duration::days(self.days.max(1) - 1)
    }

    pub fn contains(&self, d: NaiveDate) -> bool {
        d >= self.start && d <= self.end()
    }

    pub fn overlaps(&self, from: NaiveDate, to: NaiveDate) -> bool {
        self.start <= to && self.end() >= from
    }

    pub fn dates(&self) -> impl Iterator<Item = NaiveDate> + use<> {
        let start = self.start;
        (0..self.days.max(1)).map(move |i| start + Duration::days(i))
    }

    /// Days from `today` to the end, today included (0 once it has ended).
    pub fn days_left(&self, today: NaiveDate) -> i64 {
        if today < self.start { self.days } else { ((self.end() - today).num_days() + 1).max(0) }
    }

    /// Ticks inside the habit's range.
    pub fn progress(&self, ticks: &Ticks) -> Progress {
        let mut p = Progress { on_time: 0, late: 0, days: self.days.max(1) };
        for d in self.dates() {
            match mark(ticks, d) {
                Some(DayMark::OnTime) => p.on_time += 1,
                Some(DayMark::Late) => p.late += 1,
                None => {}
            }
        }
        p
    }

    pub fn state(&self, ticks: &Ticks, today: NaiveDate) -> HabitState {
        if self.closed_incomplete {
            return HabitState::Incomplete;
        }
        if self.start > today {
            return HabitState::Upcoming;
        }
        let on_time = |d: NaiveDate| mark(ticks, d) == Some(DayMark::OnTime);
        if self.dates().all(on_time) {
            return HabitState::Completed;
        }
        let end = self.end();
        // On its last day the habit only asks once an earlier day already
        // spoils 100%; if just today is open, the user can still tick it.
        let spoiled_before_today = self.dates().take_while(|d| *d < today).any(|d| !on_time(d));
        if today > end || (today == end && spoiled_before_today) { HabitState::Unfinished } else { HabitState::Active }
    }

    /// Longest run of consecutive on-time days between `from` and `to`.
    pub fn best_streak(&self, ticks: &Ticks, from: NaiveDate, to: NaiveDate) -> Option<Streak> {
        let mut best: Option<Streak> = None;
        let mut run: Option<(NaiveDate, i64)> = None;
        for d in self.dates().filter(|d| *d >= from && *d <= to) {
            if mark(ticks, d) == Some(DayMark::OnTime) {
                let (start, n) = run.map_or((d, 1), |(s, n)| (s, n + 1));
                run = Some((start, n));
                if best.is_none_or(|b| n > b.days) {
                    best = Some(Streak { days: n, from: start, to: d });
                }
            } else {
                run = None;
            }
        }
        best
    }

    /// Today's reminder time, if it is due and hasn't fired (or been skipped) yet.
    pub fn due_reminder(&self, now: Timestamp) -> Option<Timestamp> {
        let min = self.reminder_min?;
        let today = to_local(now).date_naive();
        if self.closed_incomplete || !self.contains(today) || self.reminder_fired_on == Some(today) {
            return None;
        }
        let at = local_ts(today, min);
        (at <= now).then_some(at)
    }

    /// When the reminder fires next. Today is skipped once its reminder has
    /// fired or passed, or the day is already ticked.
    pub fn next_reminder(&self, ticks: &Ticks, now: Timestamp) -> Option<Timestamp> {
        let min = self.reminder_min?;
        if self.closed_incomplete {
            return None;
        }
        let today = to_local(now).date_naive();
        let mut d = self.start.max(today);
        while d <= self.end() {
            let at = local_ts(d, min);
            let today_done =
                d == today && (self.reminder_fired_on == Some(today) || ticks.contains_key(&today) || at < now);
            if !today_done {
                return Some(at);
            }
            d += Duration::days(1);
        }
        None
    }

    /// After setting or changing the reminder: a time that already passed
    /// today doesn't fire until tomorrow.
    pub fn settle_reminder(&mut self, now: Timestamp) {
        let today = to_local(now).date_naive();
        self.reminder_fired_on = match self.reminder_min {
            Some(m) if local_ts(today, m) <= now => Some(today),
            _ => None,
        };
    }

    /// A new run of this habit starting `today`: same name, length and reminder.
    pub fn restart(&self, today: NaiveDate, now: Timestamp) -> Habit {
        let mut h = Habit::new(self.name.clone(), today, self.days);
        h.reminder_min = self.reminder_min;
        h.restarted_from = Some(self.id.clone());
        h.settle_reminder(now);
        h
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    /// Ticks on `dates`, each made at 20:00 the same day (on time).
    fn on_time(dates: impl IntoIterator<Item = NaiveDate>) -> Ticks {
        dates.into_iter().map(|day| (day, local_ts(day, 20 * 60))).collect()
    }

    #[test]
    fn range() {
        let h = Habit::new("walk", d(2026, 12, 1), 21);
        assert_eq!(h.end(), d(2026, 12, 21));
        assert!(h.contains(d(2026, 12, 1)) && h.contains(d(2026, 12, 21)));
        assert!(!h.contains(d(2026, 11, 30)) && !h.contains(d(2026, 12, 22)));
        assert_eq!(h.dates().count(), 21);
        assert_eq!(h.days_left(d(2026, 12, 2)), 20);
        assert_eq!(h.days_left(d(2026, 12, 25)), 0);
    }

    #[test]
    fn late_after_noon_next_day() {
        let day = d(2026, 12, 1);
        assert!(!is_late(day, local_ts(day, 23 * 60)));
        // next day, 11:59 is still on time; 12:01 is late
        assert!(!is_late(day, local_ts(d(2026, 12, 2), 11 * 60 + 59)));
        assert!(is_late(day, local_ts(d(2026, 12, 2), 12 * 60 + 1)));
    }

    #[test]
    fn late_ticks_count_three_quarters_and_block_completion() {
        let h = Habit::new("read", d(2026, 11, 1), 21);
        let mut ticks = on_time(h.dates());
        assert_eq!(h.progress(&ticks).percent(), 100);
        assert_eq!(h.state(&ticks, d(2026, 11, 30)), HabitState::Completed);

        // the 5th ticked two days later
        let fifth = d(2026, 11, 5);
        ticks.insert(fifth, local_ts(d(2026, 11, 7), 9 * 60));
        let p = h.progress(&ticks);
        assert_eq!((p.on_time, p.late, p.ticked()), (20, 1, 21));
        assert!((p.score() - 20.75 / 21.0).abs() < 1e-9);
        assert_eq!(p.percent(), 99);
        assert_eq!(h.state(&ticks, d(2026, 11, 30)), HabitState::Unfinished);
    }

    #[test]
    fn states_over_time() {
        let h = Habit::new("water", d(2026, 12, 1), 7); // ends Dec 7
        let all_but_last = on_time(h.dates().take(6));
        assert_eq!(h.state(&all_but_last, d(2026, 11, 30)), HabitState::Upcoming);
        assert_eq!(h.state(&all_but_last, d(2026, 12, 3)), HabitState::Active);
        // last day, only today open: still Active
        assert_eq!(h.state(&all_but_last, d(2026, 12, 7)), HabitState::Active);
        // after the end without the last tick
        assert_eq!(h.state(&all_but_last, d(2026, 12, 8)), HabitState::Unfinished);

        // a missed day before the last day: asks on the last day already
        let missed_second: Ticks = on_time(h.dates().filter(|x| *x != d(2026, 12, 2)));
        assert_eq!(h.state(&missed_second, d(2026, 12, 6)), HabitState::Active);
        assert_eq!(h.state(&missed_second, d(2026, 12, 7)), HabitState::Unfinished);

        let mut closed = h.clone();
        closed.closed_incomplete = true;
        assert_eq!(closed.state(&missed_second, d(2026, 12, 9)), HabitState::Incomplete);
    }

    #[test]
    fn best_streak_counts_on_time_runs() {
        let h = Habit::new("stretch", d(2026, 10, 1), 10);
        let mut ticks = on_time(h.dates());
        ticks.remove(&d(2026, 10, 4));
        // a late tick breaks a streak too
        ticks.insert(d(2026, 10, 8), local_ts(d(2026, 10, 10), 13 * 60));
        let s = h.best_streak(&ticks, d(2026, 1, 1), d(2026, 12, 31)).unwrap();
        assert_eq!(s, Streak { days: 3, from: d(2026, 10, 1), to: d(2026, 10, 3) });
        assert_eq!(h.best_streak(&Ticks::new(), d(2026, 1, 1), d(2026, 12, 31)), None);
    }

    #[test]
    fn graph_levels() {
        assert_eq!(level(None), 0);
        assert_eq!(level(Some(0.0)), 0);
        assert_eq!(level(Some(0.25)), 1);
        assert_eq!(level(Some(0.5)), 2);
        assert_eq!(level(Some(0.75)), 3);
        assert_eq!(level(Some(1.0)), 4);

        let day = d(2026, 12, 2);
        let a = Habit::new("a", d(2026, 12, 1), 10);
        let b = Habit::new("b", d(2026, 12, 1), 10);
        let c = Habit::new("not running", d(2027, 1, 1), 10);
        let (ta, tb, tc) = (on_time([day]), Ticks::new(), Ticks::new());
        let share = day_share([(&a, &ta), (&b, &tb), (&c, &tc)], day);
        assert_eq!(share, Some(0.5));
        assert_eq!(day_share([(&c, &tc)], day), None);
    }

    #[test]
    fn reminder_fires_once_a_day_and_skips_ticked_days() {
        let mut h = Habit::new("walk", d(2026, 12, 1), 7);
        h.reminder_min = Some(7 * 60);
        let before = local_ts(d(2026, 12, 2), 6 * 60);
        let after = local_ts(d(2026, 12, 2), 8 * 60);
        assert_eq!(h.due_reminder(before), None);
        assert_eq!(h.due_reminder(after), Some(local_ts(d(2026, 12, 2), 7 * 60)));
        assert_eq!(h.next_reminder(&Ticks::new(), before), Some(local_ts(d(2026, 12, 2), 7 * 60)));

        // ticked today: the next one is tomorrow
        let ticked = on_time([d(2026, 12, 2)]);
        assert_eq!(h.next_reminder(&ticked, before), Some(local_ts(d(2026, 12, 3), 7 * 60)));

        h.reminder_fired_on = Some(d(2026, 12, 2));
        assert_eq!(h.due_reminder(after), None);

        // nothing after the last day
        let last = local_ts(d(2026, 12, 7), 9 * 60);
        assert_eq!(h.next_reminder(&Ticks::new(), last), None);
        assert_eq!(h.due_reminder(local_ts(d(2026, 12, 8), 9 * 60)), None);
    }

    #[test]
    fn new_reminder_time_already_passed_waits_for_tomorrow() {
        let mut h = Habit::new("walk", d(2026, 12, 1), 7);
        h.reminder_min = Some(7 * 60);
        let now = local_ts(d(2026, 12, 2), 9 * 60);
        h.settle_reminder(now);
        assert_eq!(h.due_reminder(now), None);
        h.reminder_min = Some(10 * 60);
        h.settle_reminder(now);
        assert_eq!(h.reminder_fired_on, None);
    }

    #[test]
    fn restart_keeps_settings() {
        let mut h = Habit::new("cold shower", d(2026, 11, 11), 21);
        h.reminder_min = Some(390);
        let r = h.restart(d(2026, 12, 2), local_ts(d(2026, 12, 2), 5 * 60));
        assert_ne!(r.id, h.id);
        assert_eq!((r.name.as_str(), r.days, r.reminder_min), ("cold shower", 21, Some(390)));
        assert_eq!((r.start, r.end()), (d(2026, 12, 2), d(2026, 12, 22)));
        assert_eq!(r.restarted_from.as_deref(), Some(h.id.as_str()));
    }
}

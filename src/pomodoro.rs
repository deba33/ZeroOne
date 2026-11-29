//! Pomodoro timer state machine. Pure logic, no UI, driven by `tick(now)`.

use std::time::{Duration, Instant};

use crate::model::{PomodoroKind, Settings};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimerStatus {
    Idle,
    Running,
    Paused,
}

/// Emitted when a phase ends on its own (not when skipped or reset).
#[derive(Debug, Clone, PartialEq)]
pub struct PhaseFinished {
    pub kind: PomodoroKind,
    pub todo_id: Option<String>,
    /// Wall-clock start of the phase (unix seconds).
    pub started_at: i64,
    pub next: PomodoroKind,
}

#[derive(Debug, Clone)]
pub struct Pomodoro {
    pub kind: PomodoroKind,
    pub status: TimerStatus,
    pub todo_id: Option<String>,
    /// Focus sessions finished in the current cycle (resets after a long break).
    pub focus_done_in_cycle: u32,
    total: Duration,
    /// Time left at the moment of the last pause/start.
    remaining_at_anchor: Duration,
    anchor: Option<Instant>,
    phase_started_at: i64,
}

impl Pomodoro {
    pub fn new(settings: &Settings) -> Self {
        let total = phase_len(PomodoroKind::Focus, settings);
        Self {
            kind: PomodoroKind::Focus,
            status: TimerStatus::Idle,
            todo_id: None,
            focus_done_in_cycle: 0,
            total,
            remaining_at_anchor: total,
            anchor: None,
            phase_started_at: 0,
        }
    }

    pub fn remaining(&self, now: Instant) -> Duration {
        match (self.status, self.anchor) {
            (TimerStatus::Running, Some(a)) => self.remaining_at_anchor.saturating_sub(now - a),
            _ => self.remaining_at_anchor,
        }
    }

    #[cfg(test)]
    pub fn total(&self) -> Duration {
        self.total
    }

    /// 0.0 ..= 1.0
    pub fn progress(&self, now: Instant) -> f32 {
        if self.total.is_zero() {
            return 0.0;
        }
        1.0 - self.remaining(now).as_secs_f32() / self.total.as_secs_f32()
    }

    pub fn start(&mut self, now: Instant) {
        if self.status == TimerStatus::Running {
            return;
        }
        if self.status == TimerStatus::Idle {
            self.phase_started_at = crate::model::now_ts();
        }
        self.status = TimerStatus::Running;
        self.anchor = Some(now);
    }

    pub fn pause(&mut self, now: Instant) {
        if self.status != TimerStatus::Running {
            return;
        }
        self.remaining_at_anchor = self.remaining(now);
        self.anchor = None;
        self.status = TimerStatus::Paused;
    }

    pub fn toggle(&mut self, now: Instant) {
        if self.status == TimerStatus::Running {
            self.pause(now)
        } else {
            self.start(now)
        }
    }

    /// Reset the current phase back to its full length.
    pub fn reset(&mut self) {
        self.status = TimerStatus::Idle;
        self.anchor = None;
        self.remaining_at_anchor = self.total;
    }

    /// Start a fresh focus session for a task (or `None` for free focus).
    pub fn focus_on(&mut self, todo_id: Option<String>, settings: &Settings, now: Instant) {
        self.todo_id = todo_id;
        self.enter(PomodoroKind::Focus, settings);
        self.start(now);
    }

    /// Jump to the next phase without counting the current one.
    pub fn skip(&mut self, settings: &Settings) {
        let next = self.next_kind_after(self.kind, false, settings);
        self.enter(next, settings);
    }

    /// Jump straight to a phase (reset to its full length, not running).
    pub fn switch_to(&mut self, kind: PomodoroKind, settings: &Settings) {
        self.enter(kind, settings);
    }

    /// Re-read durations after settings change (only affects an idle timer).
    pub fn apply_settings(&mut self, settings: &Settings) {
        if self.status == TimerStatus::Idle {
            self.enter(self.kind, settings);
        }
    }

    /// Advance the timer. Returns `Some` when the running phase just ended.
    pub fn tick(&mut self, now: Instant, settings: &Settings) -> Option<PhaseFinished> {
        if self.status != TimerStatus::Running || !self.remaining(now).is_zero() {
            return None;
        }
        let finished_kind = self.kind;
        let started_at = self.phase_started_at;
        if finished_kind == PomodoroKind::Focus {
            self.focus_done_in_cycle += 1;
        }
        let next = self.next_kind_after(finished_kind, true, settings);
        // The cycle restarts once a long break completes.
        if finished_kind == PomodoroKind::LongBreak {
            self.focus_done_in_cycle = 0;
        }
        self.enter(next, settings);
        if settings.auto_start_next {
            self.start(now);
        }
        Some(PhaseFinished {
            kind: finished_kind,
            todo_id: self.todo_id.clone(),
            started_at,
            next,
        })
    }

    fn next_kind_after(&self, kind: PomodoroKind, completed: bool, settings: &Settings) -> PomodoroKind {
        match kind {
            PomodoroKind::Focus => {
                let done = self.focus_done_in_cycle + if completed { 0 } else { 1 };
                if settings.long_break_every > 0 && done > 0 && done % settings.long_break_every == 0 {
                    PomodoroKind::LongBreak
                } else {
                    PomodoroKind::ShortBreak
                }
            }
            PomodoroKind::ShortBreak | PomodoroKind::LongBreak => PomodoroKind::Focus,
        }
    }

    fn enter(&mut self, kind: PomodoroKind, settings: &Settings) {
        self.kind = kind;
        self.total = phase_len(kind, settings);
        self.reset();
    }
}

pub fn phase_len(kind: PomodoroKind, s: &Settings) -> Duration {
    let mins = match kind {
        PomodoroKind::Focus => s.focus_minutes,
        PomodoroKind::ShortBreak => s.short_break_minutes,
        PomodoroKind::LongBreak => s.long_break_minutes,
    };
    Duration::from_secs(mins.max(1) as u64 * 60)
}

pub fn format_mmss(d: Duration) -> String {
    let secs = d.as_secs() + if d.subsec_nanos() > 0 { 1 } else { 0 };
    format!("{:02}:{:02}", secs / 60, secs % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> Settings {
        Settings { focus_minutes: 1, short_break_minutes: 1, long_break_minutes: 2, long_break_every: 2, ..Default::default() }
    }

    #[test]
    fn runs_pauses_and_finishes() {
        let s = settings();
        let mut p = Pomodoro::new(&s);
        let t0 = Instant::now();
        p.focus_on(Some("task".into()), &s, t0);
        assert_eq!(p.tick(t0 + Duration::from_secs(30), &s), None);
        p.pause(t0 + Duration::from_secs(30));
        // time passes while paused
        assert_eq!(p.remaining(t0 + Duration::from_secs(500)), Duration::from_secs(30));
        let t1 = t0 + Duration::from_secs(500);
        p.start(t1);
        let ev = p.tick(t1 + Duration::from_secs(30), &s).unwrap();
        assert_eq!(ev.kind, PomodoroKind::Focus);
        assert_eq!(ev.todo_id.as_deref(), Some("task"));
        assert_eq!(ev.next, PomodoroKind::ShortBreak);
        assert_eq!(p.status, TimerStatus::Idle);
    }

    #[test]
    fn long_break_every_n() {
        let s = settings();
        let mut p = Pomodoro::new(&s);
        let mut now = Instant::now();
        let mut kinds = vec![];
        for _ in 0..4 {
            p.start(now);
            now += p.total();
            kinds.push(p.tick(now, &s).unwrap().next);
        }
        assert_eq!(
            kinds,
            vec![PomodoroKind::ShortBreak, PomodoroKind::Focus, PomodoroKind::LongBreak, PomodoroKind::Focus]
        );
        assert_eq!(p.focus_done_in_cycle, 0);
    }

    #[test]
    fn skip_does_not_count() {
        let s = settings();
        let mut p = Pomodoro::new(&s);
        p.skip(&s);
        assert_eq!(p.kind, PomodoroKind::ShortBreak);
        assert_eq!(p.focus_done_in_cycle, 0);
    }

    #[test]
    fn mmss() {
        assert_eq!(format_mmss(Duration::from_secs(1500)), "25:00");
        assert_eq!(format_mmss(Duration::from_millis(59_100)), "01:00");
        assert_eq!(format_mmss(Duration::ZERO), "00:00");
    }
}

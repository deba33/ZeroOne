//! Reminders tab: a timeline of upcoming reminders grouped by day (left) and a
//! quick add / edit panel (right). Task reminders from ToDo and daily habit
//! reminders appear in the timeline too, read-only, with a link back.

use std::rc::Rc;
use std::time::{Duration, Instant};

use chrono::{Duration as ChronoDuration, Local, NaiveDate, NaiveTime, TimeZone, Timelike};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::calendar::{Calendar, first_of_month};
use super::theme::{self as th, c};
use crate::habit::Habit;
use crate::model::{
    Priority, Recurrence, Reminder, Timestamp, Todo, format_time_min, is_partial_time, now_ts, parse_time_min,
    reminder_label, to_local, today,
};
use crate::store::{Store, store};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Filter {
    Upcoming,
    Repeating,
    Off,
}

impl Filter {
    const ALL: [Filter; 3] = [Filter::Upcoming, Filter::Repeating, Filter::Off];
    fn label(self) -> &'static str {
        match self {
            Filter::Upcoming => "Upcoming",
            Filter::Repeating => "Repeating",
            Filter::Off => "Off",
        }
    }
}

/// Repeat choices in the form; the last one uses the "every N minutes" box.
const REPEAT_LABELS: [&str; 5] = ["Once", "Daily", "Weekdays", "Weekly", "Every…"];

fn recurrence_index(r: Recurrence) -> usize {
    match r {
        Recurrence::None => 0,
        Recurrence::Daily => 1,
        Recurrence::Weekdays => 2,
        Recurrence::Weekly => 3,
        Recurrence::EveryNMinutes(_) => 4,
    }
}

/// One line of the timeline.
#[derive(Clone)]
enum Item {
    Standalone(Reminder),
    Task(Todo, Timestamp),
    /// A habit's daily reminder, at its next time.
    Habit(Habit, Timestamp),
}

impl Item {
    fn at(&self) -> Timestamp {
        match self {
            Item::Standalone(r) => r.remind_at,
            Item::Task(_, at) | Item::Habit(_, at) => *at,
        }
    }
    fn key(&self) -> String {
        match self {
            Item::Standalone(r) => r.id.clone(),
            Item::Task(t, _) => format!("task-{}", t.id),
            Item::Habit(h, _) => format!("habit-{}", h.id),
        }
    }
    fn active(&self) -> bool {
        match self {
            Item::Standalone(r) => r.enabled,
            Item::Task(..) | Item::Habit(..) => true,
        }
    }
}

/// "in 25 min", "in 3 h 55 m", "tomorrow", "in 5 days".
fn countdown(at: Timestamp, now: Timestamp) -> String {
    let secs = at - now;
    if secs < 60 {
        return "now".into();
    }
    let mins = secs / 60;
    if mins < 60 {
        return format!("in {mins} min");
    }
    if secs < 86_400 {
        return format!("in {} h {} m", mins / 60, mins % 60);
    }
    match (to_local(at).date_naive() - to_local(now).date_naive()).num_days() {
        1 => "tomorrow".into(),
        d => format!("in {d} days"),
    }
}

fn next_full_hour() -> (NaiveDate, i64) {
    let t = Local::now() + ChronoDuration::hours(1);
    (t.date_naive(), t.hour() as i64 * 60)
}

fn local_ts(date: NaiveDate, minutes: i64) -> Option<Timestamp> {
    let naive = date.and_time(NaiveTime::MIN) + ChronoDuration::minutes(minutes);
    Local.from_local_datetime(&naive).earliest().map(|d| d.timestamp())
}

pub struct RemindersView {
    store: Entity<Store>,
    focus: FocusHandle,
    filter: Filter,
    // form
    editing: Option<String>,
    title: Entity<InputState>,
    date: NaiveDate,
    time: Entity<InputState>,
    repeat_idx: usize,
    every_n: Entity<InputState>,
    note: Entity<TextareaState>,
    error: Option<SharedString>,
    calendar_open: bool,
    calendar_month: NaiveDate,
    calendar_closed_at: Option<Instant>,
    open_task: Box<dyn Fn(NaiveDate, &mut Window, &mut App)>,
    open_habits: Box<dyn Fn(&mut Window, &mut App)>,
    _subs: Vec<Subscription>,
    _ticker: Task<()>,
}

impl RemindersView {
    pub fn new(
        open_task: Box<dyn Fn(NaiveDate, &mut Window, &mut App)>,
        open_habits: Box<dyn Fn(&mut Window, &mut App)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let store = store(cx);
        let (date, minutes) = next_full_hour();
        let title = cx.new(|cx| InputState::new(window, cx).placeholder("e.g. Take a break, call mom…"));
        let time = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("HH:MM")
                .default_value(format_time_min(minutes))
                .validate(|s, _| is_partial_time(s))
        });
        let every_n = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value("30")
                .validate(|s, _| s.len() <= 4 && s.chars().all(|c| c.is_ascii_digit()))
        });
        let note = cx.new(|cx| TextareaState::new(window, cx).rows(2).placeholder("Shown in the notification"));

        let subs = vec![
            cx.observe(&store, |_, _, cx| cx.notify()),
            cx.subscribe_in(&title, window, |this, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::PressEnter { .. } => this.submit(window, cx),
                InputEvent::Change => this.clear_error(cx),
                _ => {}
            }),
            cx.subscribe_in(&time, window, |this, input, ev: &InputEvent, window, cx| match ev {
                InputEvent::PressEnter { .. } => this.submit(window, cx),
                InputEvent::Change => this.clear_error(cx),
                InputEvent::Blur => {
                    if let Some(m) = parse_time_min(&input.read(cx).value()) {
                        let tidy = format_time_min(m);
                        if input.read(cx).value() != tidy.as_str() {
                            input.update(cx, |i, cx| i.set_value(tidy, window, cx));
                        }
                    }
                }
                _ => {}
            }),
        ];

        // Countdowns ("in 25 min") need a refresh even when nothing changes.
        let ticker = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(20)).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });

        Self {
            store,
            focus: cx.focus_handle(),
            filter: Filter::Upcoming,
            editing: None,
            title,
            date,
            time,
            repeat_idx: 0,
            every_n,
            note,
            error: None,
            calendar_open: false,
            calendar_month: first_of_month(date),
            calendar_closed_at: None,
            open_task,
            open_habits,
            _subs: subs,
            _ticker: ticker,
        }
    }

    // ---------------------------------------------------------------- form

    fn clear_error(&mut self, cx: &mut Context<Self>) {
        if self.error.take().is_some() {
            cx.notify();
        }
    }

    fn set_when(&mut self, date: NaiveDate, minutes: i64, window: &mut Window, cx: &mut Context<Self>) {
        self.date = date;
        self.calendar_month = first_of_month(date);
        self.time.update(cx, |i, cx| i.set_value(format_time_min(minutes), window, cx));
        self.error = None;
        cx.notify();
    }

    fn reset_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (date, minutes) = next_full_hour();
        self.editing = None;
        self.repeat_idx = 0;
        self.title.update(cx, |i, cx| i.set_value("", window, cx));
        self.every_n.update(cx, |i, cx| i.set_value("30", window, cx));
        self.note.update(cx, |i, cx| i.set_value("", window, cx));
        self.set_when(date, minutes, window, cx);
    }

    fn load(&mut self, r: &Reminder, window: &mut Window, cx: &mut Context<Self>) {
        let when = to_local(r.remind_at);
        self.editing = Some(r.id.clone());
        self.repeat_idx = recurrence_index(r.recurrence);
        let n = match r.recurrence {
            Recurrence::EveryNMinutes(n) => n.to_string(),
            _ => "30".into(),
        };
        self.title.update(cx, |i, cx| i.set_value(r.title.clone(), window, cx));
        self.every_n.update(cx, |i, cx| i.set_value(n, window, cx));
        self.note.update(cx, |i, cx| i.set_value(r.notes.clone(), window, cx));
        self.set_when(when.date_naive(), (when.hour() * 60 + when.minute()) as i64, window, cx);
        self.title.update(cx, |i, cx| i.focus(window, cx));
    }

    fn recurrence(&self, cx: &App) -> Result<Recurrence, String> {
        Ok(match self.repeat_idx {
            1 => Recurrence::Daily,
            2 => Recurrence::Weekdays,
            3 => Recurrence::Weekly,
            4 => {
                let n: u32 = self.every_n.read(cx).value().trim().parse().unwrap_or(0);
                if n == 0 {
                    return Err("Repeat every how many minutes? (1 or more)".into());
                }
                Recurrence::EveryNMinutes(n)
            }
            _ => Recurrence::None,
        })
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.title.read(cx).value().trim().to_string();
        if title.is_empty() {
            self.error = Some("What should I remind you about?".into());
            cx.notify();
            return;
        }
        let Some(minutes) = parse_time_min(&self.time.read(cx).value()) else {
            self.error = Some("Time should look like 09:30 (24-hour)".into());
            cx.notify();
            return;
        };
        let recurrence = match self.recurrence(cx) {
            Ok(r) => r,
            Err(e) => {
                self.error = Some(e.into());
                cx.notify();
                return;
            }
        };
        let Some(mut at) = local_ts(self.date, minutes) else {
            self.error = Some("That local time does not exist (DST change)".into());
            cx.notify();
            return;
        };
        let now = now_ts();
        if at <= now {
            match recurrence.next_after(at, now) {
                Some(next) => at = next,
                None => {
                    self.error = Some("That time has already passed".into());
                    cx.notify();
                    return;
                }
            }
        }
        let notes = self.note.read(cx).value().trim().to_string();
        let store = self.store.clone();
        match self.editing.clone().and_then(|id| store.read(cx).reminder(&id).cloned()) {
            Some(mut r) => {
                r.title = title;
                r.notes = notes;
                r.remind_at = at;
                r.recurrence = recurrence;
                r.enabled = true;
                store.update(cx, |s, cx| s.save_reminder(r, cx));
            }
            None => {
                let mut r = Reminder::new(title, at, recurrence);
                r.notes = notes;
                store.update(cx, |s, cx| s.add_reminder(r, cx));
            }
        }
        self.reset_form(window, cx);
    }

    fn toggle_calendar(&mut self, cx: &mut Context<Self>) {
        let just_closed = self.calendar_closed_at.is_some_and(|t| t.elapsed() < Duration::from_millis(250));
        self.calendar_open = !(self.calendar_open || just_closed);
        if self.calendar_open {
            self.calendar_month = first_of_month(self.date);
        }
        cx.notify();
    }

    fn close_calendar(&mut self, cx: &mut Context<Self>) {
        if self.calendar_open {
            self.calendar_open = false;
            self.calendar_closed_at = Some(Instant::now());
            cx.notify();
        }
    }

    // ---------------------------------------------------------------- data

    fn items(&self, cx: &App) -> Vec<Item> {
        let s = self.store.read(cx);
        let now = now_ts();
        let mut v: Vec<Item> = match self.filter {
            Filter::Upcoming => {
                let mut v: Vec<Item> = s
                    .reminders
                    .iter()
                    // active ones, plus switched-off ones that haven't come up yet
                    .filter(|r| r.enabled || (r.last_fired_at.is_none() && r.remind_at > now))
                    .cloned()
                    .map(Item::Standalone)
                    .collect();
                v.extend(s.pending_task_reminders().into_iter().map(|(t, at)| Item::Task(t, at)));
                v.extend(s.pending_habit_reminders().into_iter().map(|(h, at)| Item::Habit(h, at)));
                v
            }
            Filter::Repeating => {
                let mut v: Vec<Item> = s
                    .reminders
                    .iter()
                    .filter(|r| r.recurrence != Recurrence::None)
                    .cloned()
                    .map(Item::Standalone)
                    .collect();
                v.extend(s.pending_habit_reminders().into_iter().map(|(h, at)| Item::Habit(h, at)));
                v
            }
            Filter::Off => s.reminders.iter().filter(|r| !r.enabled).cloned().map(Item::Standalone).collect(),
        };
        v.sort_by_key(|i| i.at());
        if self.filter == Filter::Off {
            v.reverse();
        }
        v
    }

    /// The soonest active reminder (standalone or task), for highlighting.
    fn next_up(&self, cx: &App) -> Option<(String, Timestamp)> {
        let s = self.store.read(cx);
        let now = now_ts();
        let standalone = s.reminders.iter().filter(|r| r.enabled).map(|r| (r.id.clone(), r.remind_at));
        let tasks = s.pending_task_reminders().into_iter().map(|(t, at)| (format!("task-{}", t.id), at));
        let habits = s.pending_habit_reminders().into_iter().map(|(h, at)| (format!("habit-{}", h.id), at));
        standalone.chain(tasks).chain(habits).filter(|(_, at)| *at >= now).min_by_key(|(_, at)| *at)
    }

    // ---------------------------------------------------------------- list

    fn section_title(date: NaiveDate) -> String {
        let today = today();
        let days = (date - today).num_days();
        let day = date.format("%a %-d %b").to_string().to_uppercase();
        match days {
            i64::MIN..=-1 => "EARLIER".into(),
            0 => format!("TODAY  ·  {day}"),
            1 => format!("TOMORROW  ·  {day}"),
            2..=6 => "LATER THIS WEEK".into(),
            _ => "LATER".into(),
        }
    }

    fn render_toolbar(&self, active: usize, next: Option<Timestamp>, cx: &mut Context<Self>) -> impl IntoElement {
        let mut seg = h_flex().gap(px(2.));
        for f in Filter::ALL {
            let on = f == self.filter;
            seg = seg.child(
                div()
                    .id(f.label())
                    .h(px(36.))
                    .px_4()
                    .flex()
                    .items_center()
                    .text_sm()
                    .cursor_pointer()
                    .bg(c(if on { th::ACCENT } else { th::BG }))
                    .text_color(c(if on { th::TEXT } else { th::TEXT_DIM }))
                    .when(on, |d| d.font_weight(FontWeight::BOLD))
                    .when(!on, |d| d.hover(|d| d.text_color(c(th::TEXT))))
                    .child(f.label())
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.filter = f;
                        cx.notify();
                    })),
            );
        }
        let status = match next {
            Some(at) => format!("{active} active  ·  next {}", countdown(at, now_ts())),
            None => format!("{active} active"),
        };
        h_flex()
            .justify_between()
            .child(seg)
            .child(div().text_size(px(13.)).text_color(c(th::TEXT_MUTED)).child(status))
    }

    fn switch(id: SharedString, on: bool) -> Stateful<Div> {
        div()
            .id(id)
            .w(px(34.))
            .h(px(18.))
            .p(px(2.))
            .flex()
            .items_center()
            .cursor_pointer()
            .bg(c(if on { th::ACCENT } else { th::BORDER }))
            .when(on, |d| d.justify_end())
            .child(div().size(px(14.)).bg(c(if on { th::TEXT } else { th::TEXT_DIM })))
    }

    fn chip(label: String, repeating: bool) -> Div {
        h_flex()
            .gap(px(5.))
            .px(px(7.))
            .py(px(2.))
            .bg(c(th::WORKSPACE))
            .text_size(px(11.))
            .text_color(c(th::TEXT_DIM))
            .when(repeating, |d| d.child(Icon::new(IconName::Repeat).size(px(11.))))
            .child(label)
    }

    fn render_row(&self, item: &Item, next_key: Option<&str>, show_day: bool, cx: &mut Context<Self>) -> AnyElement {
        let now = now_ts();
        let key = item.key();
        let is_next = next_key == Some(key.as_str());
        let when = to_local(item.at());
        let dim = !item.active();

        let time_block = v_flex()
            .w(px(84.))
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .when(show_day, |d| {
                d.child(
                    div()
                        .text_size(px(10.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(c(th::TEXT_MUTED))
                        .child(when.format("%a %-d").to_string().to_uppercase()),
                )
            })
            .child(
                div()
                    .text_size(px(18.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(c(if is_next { th::ACCENT } else { th::TEXT }))
                    .child(when.format("%H:%M").to_string()),
            );

        let (title, meta, actions): (String, Div, Div) = match item {
            Item::Standalone(r) => {
                let mut meta =
                    h_flex().gap_2().child(Self::chip(r.recurrence.label(), r.recurrence != Recurrence::None));
                if !r.notes.is_empty() {
                    meta = meta.child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.))
                            .text_color(c(th::TEXT_MUTED))
                            .child(r.notes.clone()),
                    );
                }
                let status = if r.enabled {
                    countdown(r.remind_at, now)
                } else {
                    match r.last_fired_at {
                        Some(t) if r.recurrence == Recurrence::None => {
                            format!("Fired {}", to_local(t).format("%-d %b"))
                        }
                        _ => "Off".into(),
                    }
                };
                let (id_sw, id_del, enabled) = (r.id.clone(), r.id.clone(), r.enabled);
                let actions = h_flex()
                    .gap(px(14.))
                    .pr_4()
                    .child(
                        div()
                            .text_xs()
                            .text_color(c(if is_next { th::ACCENT } else { th::TEXT_MUTED }))
                            .when(is_next, |d| d.font_weight(FontWeight::BOLD))
                            .child(status),
                    )
                    .child(Self::switch(SharedString::from(format!("sw-{}", r.id)), r.enabled).on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            let id = id_sw.clone();
                            this.store.update(cx, |s, cx| s.set_reminder_enabled(&id, !enabled, cx));
                        },
                    )))
                    .child(
                        div()
                            .id(SharedString::from(format!("rdel-{}", r.id)))
                            .size(px(20.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .text_color(c(th::TEXT_MUTED))
                            .hover(|d| d.text_color(c(th::TEXT)).bg(c(th::WORKSPACE)))
                            .child(Icon::new(IconName::X).size(px(13.)))
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                cx.stop_propagation();
                                let id = id_del.clone();
                                if this.editing.as_deref() == Some(id.as_str()) {
                                    this.reset_form(window, cx);
                                }
                                this.store.update(cx, |s, cx| s.delete_reminder(&id, cx));
                            })),
                    );
                (r.title.clone(), meta, actions)
            }
            Item::Task(t, at) => {
                let prio: Priority = t.prio();
                let meta = h_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .gap(px(5.))
                            .px(px(7.))
                            .py(px(1.))
                            .border_1()
                            .border_color(c(th::ACCENT))
                            .text_size(px(11.))
                            .text_color(c(0xB9A2FA))
                            .child(div().size(px(6.)).rounded_full().bg(c(prio.color())))
                            .child("From ToDo"),
                    )
                    .child(div().text_size(px(11.)).text_color(c(th::TEXT_MUTED)).child(format!(
                        "task at {}  ·  {}",
                        t.time_min.map(format_time_min).unwrap_or_default(),
                        reminder_label(t.reminder_offset)
                    )));
                let date = t.date;
                let actions = h_flex()
                    .gap(px(14.))
                    .pr_4()
                    .child(
                        div()
                            .text_xs()
                            .text_color(c(if is_next { th::ACCENT } else { th::TEXT_MUTED }))
                            .when(is_next, |d| d.font_weight(FontWeight::BOLD))
                            .child(countdown(*at, now)),
                    )
                    .child(
                        h_flex()
                            .id(SharedString::from(format!("open-{}", t.id)))
                            .gap_1()
                            .text_xs()
                            .cursor_pointer()
                            .text_color(c(th::TEXT_DIM))
                            .hover(|d| d.text_color(c(th::TEXT)))
                            .child("Open task")
                            .child(Icon::new(IconName::ChevronRight).size(px(12.)))
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                (this.open_task)(date, window, cx);
                            })),
                    );
                (t.title.clone(), meta, actions)
            }
            Item::Habit(h, at) => {
                let meta = h_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .gap(px(5.))
                            .px(px(7.))
                            .py(px(1.))
                            .border_1()
                            .border_color(c(th::ACCENT))
                            .text_size(px(11.))
                            .text_color(c(0xB9A2FA))
                            .child(Icon::new(IconName::Repeat).size(px(11.)))
                            .child("From Habits"),
                    )
                    .child(div().text_size(px(11.)).text_color(c(th::TEXT_MUTED)).child(format!(
                        "daily at {}  ·  until {}  ·  skipped on ticked days",
                        h.reminder_min.map(format_time_min).unwrap_or_default(),
                        h.end().format("%a %-d %b")
                    )));
                let actions = h_flex()
                    .gap(px(14.))
                    .pr_4()
                    .child(
                        div()
                            .text_xs()
                            .text_color(c(if is_next { th::ACCENT } else { th::TEXT_MUTED }))
                            .when(is_next, |d| d.font_weight(FontWeight::BOLD))
                            .child(countdown(*at, now)),
                    )
                    .child(
                        h_flex()
                            .id(SharedString::from(format!("open-habit-{}", h.id)))
                            .gap_1()
                            .text_xs()
                            .cursor_pointer()
                            .text_color(c(th::TEXT_DIM))
                            .hover(|d| d.text_color(c(th::TEXT)))
                            .child("Open habit")
                            .child(Icon::new(IconName::ChevronRight).size(px(12.)))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| (this.open_habits)(window, cx))),
                    );
                (h.name.clone(), meta, actions)
            }
        };

        let editable = match item {
            Item::Standalone(r) => Some(r.clone()),
            Item::Task(..) | Item::Habit(..) => None,
        };
        let editing_this = self.editing.as_deref() == Some(key.as_str());
        h_flex()
            .id(SharedString::from(format!("row-{key}")))
            .h(px(56.))
            .w_full()
            .flex_shrink_0()
            .bg(c(th::COLUMN))
            .border_1()
            .border_color(c(if is_next || editing_this { th::ACCENT } else { th::COLUMN }))
            .when(dim, |d| d.opacity(0.55))
            .when_some(editable, |d, r| {
                d.on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                    if ev.click_count() >= 2 {
                        this.load(&r, window, cx);
                    }
                }))
            })
            .child(time_block)
            .child(div().w(px(1.)).h(px(32.)).flex_shrink_0().bg(c(th::WORKSPACE)))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .px(px(14.))
                    .gap_1()
                    .child(div().text_sm().font_weight(FontWeight::BOLD).truncate().child(title))
                    .child(meta),
            )
            .child(actions)
            .into_any_element()
    }

    fn render_list(&self, items: &[Item], next_key: Option<&str>, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = v_flex().gap_2();
        if items.is_empty() {
            list = list.child(div().py_8().text_center().text_sm().text_color(c(th::TEXT_MUTED)).child(
                match self.filter {
                    Filter::Upcoming => "Nothing coming up. Add a reminder on the right.",
                    Filter::Repeating => "No repeating reminders yet.",
                    Filter::Off => "No switched-off reminders.",
                },
            ));
        }
        let mut last_section: Option<String> = None;
        for item in items {
            let date = to_local(item.at()).date_naive();
            let show_day = if self.filter == Filter::Upcoming {
                let section = Self::section_title(date);
                if last_section.as_ref() != Some(&section) {
                    list = list.child(
                        div()
                            .pt_1()
                            .text_size(px(11.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(c(th::TEXT_MUTED))
                            .child(section.clone()),
                    );
                    last_section = Some(section);
                }
                (date - today()).num_days() >= 2
            } else {
                true
            };
            list = list.child(self.render_row(item, next_key, show_day, cx));
        }
        div().id("reminder-list").flex_1().min_h_0().overflow_y_scroll().child(list)
    }

    // ---------------------------------------------------------------- panel

    fn label(text: &str) -> Div {
        div().text_xs().text_color(c(th::TEXT_DIM)).child(text.to_string())
    }

    fn render_calendar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity().downgrade();
        let (pick, month, close) = (this.clone(), this.clone(), this);
        Calendar {
            month: self.calendar_month,
            selected: self.date,
            marked: Default::default(),
            on_month: Rc::new(move |m, _, cx| {
                let _ = month.update(cx, |v, cx| {
                    v.calendar_month = m;
                    cx.notify();
                });
            }),
            on_pick: Rc::new(move |d, _, cx| {
                let _ = pick.update(cx, |v, cx| {
                    v.date = d;
                    v.calendar_open = false;
                    v.error = None;
                    cx.notify();
                });
            }),
            on_close: Rc::new(move |_, cx| {
                let _ = close.update(cx, |v, cx| v.close_calendar(cx));
            }),
        }
        .render()
    }

    fn render_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let editing = self.editing.is_some();
        let date_label = {
            let days = (self.date - today()).num_days();
            let d = self.date.format("%-d %b").to_string();
            match days {
                0 => format!("Today, {d}"),
                1 => format!("Tomorrow, {d}"),
                _ => self.date.format("%a, %-d %b %Y").to_string(),
            }
        };

        let mut repeat = h_flex().gap(px(2.));
        for (i, label) in REPEAT_LABELS.iter().enumerate() {
            let on = i == self.repeat_idx;
            repeat = repeat.child(
                div()
                    .id(SharedString::from(format!("rep-{i}")))
                    .flex_1()
                    .h(px(32.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .cursor_pointer()
                    .bg(c(if on { th::ACCENT } else { th::BG }))
                    .text_color(c(if on { th::TEXT } else { th::TEXT_DIM }))
                    .when(on, |d| d.font_weight(FontWeight::BOLD))
                    .when(!on, |d| d.hover(|d| d.text_color(c(th::TEXT))))
                    .child(*label)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.repeat_idx = i;
                        this.error = None;
                        cx.notify();
                    })),
            );
        }

        v_flex()
            .w(px(400.))
            .h_full()
            .flex_shrink_0()
            .p(px(20.))
            .gap(px(14.))
            .bg(c(th::COLUMN))
            .child(
                h_flex()
                    .justify_between()
                    .child(div().text_size(px(18.)).font_weight(FontWeight::BOLD).child(if editing {
                        "Edit Reminder"
                    } else {
                        "New Reminder"
                    }))
                    .when(editing, |d| {
                        d.child(
                            div()
                                .id("cancel-edit")
                                .text_sm()
                                .cursor_pointer()
                                .text_color(c(th::TEXT_DIM))
                                .hover(|d| d.text_color(c(th::TEXT)))
                                .child("Cancel")
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.reset_form(window, cx))),
                        )
                    }),
            )
            .child(
                v_flex()
                    .gap_1p5()
                    .child(Self::label("Remind me to"))
                    .child(Input::new(&self.title).id("rem-title").bg(c(th::BG))),
            )
            .child(
                h_flex()
                    .gap(px(10.))
                    .items_start()
                    .child(
                        v_flex().flex_1().gap_1p5().child(Self::label("Date")).child(
                            div()
                                .relative()
                                .child(
                                    h_flex()
                                        .id("rem-date")
                                        .h(px(40.))
                                        .px_3()
                                        .gap_2()
                                        .bg(c(th::BG))
                                        .border_1()
                                        .border_color(c(if self.calendar_open { th::ACCENT } else { th::BORDER }))
                                        .cursor_pointer()
                                        .text_sm()
                                        .child(Icon::new(IconName::Calendar).size(px(15.)).text_color(c(th::TEXT_DIM)))
                                        .child(div().flex_1().child(date_label))
                                        .child(
                                            Icon::new(IconName::ChevronDown).size(px(14.)).text_color(c(th::TEXT_DIM)),
                                        )
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_calendar(cx))),
                                )
                                .when(self.calendar_open, |d| {
                                    d.child(
                                        div().absolute().top(px(44.)).left_0().child(
                                            deferred(
                                                anchored()
                                                    .snap_to_window_with_margin(px(8.))
                                                    .child(self.render_calendar(cx)),
                                            )
                                            .with_priority(3),
                                        ),
                                    )
                                }),
                        ),
                    )
                    .child(
                        v_flex().w(px(110.)).gap_1p5().child(Self::label("Time")).child(
                            Input::new(&self.time)
                                .id("rem-time")
                                .bg(c(th::BG))
                                .prefix(Icon::new(IconName::Clock).size(px(14.)).text_color(c(th::TEXT_DIM))),
                        ),
                    ),
            )
            .child(v_flex().gap_1p5().child(Self::label("Repeat")).child(repeat).when(self.repeat_idx == 4, |d| {
                d.child(
                    h_flex()
                        .gap_2()
                        .pt_1()
                        .text_sm()
                        .text_color(c(th::TEXT_DIM))
                        .child("Every")
                        .child(div().w(px(70.)).child(Input::new(&self.every_n).id("rem-n").bg(c(th::BG))))
                        .child("minutes"),
                )
            }))
            .child(
                v_flex()
                    .gap_1p5()
                    .child(Self::label("Note  (optional)"))
                    .child(Textarea::new(&self.note).h(px(64.)).bg(c(th::BG))),
            )
            .child(div().flex_1())
            .when_some(self.error.clone(), |d, e| d.child(div().text_xs().text_color(c(0xE5302A)).child(e)))
            .child(
                h_flex()
                    .id("rem-submit")
                    .h(px(40.))
                    .gap_2()
                    .justify_center()
                    .bg(c(th::ACCENT))
                    .hover(|d| d.bg(c(th::ACCENT_HOVER)))
                    .cursor_pointer()
                    .text_sm()
                    .font_weight(FontWeight::BOLD)
                    .when(!editing, |d| d.child(Icon::new(IconName::Plus).size(px(14.))))
                    .child(if editing { "Save changes" } else { "Add Reminder" })
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.submit(window, cx))),
            )
    }
}

impl Render for RemindersView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let items = self.items(cx);
        let next = self.next_up(cx);
        let active = {
            let s = self.store.read(cx);
            s.reminders.iter().filter(|r| r.enabled).count()
                + s.pending_task_reminders().len()
                + s.pending_habit_reminders().len()
        };

        h_flex()
            .id("reminders-page")
            .track_focus(&self.focus)
            .size_full()
            .items_start()
            .p_4()
            .pr(px(20.))
            .gap_5()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" {
                    if this.calendar_open {
                        this.close_calendar(cx);
                    } else if this.editing.is_some() {
                        this.reset_form(window, cx);
                    }
                }
            }))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .gap_4()
                    .child(self.render_toolbar(active, next.as_ref().map(|(_, at)| *at), cx))
                    .child(self.render_list(&items, next.as_ref().map(|(k, _)| k.as_str()), cx)),
            )
            .child(self.render_panel(cx))
    }
}

impl Focusable for RemindersView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::countdown;

    #[test]
    fn countdown_text() {
        let now = 1_000_000;
        assert_eq!(countdown(now + 30, now), "now");
        assert_eq!(countdown(now + 25 * 60, now), "in 25 min");
        assert_eq!(countdown(now + 3 * 3600 + 55 * 60, now), "in 3 h 55 m");
    }
}

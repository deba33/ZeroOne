//! Add / Edit Habit modal: name, start day, how many days to track (at least
//! 7; quick picks 21 / 63 / 183) and an optional daily reminder, which shows
//! up in the Reminders tab until the habit ends.

use std::rc::Rc;
use std::time::{Duration, Instant};

use chrono::{Duration as ChronoDuration, NaiveDate};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::calendar::{Calendar, first_of_month};
use super::theme::{self as th, c};
use super::{dark_button, primary_button};
use crate::habit::{Habit, MAX_DAYS, MIN_DAYS, PRESET_DAYS};
use crate::model::{format_time_min, is_partial_time, parse_time_min, today};
use crate::store::{HabitInput, store};

pub enum HabitModalEvent {
    Close,
}
impl EventEmitter<HabitModalEvent> for HabitModal {}

pub struct HabitModal {
    editing: Option<String>,
    name: Entity<InputState>,
    start: NaiveDate,
    days: Entity<InputState>,
    reminder_on: bool,
    time: Entity<InputState>,
    calendar_open: bool,
    calendar_month: NaiveDate,
    calendar_closed_at: Option<Instant>,
    error: Option<SharedString>,
    focus: FocusHandle,
    _subs: Vec<Subscription>,
}

/// "Today, 2 Dec", "Tomorrow, 3 Dec" or "Fri, 11 Dec".
fn day_label(d: NaiveDate) -> String {
    match (d - today()).num_days() {
        0 => format!("Today, {}", d.format("%-d %b")),
        1 => format!("Tomorrow, {}", d.format("%-d %b")),
        _ => d.format("%a, %-d %b %Y").to_string(),
    }
}

impl HabitModal {
    pub fn new(existing: Option<&Habit>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name_text = existing.map(|h| h.name.clone()).unwrap_or_default();
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("e.g. Morning walk").default_value(name_text));
        let days_text = existing.map(|h| h.days).unwrap_or(PRESET_DAYS[0]).to_string();
        let days = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(days_text)
                .validate(|s, _| s.len() <= 4 && s.chars().all(|ch| ch.is_ascii_digit()))
        });
        let time_text = existing.and_then(|h| h.reminder_min).map(format_time_min).unwrap_or_else(|| "07:00".into());
        let time = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("HH:MM")
                .default_value(time_text)
                .validate(|s, _| is_partial_time(s))
        });
        name.update(cx, |i, cx| i.focus(window, cx));

        let subs = vec![
            cx.subscribe_in(&name, window, |this, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::PressEnter { .. } => this.save(window, cx),
                InputEvent::Change => this.clear_error(cx),
                _ => {}
            }),
            cx.subscribe_in(&days, window, |this, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::PressEnter { .. } => this.save(window, cx),
                InputEvent::Change => this.clear_error(cx),
                _ => {}
            }),
            cx.subscribe_in(&time, window, |this, input, ev: &InputEvent, window, cx| match ev {
                InputEvent::PressEnter { .. } => this.save(window, cx),
                InputEvent::Change => this.clear_error(cx),
                // tidy "730" / "7:30" to "07:30" when leaving the field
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
        let start = existing.map(|h| h.start).unwrap_or_else(today);
        Self {
            editing: existing.map(|h| h.id.clone()),
            name,
            start,
            days,
            reminder_on: existing.is_some_and(|h| h.reminder_min.is_some()),
            time,
            calendar_open: false,
            calendar_month: first_of_month(start),
            calendar_closed_at: None,
            error: None,
            focus: cx.focus_handle(),
            _subs: subs,
        }
    }

    fn clear_error(&mut self, cx: &mut Context<Self>) {
        if self.error.take().is_some() {
            cx.notify();
        }
    }

    fn parsed_days(&self, cx: &App) -> Option<i64> {
        self.days.read(cx).value().trim().parse::<i64>().ok()
    }

    fn save(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_string();
        if name.is_empty() {
            self.error = Some("Give the habit a name".into());
            cx.notify();
            return;
        }
        let days = match self.parsed_days(cx) {
            Some(d) if d < MIN_DAYS => {
                self.error = Some(format!("Track it for at least {MIN_DAYS} days").into());
                None
            }
            Some(d) if d > MAX_DAYS => {
                self.error = Some(format!("{MAX_DAYS} days at most").into());
                None
            }
            Some(d) => Some(d),
            None => {
                self.error = Some("Enter how many days to track it".into());
                None
            }
        };
        let Some(days) = days else {
            cx.notify();
            return;
        };
        let reminder_min = if self.reminder_on {
            match parse_time_min(&self.time.read(cx).value()) {
                Some(m) => Some(m),
                None => {
                    self.error = Some("Reminder time should look like 07:00 (24-hour)".into());
                    cx.notify();
                    return;
                }
            }
        } else {
            None
        };
        let input = HabitInput { name, start: self.start, days, reminder_min };
        let store = store(cx);
        match self.editing.clone() {
            Some(id) => store.update(cx, |s, cx| s.edit_habit(&id, input, cx)),
            None => store.update(cx, |s, cx| s.add_habit(input, cx)),
        }
        cx.emit(HabitModalEvent::Close);
    }

    fn toggle_calendar(&mut self, cx: &mut Context<Self>) {
        // The outside-click that just closed the calendar must not reopen it.
        let just_closed = self.calendar_closed_at.is_some_and(|t| t.elapsed() < Duration::from_millis(250));
        if self.calendar_open || just_closed {
            self.calendar_open = false;
        } else {
            self.calendar_open = true;
            self.calendar_month = first_of_month(self.start);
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

    fn field_label(text: &str) -> Div {
        div().text_xs().text_color(c(th::TEXT_DIM)).child(text.to_string())
    }

    fn render_start(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity().downgrade();
        let (pick, month, close) = (this.clone(), this.clone(), this);
        let calendar = Calendar {
            month: self.calendar_month,
            selected: self.start,
            marked: Default::default(),
            on_month: Rc::new(move |m, _, cx| {
                let _ = month.update(cx, |v, cx| {
                    v.calendar_month = m;
                    cx.notify();
                });
            }),
            on_pick: Rc::new(move |d, _, cx| {
                let _ = pick.update(cx, |v, cx| {
                    v.start = d;
                    v.calendar_open = false;
                    cx.notify();
                });
            }),
            on_close: Rc::new(move |_, cx| {
                let _ = close.update(cx, |v, cx| v.close_calendar(cx));
            }),
        };
        div()
            .relative()
            .child(
                h_flex()
                    .id("habit-start")
                    .h(px(40.))
                    .px_3()
                    .gap_2()
                    .bg(c(th::COLUMN))
                    .border_1()
                    .border_color(c(if self.calendar_open { th::ACCENT } else { th::BORDER }))
                    .cursor_pointer()
                    .hover(|d| d.border_color(c(th::TEXT_MUTED)))
                    .child(Icon::new(IconName::Calendar).size(px(15.)).text_color(c(th::TEXT_DIM)))
                    .child(div().flex_1().text_sm().child(day_label(self.start)))
                    .child(Icon::new(IconName::ChevronDown).size(px(15.)).text_color(c(th::TEXT_DIM)))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_calendar(cx))),
            )
            .when(self.calendar_open, |d| {
                // Above the modal's own overlay layer (2), or it is drawn behind it.
                d.child(div().absolute().top(px(44.)).left_0().child(
                    deferred(anchored().snap_to_window_with_margin(px(8.)).child(calendar.render())).with_priority(5),
                ))
            })
    }

    fn render_presets(&self, days: Option<i64>, cx: &mut Context<Self>) -> impl IntoElement {
        let mut row = h_flex().gap(px(6.));
        for n in PRESET_DAYS {
            let on = days == Some(n);
            row = row.child(
                div()
                    .id(SharedString::from(format!("preset-{n}")))
                    .h(px(28.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .text_xs()
                    .cursor_pointer()
                    .bg(c(if on { th::ACCENT } else { th::COLUMN }))
                    .text_color(c(if on { th::TEXT } else { th::TEXT_DIM }))
                    .when(on, |d| d.font_weight(FontWeight::BOLD))
                    .when(!on, |d| d.hover(|d| d.text_color(c(th::TEXT))))
                    .child(format!("{n} days"))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.days.update(cx, |i, cx| i.set_value(n.to_string(), window, cx));
                        this.error = None;
                        cx.notify();
                    })),
            );
        }
        let end = days
            .filter(|d| (1..=MAX_DAYS).contains(d))
            .map(|d| format!("Ends {}", (self.start + ChronoDuration::days(d - 1)).format("%a %-d %b %Y")));
        row.when_some(end, |d, e| d.child(div().pl_2().text_xs().text_color(c(th::TEXT_MUTED)).child(e)))
    }

    fn render_reminder(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let on = self.reminder_on;
        let switch = div()
            .id("habit-reminder-switch")
            .w(px(34.))
            .h(px(18.))
            .p(px(2.))
            .flex()
            .items_center()
            .cursor_pointer()
            .bg(c(if on { th::ACCENT } else { th::BORDER }))
            .when(on, |d| d.justify_end())
            .child(div().size(px(14.)).bg(c(if on { th::TEXT } else { th::TEXT_DIM })))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.reminder_on = !this.reminder_on;
                this.error = None;
                cx.notify();
            }));
        v_flex()
            .gap(px(10.))
            .p(px(12.))
            .bg(c(th::COLUMN))
            .child(
                h_flex()
                    .justify_between()
                    .child(
                        v_flex().gap(px(2.)).child(div().text_size(px(13.)).child("Daily reminder")).child(
                            div()
                                .text_size(px(11.))
                                .text_color(c(th::TEXT_MUTED))
                                .child("Repeats daily in Reminders until the habit ends"),
                        ),
                    )
                    .child(switch),
            )
            .when(on, |d| {
                d.child(
                    h_flex()
                        .gap(px(10.))
                        .child(div().text_size(px(13.)).text_color(c(th::TEXT_DIM)).child("at"))
                        .child(
                            div().w(px(120.)).child(
                                Input::new(&self.time)
                                    .id("habit-time")
                                    .h(px(36.))
                                    .bg(c(th::BG))
                                    .prefix(Icon::new(IconName::Clock).size(px(15.)).text_color(c(th::TEXT_DIM))),
                            ),
                        ),
                )
            })
    }
}

impl Render for HabitModal {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let heading = if self.editing.is_some() { "Edit habit" } else { "New habit" };
        let save_label = if self.editing.is_some() { "Save" } else { "Add Habit" };
        let days = self.parsed_days(cx);

        v_flex()
            .id("habit-modal")
            .track_focus(&self.focus)
            .occlude()
            .w(px(440.))
            .p(px(24.))
            .gap(px(16.))
            .bg(c(th::BG))
            .border_1()
            .border_color(c(th::BORDER))
            .shadow_lg()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    if this.calendar_open {
                        this.close_calendar(cx);
                    } else {
                        cx.emit(HabitModalEvent::Close);
                    }
                }
            }))
            .child(
                h_flex()
                    .justify_between()
                    .child(div().text_size(px(20.)).font_weight(FontWeight::BOLD).child(heading))
                    .child(
                        div()
                            .id("habit-modal-close")
                            .cursor_pointer()
                            .text_color(c(th::TEXT_DIM))
                            .hover(|d| d.text_color(c(th::TEXT)))
                            .child(Icon::new(IconName::X).size(px(18.)))
                            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(HabitModalEvent::Close))),
                    ),
            )
            .child(v_flex().gap_1p5().child(Self::field_label("Habit")).child(Input::new(&self.name).id("habit-name")))
            .child(
                h_flex()
                    .gap_3()
                    .items_start()
                    .child(v_flex().flex_1().gap_1p5().child(Self::field_label("Start")).child(self.render_start(cx)))
                    .child(
                        v_flex()
                            .w(px(150.))
                            .gap_1p5()
                            .child(Self::field_label(&format!("Track for  (min {MIN_DAYS})")))
                            .child(
                                Input::new(&self.days)
                                    .id("habit-days")
                                    .h(px(40.))
                                    .suffix(div().text_size(px(13.)).text_color(c(th::TEXT_MUTED)).child("days")),
                            ),
                    ),
            )
            .child(self.render_presets(days, cx))
            .child(self.render_reminder(cx))
            .child(
                h_flex()
                    .gap_2()
                    .pt_1()
                    .child(
                        div()
                            .flex_1()
                            .when_some(self.error.clone(), |d, e| d.text_xs().text_color(c(th::ORANGE)).child(e)),
                    )
                    .child(
                        dark_button("habit-cancel", "Cancel")
                            .bg(c(th::WORKSPACE))
                            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(HabitModalEvent::Close))),
                    )
                    .child(
                        primary_button("habit-save", save_label)
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.save(window, cx))),
                    ),
            )
    }
}

impl Focusable for HabitModal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

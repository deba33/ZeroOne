use chrono::{Duration, Local, NaiveDate, NaiveTime, TimeZone, Timelike};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::{card, muted, page_header};
use crate::model::{Recurrence, Reminder, now_ts, to_local};
use crate::store::{Store, store};

const RECURRENCES: [Recurrence; 5] = [
    Recurrence::None,
    Recurrence::Daily,
    Recurrence::Weekdays,
    Recurrence::Weekly,
    Recurrence::EveryNMinutes(30),
];

pub struct RemindersView {
    store: Entity<Store>,
    title: Entity<InputState>,
    date: Entity<InputState>,
    time: Entity<InputState>,
    every_n: Entity<InputState>,
    recurrence_idx: usize,
    error: Option<SharedString>,
    _subs: Vec<Subscription>,
}

impl RemindersView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let store = store(cx);
        let default = Local::now() + Duration::hours(1);
        let default = default.with_minute(0).unwrap_or(default);
        let title = cx.new(|cx| InputState::new(window, cx).placeholder("Remind me to…"));
        let date = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("YYYY-MM-DD")
                .default_value(default.format("%Y-%m-%d").to_string())
        });
        let time = cx.new(|cx| {
            InputState::new(window, cx).placeholder("HH:MM").default_value(default.format("%H:%M").to_string())
        });
        let every_n = cx.new(|cx| InputState::new(window, cx).placeholder("minutes").default_value("30"));
        let subs = vec![
            cx.observe(&store, |_, _, cx| cx.notify()),
            cx.subscribe_in(&title, window, |this, _, ev: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = ev {
                    this.add(window, cx);
                }
            }),
        ];
        Self { store, title, date, time, every_n, recurrence_idx: 0, error: None, _subs: subs }
    }

    fn set_when(&mut self, when: chrono::DateTime<Local>, window: &mut Window, cx: &mut Context<Self>) {
        let (d, t) = (when.format("%Y-%m-%d").to_string(), when.format("%H:%M").to_string());
        self.date.update(cx, |i, cx| i.set_value(d, window, cx));
        self.time.update(cx, |i, cx| i.set_value(t, window, cx));
        self.error = None;
        cx.notify();
    }

    fn recurrence(&self, cx: &App) -> Result<Recurrence, String> {
        match RECURRENCES[self.recurrence_idx] {
            Recurrence::EveryNMinutes(_) => {
                let n: u32 = self
                    .every_n
                    .read(cx)
                    .value()
                    .trim()
                    .parse()
                    .map_err(|_| "Repeat interval must be a whole number of minutes".to_string())?;
                if n == 0 {
                    return Err("Repeat interval must be at least 1 minute".into());
                }
                Ok(Recurrence::EveryNMinutes(n))
            }
            r => Ok(r),
        }
    }

    fn parse_when(&self, cx: &App) -> Result<i64, String> {
        let date_s = self.date.read(cx).value().trim().to_string();
        let time_s = self.time.read(cx).value().trim().to_string();
        let date = NaiveDate::parse_from_str(&date_s, "%Y-%m-%d")
            .map_err(|_| format!("Date \"{date_s}\" should look like 2026-12-31"))?;
        let time = NaiveTime::parse_from_str(&time_s, "%H:%M")
            .map_err(|_| format!("Time \"{time_s}\" should look like 09:30 (24-hour)"))?;
        Local
            .from_local_datetime(&date.and_time(time))
            .earliest()
            .map(|d| d.timestamp())
            .ok_or_else(|| "That local time does not exist (DST change)".to_string())
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.title.read(cx).value().trim().to_string();
        if title.is_empty() {
            self.error = Some("Give the reminder a title".into());
            cx.notify();
            return;
        }
        let result = self.parse_when(cx).and_then(|at| Ok((at, self.recurrence(cx)?)));
        let (mut at, recurrence) = match result {
            Ok(v) => v,
            Err(e) => {
                self.error = Some(e.into());
                cx.notify();
                return;
            }
        };
        let now = now_ts();
        if at <= now {
            match recurrence.next_after(at, now) {
                Some(next) => at = next,
                None => {
                    self.error = Some("That time is in the past".into());
                    cx.notify();
                    return;
                }
            }
        }
        let r = Reminder::new(title, at, recurrence);
        self.store.update(cx, |s, cx| s.add_reminder(r, cx));
        self.title.update(cx, |i, cx| i.set_value("", window, cx));
        self.error = None;
        cx.notify();
    }

    fn render_form(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let rec = RECURRENCES[self.recurrence_idx];
        let theme = cx.theme();
        let mut recur_row = h_flex().gap_1().flex_wrap();
        for (i, r) in RECURRENCES.iter().enumerate() {
            let label = match r {
                Recurrence::EveryNMinutes(_) => "Every N min".to_string(),
                other => other.label(),
            };
            let b = Button::new(SharedString::from(format!("rec-{i}")))
                .small()
                .label(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.recurrence_idx = i;
                    cx.notify();
                }));
            recur_row = recur_row.child(if i == self.recurrence_idx { b.primary() } else { b.ghost() });
        }

        card(cx)
            .child(Input::new(&self.title).id("rem-title"))
            .child(
                h_flex()
                    .gap_2()
                    .child(div().w(px(140.)).child(Input::new(&self.date).id("rem-date").small()))
                    .child(div().w(px(90.)).child(Input::new(&self.time).id("rem-time").small()))
                    .child(
                        Button::new("q10").small().ghost().label("+10 min").on_click(cx.listener(|this, _, w, cx| {
                            this.set_when(Local::now() + Duration::minutes(10), w, cx)
                        })),
                    )
                    .child(
                        Button::new("q60").small().ghost().label("+1 hour").on_click(cx.listener(|this, _, w, cx| {
                            this.set_when(Local::now() + Duration::hours(1), w, cx)
                        })),
                    )
                    .child(Button::new("qtm").small().ghost().label("Tomorrow 9:00").on_click(cx.listener(
                        |this, _, w, cx| {
                            let t = (Local::now() + Duration::days(1)).date_naive().and_hms_opt(9, 0, 0).unwrap();
                            if let Some(t) = Local.from_local_datetime(&t).earliest() {
                                this.set_when(t, w, cx)
                            }
                        },
                    ))),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(div().text_sm().text_color(theme.muted_foreground).child("Repeat"))
                    .child(recur_row)
                    .when(matches!(rec, Recurrence::EveryNMinutes(_)), |d| {
                        d.child(div().w(px(80.)).child(Input::new(&self.every_n).id("rem-n").small()))
                            .child(div().text_sm().child("min"))
                    }),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().when_some(self.error.clone(), |d, e| {
                        d.text_sm().text_color(cx.theme().danger).child(e)
                    }))
                    .child(
                        Button::new("rem-add")
                            .small()
                            .primary()
                            .icon(IconName::BellPlus)
                            .label("Add reminder")
                            .on_click(cx.listener(|this, _, window, cx| this.add(window, cx))),
                    ),
            )
    }

    fn render_row(&self, r: &Reminder, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (id_sw, id_del) = (r.id.clone(), r.id.clone());
        let when = to_local(r.remind_at);
        let when_text = if r.enabled {
            let today = Local::now().date_naive();
            let day = if when.date_naive() == today {
                "Today".to_string()
            } else if when.date_naive() == today.succ_opt().unwrap_or(today) {
                "Tomorrow".to_string()
            } else {
                when.format("%a %d %b").to_string()
            };
            format!("{day}, {}", when.format("%H:%M"))
        } else {
            match r.last_fired_at {
                Some(t) => format!("Done · fired {}", to_local(t).format("%d %b %H:%M")),
                None => "Off".to_string(),
            }
        };
        let linked = r.todo_id.as_deref().and_then(|id| self.store.read(cx).todo_title(id)).map(str::to_string);

        h_flex()
            .gap_3()
            .px_3()
            .py_2()
            .rounded_md()
            .hover(|d| d.bg(theme.muted))
            .child(
                Switch::new(SharedString::from(format!("sw-{}", r.id)))
                    .checked(r.enabled)
                    .accessibility_label("Enabled")
                    .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                        let on = *checked;
                        this.store.update(cx, |s, cx| s.set_reminder_enabled(&id_sw, on, cx));
                    })),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .when(!r.enabled, |d| d.text_color(theme.muted_foreground))
                            .child(r.title.clone()),
                    )
                    .when_some(linked, |d, t| d.child(muted(format!("Task: {t}"), cx))),
            )
            .child(div().text_sm().text_color(theme.muted_foreground).child(r.recurrence.label()))
            .child(div().w(px(170.)).text_sm().text_right().child(when_text))
            .child(
                Button::new(SharedString::from(format!("rdel-{}", r.id)))
                    .xsmall()
                    .ghost()
                    .icon(IconName::Trash)
                    .tooltip("Delete")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.store.update(cx, |s, cx| s.delete_reminder(&id_del, cx));
                    })),
            )
    }
}

impl Render for RemindersView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let reminders = self.store.read(cx).reminders.clone();
        let active = reminders.iter().filter(|r| r.enabled).count();
        let mut list = v_flex().gap_1();
        if reminders.is_empty() {
            list = list.child(div().py_8().flex().justify_center().child(muted(
                "No reminders yet. They pop up as Windows notifications, even when ZeroOne is in the tray.",
                cx,
            )));
        }
        for r in &reminders {
            list = list.child(self.render_row(r, cx));
        }
        v_flex()
            .size_full()
            .p_6()
            .gap_4()
            .child(page_header("Reminders", Some(format!("{active} active")), cx))
            .child(self.render_form(cx))
            .child(div().id("rem-list").flex_1().min_h_0().overflow_y_scroll().child(list))
    }
}

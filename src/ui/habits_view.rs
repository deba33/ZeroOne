//! Habits tab: a month grid (habits ⬇, days ➡) to tick days, a Progress page
//! with a year activity graph, and the Restart / Skip prompt for habits that
//! ended below 100%.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use chrono::{Datelike, Duration as ChronoDuration, Months, NaiveDate};
use gpui_kit::assets::IconName;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::calendar::first_of_month;
use super::habit_modal::{HabitModal, HabitModalEvent};
use super::theme::{self as th, c};
use super::{dark_button, overlay, primary_button};
use crate::habit::{self, DayMark, Habit, HabitState, Ticks};
use crate::model::{Timestamp, format_time_min, now_ts, to_local, today};
use crate::store::{Store, store};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Grid,
    Progress,
}

const NAME_W: f32 = 230.;
const DONE_W: f32 = 60.;
const CELL: f32 = 20.;
const GRAPH_CELL: f32 = 16.;
const GRAPH_GAP: f32 = 4.;
/// Activity graph shades, nothing done → everything done.
const SHADES: [u32; 5] = [0x3E3E3E, 0x4B3880, 0x6342B0, 0x774FD6, 0x8A5CF5];

pub struct HabitsView {
    store: Entity<Store>,
    focus: FocusHandle,
    mode: Mode,
    /// First day of the month shown in the grid.
    month: NaiveDate,
    /// Year shown on the Progress page.
    year: i32,
    /// Progress graph narrowed to one habit.
    graph_habit: Option<String>,
    filter_open: bool,
    filter_closed_at: Option<Instant>,
    modal: Option<Entity<HabitModal>>,
    menu: Option<(String, Point<Pixels>)>,
    confirm_delete: Option<String>,
    /// Unfinished habits put off with "Ask me later" during this visit.
    snoozed: HashSet<String>,
    _subs: Vec<Subscription>,
    _modal_sub: Option<Subscription>,
}

fn days_in_month(first: NaiveDate) -> i64 {
    ((first + Months::new(1)) - first).num_days()
}

/// "Dec 1 – 21", "Nov 20 – Dec 19", "Dec 20, 2026 – Jan 9, 2027".
fn range_label(h: &Habit) -> String {
    let (s, e) = (h.start, h.end());
    if s.year() != e.year() {
        format!("{} – {}", s.format("%b %-d, %Y"), e.format("%b %-d, %Y"))
    } else if s.month() != e.month() {
        format!("{} – {}", s.format("%b %-d"), e.format("%b %-d"))
    } else {
        format!("{} – {}", s.format("%b %-d"), e.format("%-d"))
    }
}

fn weekday_letter(d: NaiveDate) -> String {
    d.format("%a").to_string().chars().take(1).collect()
}

fn cell_tip(d: NaiveDate, ticks: &Ticks, today: NaiveDate, now: Timestamp) -> String {
    let day = d.format("%a %-d %b");
    match ticks.get(&d) {
        Some(&at) if habit::is_late(d, at) => {
            format!("{day} · done late (ticked {}) · click to untick", to_local(at).format("%a %-d %b, %H:%M"))
        }
        Some(_) => format!("{day} · done · click to untick"),
        None if d > today => format!("{day} · upcoming"),
        None if habit::is_late(d, now) => format!("{day} · not ticked · ticking it now counts as late (¾ day)"),
        None => format!("{day} · click to tick"),
    }
}

/// A progress bar `w` pixels wide, `share` (0..=1) filled.
fn bar(w: f32, share: f64) -> Div {
    div()
        .w(px(w))
        .h(px(6.))
        .flex_shrink_0()
        .bg(c(th::WORKSPACE))
        .child(div().h_full().w(px((w as f64 * share.clamp(0.0, 1.0)) as f32)).bg(c(th::ACCENT)))
}

fn icon_button(id: &'static str, icon: IconName) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(36.))
        .flex()
        .items_center()
        .justify_center()
        .bg(c(th::BG))
        .hover(|d| d.bg(c(0x4A4A4A)))
        .cursor_pointer()
        .child(Icon::new(icon).size(px(16.)))
}

impl HabitsView {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        let store = store(cx);
        let today = today();
        Self {
            _subs: vec![cx.observe(&store, |_, _, cx| cx.notify())],
            store,
            focus: cx.focus_handle(),
            mode: Mode::Grid,
            month: first_of_month(today),
            year: today.year(),
            graph_habit: None,
            filter_open: false,
            filter_closed_at: None,
            modal: None,
            menu: None,
            confirm_delete: None,
            snoozed: HashSet::new(),
            _modal_sub: None,
        }
    }

    /// The tab was opened: unfinished habits put off earlier ask again.
    pub fn shown(&mut self, cx: &mut Context<Self>) {
        self.snoozed.clear();
        cx.notify();
    }

    /// "Open habit" from Reminders: the grid at the current month.
    pub fn show_today(&mut self, cx: &mut Context<Self>) {
        self.mode = Mode::Grid;
        self.month = first_of_month(today());
        cx.notify();
    }

    // ---------------------------------------------------------------- actions

    fn open_modal(&mut self, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let existing = id.and_then(|id| self.store.read(cx).habit(&id).cloned());
        let modal = cx.new(|cx| HabitModal::new(existing.as_ref(), window, cx));
        self._modal_sub = Some(cx.subscribe(&modal, |this, _, ev: &HabitModalEvent, cx| match ev {
            HabitModalEvent::Close => {
                this.modal = None;
                this._modal_sub = None;
                cx.notify();
            }
        }));
        self.modal = Some(modal);
        self.menu = None;
        cx.notify();
    }

    fn open_menu(&mut self, id: String, pos: Point<Pixels>, cx: &mut Context<Self>) {
        self.menu = Some((id, pos));
        cx.notify();
    }

    fn toggle_filter(&mut self, cx: &mut Context<Self>) {
        let just_closed = self.filter_closed_at.is_some_and(|t| t.elapsed() < Duration::from_millis(250));
        self.filter_open = !self.filter_open && !just_closed;
        cx.notify();
    }

    fn close_filter(&mut self, cx: &mut Context<Self>) {
        if self.filter_open {
            self.filter_open = false;
            self.filter_closed_at = Some(Instant::now());
            cx.notify();
        }
    }

    fn on_escape(&mut self, cx: &mut Context<Self>) {
        if self.menu.take().is_some() || self.confirm_delete.take().is_some() {
            cx.notify();
        } else if self.filter_open {
            self.close_filter(cx);
        } else if self.mode == Mode::Progress {
            self.mode = Mode::Grid;
            cx.notify();
        }
    }

    // ---------------------------------------------------------------- grid

    fn render_grid_toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let today = today();
        let (first, last) = (self.month, self.month + ChronoDuration::days(days_in_month(self.month) - 1));
        let status = {
            let s = self.store.read(cx);
            let shown = s.habits.iter().filter(|h| h.overlaps(first, last)).count();
            let running: Vec<&Habit> = s.habits.iter().filter(|h| h.contains(today) && !h.closed_incomplete).collect();
            let done = running.iter().filter(|h| s.ticks_of(&h.id).contains_key(&today)).count();
            match (shown, running.len()) {
                (0, _) => String::new(),
                (n, 0) => format!("{n} habit{}", if n == 1 { "" } else { "s" }),
                (n, r) => format!("{n} habit{}  ·  {done} of {r} done today", if n == 1 { "" } else { "s" }),
            }
        };

        let add = h_flex()
            .id("add-habit")
            .h(px(36.))
            .pl(px(14.))
            .pr(px(16.))
            .gap_2()
            .bg(c(th::ACCENT))
            .hover(|d| d.bg(c(th::ACCENT_HOVER)))
            .cursor_pointer()
            .text_sm()
            .font_weight(FontWeight::BOLD)
            .child(Icon::new(IconName::Plus).size(px(14.)))
            .child("Add Habit")
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.open_modal(None, window, cx)));

        let nav = h_flex()
            .gap(px(2.))
            .child(icon_button("prev-month", IconName::ChevronLeft).on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| {
                    this.month = this.month - Months::new(1);
                    cx.notify();
                },
            )))
            .child(
                div()
                    .h(px(36.))
                    .px_4()
                    .flex()
                    .items_center()
                    .bg(c(th::BG))
                    .text_sm()
                    .child(self.month.format("%B %Y").to_string()),
            )
            .child(icon_button("next-month", IconName::ChevronRight).on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| {
                    this.month = this.month + Months::new(1);
                    cx.notify();
                },
            )));

        let this_month = first_of_month(today);
        h_flex()
            .gap_3()
            .child(add)
            .child(nav)
            .when(self.month != this_month, |d| {
                d.child(
                    div()
                        .id("this-month")
                        .text_sm()
                        .text_color(c(th::TEXT_DIM))
                        .cursor_pointer()
                        .hover(|d| d.text_color(c(th::TEXT)))
                        .child("This month")
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.month = this_month;
                            cx.notify();
                        })),
                )
            })
            .child(div().flex_1())
            .child(div().text_size(px(13.)).text_color(c(th::TEXT_MUTED)).child(status))
            .child(
                dark_button("open-progress", "Progress")
                    .px(px(14.))
                    .child(Icon::new(IconName::ChartColumn).size(px(15.)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.mode = Mode::Progress;
                        this.year = today.year();
                        this.graph_habit = None;
                        this.menu = None;
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    fn render_cell(
        &self,
        h: &Habit,
        ticks: &Ticks,
        d: NaiveDate,
        today: NaiveDate,
        now: Timestamp,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let slot = div().flex_1().min_w_0().flex().justify_center();
        if !h.contains(d) {
            return slot.child(div().size(px(CELL))).into_any_element();
        }
        let check = || Icon::new(IconName::Check).size(px(13.)).text_color(c(th::TEXT));
        let sq = div()
            .id(SharedString::from(format!("cell-{}-{d}", h.id)))
            .size(px(CELL))
            .flex()
            .items_center()
            .justify_center();
        let sq = match habit::mark(ticks, d) {
            Some(DayMark::OnTime) => sq.bg(c(th::ACCENT)).child(check()),
            Some(DayMark::Late) => sq.bg(c(th::ORANGE)).child(check()),
            None if d < today => sq.bg(c(th::BORDER)),
            None if d == today => sq.border_1().border_color(c(th::ACCENT)),
            None => sq.border_1().border_color(c(th::BORDER)),
        };
        let clickable = d <= today && !h.closed_incomplete;
        let tip: SharedString = cell_tip(d, ticks, today, now).into();
        let id = h.id.clone();
        let sq = sq.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)).when(clickable, |sq| {
            sq.cursor_pointer().hover(|s| s.opacity(0.75)).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                let id = id.clone();
                this.store.update(cx, |s, cx| s.toggle_habit_day(&id, d, cx));
            }))
        });
        slot.child(sq).into_any_element()
    }

    fn render_row(
        &self,
        h: &Habit,
        ticks: &Ticks,
        first: NaiveDate,
        n: i64,
        today: NaiveDate,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let now = now_ts();
        let p = h.progress(ticks);
        let id = h.id.clone();
        let meta = h_flex()
            .gap(px(5.))
            .text_size(px(11.))
            .text_color(c(th::TEXT_MUTED))
            .child(format!("{} days  ·  {}", h.days, range_label(h)))
            .when_some(h.reminder_min, |d, m| {
                d.child("·").child(Icon::new(IconName::Bell).size(px(11.))).child(format_time_min(m))
            });
        let name = v_flex()
            .id(SharedString::from(format!("habit-name-{}", h.id)))
            .w(px(NAME_W))
            .flex_shrink_0()
            .pr_3()
            .gap(px(3.))
            .child(div().text_size(px(13.)).font_weight(FontWeight::BOLD).truncate().child(h.name.clone()))
            .child(meta)
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| this.open_menu(id.clone(), ev.position, cx)),
            );
        let mut days = h_flex().flex_1().min_w_0();
        for i in 0..n {
            days = days.child(self.render_cell(h, ticks, first + ChronoDuration::days(i), today, now, cx));
        }
        h_flex()
            .h(px(52.))
            .flex_shrink_0()
            .when(h.closed_incomplete, |d| d.opacity(0.55))
            .child(name)
            .child(days)
            .child(
                h_flex()
                    .w(px(DONE_W))
                    .flex_shrink_0()
                    .justify_end()
                    .text_size(px(13.))
                    .font_weight(FontWeight::BOLD)
                    .child(format!("{}/{}", p.ticked(), p.days)),
            )
            .into_any_element()
    }

    fn render_grid(&self, cx: &mut Context<Self>) -> AnyElement {
        let first = self.month;
        let n = days_in_month(first);
        let last = first + ChronoDuration::days(n - 1);
        let today = today();
        let rows: Vec<(Habit, Ticks)> = {
            let s = self.store.read(cx);
            s.habits
                .iter()
                .filter(|h| h.overlaps(first, last))
                .map(|h| (h.clone(), s.ticks_of(&h.id).clone()))
                .collect()
        };
        if rows.is_empty() {
            return v_flex()
                .flex_1()
                .items_center()
                .justify_center()
                .gap_2()
                .bg(c(th::COLUMN))
                .child(
                    div()
                        .text_base()
                        .font_weight(FontWeight::BOLD)
                        .child(format!("No habits in {}", first.format("%B %Y"))),
                )
                .child(div().text_sm().text_color(c(th::TEXT_MUTED)).child(
                    "Click + Add Habit to start one. Each habit runs for the number of days you choose (at least 7).",
                ))
                .into_any_element();
        }

        let mut header_days = h_flex().flex_1().min_w_0();
        for i in 0..n {
            let d = first + ChronoDuration::days(i);
            let is_today = d == today;
            header_days = header_days.child(
                div().flex_1().min_w_0().flex().justify_center().child(
                    v_flex()
                        .w(px(CELL))
                        .h(px(34.))
                        .items_center()
                        .justify_center()
                        .gap(px(1.))
                        .when(is_today, |d| d.bg(c(th::ACCENT)))
                        .child(
                            div()
                                .text_size(px(11.))
                                .font_weight(FontWeight::BOLD)
                                .text_color(c(if is_today { th::TEXT } else { th::TEXT_DIM }))
                                .child(format!("{:02}", d.day())),
                        )
                        .child(
                            div()
                                .text_size(px(9.))
                                .text_color(c(if is_today { th::TEXT } else { th::TEXT_MUTED }))
                                .child(weekday_letter(d)),
                        ),
                ),
            );
        }
        let label = |text: &'static str| {
            div().text_size(px(11.)).font_weight(FontWeight::BOLD).text_color(c(th::TEXT_MUTED)).child(text)
        };
        let header = h_flex()
            .h(px(44.))
            .flex_shrink_0()
            .child(div().w(px(NAME_W)).flex_shrink_0().child(label("HABITS")))
            .child(header_days)
            .child(h_flex().w(px(DONE_W)).flex_shrink_0().justify_end().child(label("DONE")));

        let mut body = v_flex();
        for (h, ticks) in &rows {
            body = body
                .child(div().h(px(1.)).flex_shrink_0().bg(c(th::WORKSPACE)))
                .child(self.render_row(h, ticks, first, n, today, cx));
        }
        v_flex()
            .min_h_0()
            .bg(c(th::COLUMN))
            .px_4()
            .py(px(6.))
            .child(header)
            .child(div().id("habit-rows").min_h_0().overflow_y_scroll().child(body))
            .into_any_element()
    }

    fn render_legend() -> AnyElement {
        let item = |sq: Div, label: &'static str| {
            h_flex()
                .gap(px(6.))
                .child(sq.size(px(12.)).flex_shrink_0())
                .child(div().text_size(px(11.)).text_color(c(th::TEXT_DIM)).child(label))
        };
        h_flex()
            .flex_wrap()
            .gap(px(16.))
            .child(item(div().bg(c(th::ACCENT)), "Done"))
            .child(item(div().bg(c(th::ORANGE)), "Done late (counts ¾ day; ticked 12 h+ after the day ended)"))
            .child(item(div().bg(c(th::BORDER)), "Missed"))
            .child(item(div().border_1().border_color(c(th::ACCENT)), "Today"))
            .child(item(
                div().border_1().border_color(c(th::BORDER)),
                "Upcoming  ·  click today or a past day to tick it, right-click a habit to edit or delete",
            ))
            .into_any_element()
    }

    // ---------------------------------------------------------------- progress

    fn render_progress(&self, cx: &mut Context<Self>) -> AnyElement {
        let today = today();
        let y = self.year;
        let jan1 = NaiveDate::from_ymd_opt(y, 1, 1).unwrap_or(today);
        let dec31 = NaiveDate::from_ymd_opt(y, 12, 31).unwrap_or(today);
        let all: Vec<(Habit, Ticks, HabitState)> = {
            let s = self.store.read(cx);
            s.habits
                .iter()
                .map(|h| {
                    let t = s.ticks_of(&h.id).clone();
                    let st = h.state(&t, today);
                    (h.clone(), t, st)
                })
                .collect()
        };

        // toolbar
        let current_year = today.year();
        let toolbar = h_flex()
            .gap_4()
            .child(
                dark_button("back-to-grid", "Habits")
                    .px(px(14.))
                    .child(Icon::new(IconName::ChevronLeft).size(px(15.)))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.mode = Mode::Grid;
                        this.filter_open = false;
                        cx.notify();
                    })),
            )
            .child(div().text_size(px(18.)).font_weight(FontWeight::BOLD).child("Progress"))
            .child(div().flex_1())
            .child(
                h_flex()
                    .gap(px(2.))
                    .child(icon_button("prev-year", IconName::ChevronLeft).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| {
                            this.year -= 1;
                            cx.notify();
                        },
                    )))
                    .child(
                        div().h(px(36.)).px(px(18.)).flex().items_center().bg(c(th::BG)).text_sm().child(y.to_string()),
                    )
                    .child(
                        icon_button("next-year", IconName::ChevronRight)
                            .when(y >= current_year, |d| d.opacity(0.35).cursor_default())
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if this.year < current_year {
                                    this.year += 1;
                                    cx.notify();
                                }
                            })),
                    ),
            );

        // tiles
        let active: Vec<&Habit> = all.iter().filter(|(_, _, s)| *s == HabitState::Active).map(|(h, _, _)| h).collect();
        let ends = match (active.iter().map(|h| h.end()).min(), active.iter().map(|h| h.end()).max()) {
            (Some(a), Some(b)) if a == b => format!("Ending {}", a.format("%b %-d")),
            (Some(a), Some(b)) => format!("Ending {} – {}", a.format("%b %-d"), b.format("%b %-d")),
            _ => "Nothing running".into(),
        };
        let finished_in_year = |s: &HabitState, h: &Habit| {
            matches!(s, HabitState::Completed | HabitState::Incomplete | HabitState::Unfinished) && h.end().year() == y
        };
        let completed = all.iter().filter(|(h, _, s)| *s == HabitState::Completed && h.end().year() == y).count();
        let incomplete = all.iter().filter(|(h, _, s)| finished_in_year(s, h)).count() - completed;
        let best = all
            .iter()
            .filter_map(|(h, t, _)| h.best_streak(t, jan1, dec31.min(today)).map(|s| (h.name.clone(), s)))
            .max_by_key(|(_, s)| s.days);
        let (mut ticks_n, mut late_n) = (0i64, 0i64);
        for (h, t, _) in &all {
            for (&d, &at) in t.range(jan1..=dec31) {
                if h.contains(d) {
                    ticks_n += 1;
                    late_n += habit::is_late(d, at) as i64;
                }
            }
        }
        let on_time_pct = if ticks_n > 0 { ((ticks_n - late_n) * 100) / ticks_n } else { 0 };
        let tile = |big: String, label: String, sub: AnyElement| {
            h_flex()
                .flex_1()
                .min_w_0()
                .gap(px(14.))
                .px_4()
                .py_3()
                .bg(c(th::COLUMN))
                .child(div().text_size(px(26.)).font_weight(FontWeight::BOLD).child(big))
                .child(
                    v_flex()
                        .min_w_0()
                        .gap(px(2.))
                        .child(div().text_xs().text_color(c(th::TEXT_DIM)).child(label))
                        .child(sub),
                )
        };
        let small = |text: String| div().text_size(px(11.)).text_color(c(th::TEXT_MUTED)).truncate().child(text);
        let tiles = h_flex()
            .gap_3()
            .child(tile(active.len().to_string(), "Active habits".into(), small(ends).into_any_element()))
            .child(tile(
                completed.to_string(),
                "Completed habits".into(),
                small(format!("{incomplete} incomplete")).into_any_element(),
            ))
            .child(match &best {
                Some((name, s)) => tile(
                    s.days.to_string(),
                    "Best streak (days)".into(),
                    small(format!("{name}  ·  {} – {}", s.from.format("%b %-d"), s.to.format("%b %-d")))
                        .into_any_element(),
                ),
                None => tile("0".into(), "Best streak (days)".into(), small("No streak yet".into()).into_any_element()),
            })
            .child(tile(
                ticks_n.to_string(),
                format!("Ticks in {y}"),
                h_flex()
                    .gap(px(4.))
                    .text_size(px(11.))
                    .text_color(c(th::TEXT_MUTED))
                    .child(format!("{on_time_pct}% on time  ·"))
                    .child(div().text_color(c(th::ORANGE)).child(format!("{late_n} late")))
                    .into_any_element(),
            ));

        let graph = self.render_graph(&all, jan1, dec31, today, ticks_n, cx);
        let lists = self.render_lists(&all, y, cx);

        v_flex().size_full().gap_3().child(toolbar).child(tiles).child(graph).child(lists).into_any_element()
    }

    fn render_graph(
        &self,
        all: &[(Habit, Ticks, HabitState)],
        jan1: NaiveDate,
        dec31: NaiveDate,
        today: NaiveDate,
        ticks_n: i64,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let one = self.graph_habit.as_ref().and_then(|id| all.iter().find(|(h, _, _)| &h.id == id));
        let start = jan1 - ChronoDuration::days(jan1.weekday().num_days_from_sunday() as i64);
        let weeks = ((dec31 - start).num_days() / 7) + 1;
        let pitch = GRAPH_CELL + GRAPH_GAP;

        let mut columns = h_flex().gap(px(GRAPH_GAP));
        for w in 0..weeks {
            let mut col = v_flex().gap(px(GRAPH_GAP));
            for r in 0..7 {
                let d = start + ChronoDuration::days(w * 7 + r);
                let base = div().size(px(GRAPH_CELL));
                if d < jan1 || d > dec31 {
                    col = col.child(base);
                    continue;
                }
                if d > today {
                    col = col.child(base);
                    continue;
                }
                let day = d.format("%a, %-d %b").to_string();
                let (color, tip) = match one {
                    Some((h, t, _)) => {
                        if !h.contains(d) {
                            (SHADES[0], format!("{day} · not tracked"))
                        } else {
                            match habit::mark(t, d) {
                                Some(DayMark::OnTime) => (th::ACCENT, format!("{day} · done")),
                                Some(DayMark::Late) => (th::ORANGE, format!("{day} · done late")),
                                None if d < today => (th::BORDER, format!("{day} · missed")),
                                None => (SHADES[0], format!("{day} · not ticked yet")),
                            }
                        }
                    }
                    None => {
                        let running: Vec<&(Habit, Ticks, HabitState)> =
                            all.iter().filter(|(h, _, _)| h.contains(d)).collect();
                        let share = habit::day_share(running.iter().map(|(h, t, _)| (h, t)), d);
                        let done = running.iter().filter(|(_, t, _)| t.contains_key(&d)).count();
                        let late = running.iter().filter(|(_, t, _)| habit::mark(t, d) == Some(DayMark::Late)).count();
                        let tip = match running.len() {
                            0 => format!("{day} · no habits"),
                            n => format!(
                                "{day} · {done} of {n} habit{} done{}",
                                if n == 1 { "" } else { "s" },
                                if late > 0 { format!(" ({late} late)") } else { String::new() }
                            ),
                        };
                        (SHADES[habit::level(share) as usize], tip)
                    }
                };
                let tip: SharedString = tip.into();
                col = col.child(
                    base.id(SharedString::from(format!("g-{d}")))
                        .bg(c(color))
                        .when(d == today, |d| d.border_1().border_color(c(th::TEXT)))
                        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)),
                );
            }
            columns = columns.child(col);
        }

        // month labels above the first week of each month
        let mut months = div().relative().h(px(12.)).w(px(34. + weeks as f32 * pitch));
        for m in 1..=12 {
            let Some(first) = NaiveDate::from_ymd_opt(jan1.year(), m, 1) else { continue };
            let col = (first - start).num_days() / 7;
            months = months.child(
                div()
                    .absolute()
                    .top_0()
                    .left(px(34. + col as f32 * pitch))
                    .text_size(px(10.))
                    .text_color(c(th::TEXT_MUTED))
                    .child(first.format("%b").to_string()),
            );
        }
        let mut weekdays = div().relative().w(px(30.)).h(px(7. * pitch - GRAPH_GAP));
        for (row, name) in [(1, "Mon"), (3, "Wed"), (5, "Fri")] {
            weekdays = weekdays.child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(row as f32 * pitch + 1.))
                    .text_size(px(10.))
                    .text_color(c(th::TEXT_MUTED))
                    .child(name),
            );
        }

        // header: legend + habit filter
        let filter_label = one.map(|(h, _, _)| h.name.clone()).unwrap_or_else(|| "All habits".into());
        let mut legend =
            h_flex().gap(px(4.)).child(div().text_size(px(11.)).text_color(c(th::TEXT_MUTED)).child("Less"));
        if one.is_some() {
            legend = h_flex()
                .gap(px(4.))
                .child(div().size(px(12.)).bg(c(th::ACCENT)))
                .child(div().text_size(px(11.)).text_color(c(th::TEXT_MUTED)).mr_2().child("Done"))
                .child(div().size(px(12.)).bg(c(th::ORANGE)))
                .child(div().text_size(px(11.)).text_color(c(th::TEXT_MUTED)).mr_2().child("Late"))
                .child(div().size(px(12.)).bg(c(th::BORDER)))
                .child(div().text_size(px(11.)).text_color(c(th::TEXT_MUTED)).child("Missed"));
        } else {
            for shade in SHADES {
                legend = legend.child(div().size(px(12.)).bg(c(shade)));
            }
            legend = legend.child(div().text_size(px(11.)).text_color(c(th::TEXT_MUTED)).child("More"));
        }
        let year_habits: Vec<(String, String)> = all
            .iter()
            .filter(|(h, _, _)| h.overlaps(jan1, dec31))
            .map(|(h, _, _)| (h.id.clone(), h.name.clone()))
            .collect();
        let filter =
            div()
                .relative()
                .child(
                    h_flex()
                        .id("graph-filter")
                        .h(px(30.))
                        .px_3()
                        .gap(px(16.))
                        .bg(c(th::BG))
                        .cursor_pointer()
                        .hover(|d| d.bg(c(0x4A4A4A)))
                        .child(div().max_w(px(220.)).truncate().text_size(px(13.)).child(filter_label))
                        .child(Icon::new(IconName::ChevronDown).size(px(14.)).text_color(c(th::TEXT_DIM)))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_filter(cx))),
                )
                .when(self.filter_open, |d| {
                    let mut list = v_flex()
                        .id("graph-filter-list")
                        .occlude()
                        .w(px(260.))
                        .max_h(px(320.))
                        .overflow_y_scroll()
                        .p_1()
                        .bg(c(th::BG))
                        .border_1()
                        .border_color(c(th::BORDER))
                        .shadow_lg()
                        .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_filter(cx)));
                    let selected = self.graph_habit.clone();
                    let options = std::iter::once((None, "All habits".to_string()))
                        .chain(year_habits.iter().map(|(id, name)| (Some(id.clone()), name.clone())));
                    for (i, (id, name)) in options.enumerate() {
                        let on = id == selected;
                        list = list.child(
                            h_flex()
                                .id(SharedString::from(format!("gf-{i}")))
                                .h(px(32.))
                                .px(px(10.))
                                .gap_2()
                                .text_sm()
                                .cursor_pointer()
                                .when(on, |d| d.bg(c(th::WORKSPACE)))
                                .hover(|d| d.bg(c(th::WORKSPACE)))
                                .child(div().flex_1().truncate().child(name))
                                .when(on, |d| d.child(Icon::new(IconName::Check).size(px(14.))))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.graph_habit = id.clone();
                                    this.close_filter(cx);
                                })),
                        );
                    }
                    d.child(
                        div().absolute().top(px(34.)).right_0().child(
                            deferred(anchored().snap_to_window_with_margin(px(8.)).child(list)).with_priority(3),
                        ),
                    )
                });

        let year = jan1.year();
        v_flex()
            .flex_shrink_0()
            .gap_3()
            .p_4()
            .bg(c(th::COLUMN))
            .child(
                h_flex()
                    .justify_between()
                    .child(
                        h_flex()
                            .gap(px(10.))
                            .child(div().text_sm().font_weight(FontWeight::BOLD).child("Activity"))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(c(th::TEXT_MUTED))
                                    .child(format!("{ticks_n} ticks in {year}")),
                            ),
                    )
                    .child(h_flex().gap(px(20.)).child(legend).child(filter)),
            )
            .child(
                div().id("graph-scroll").overflow_x_scroll().child(
                    v_flex().gap(px(4.)).child(months).child(h_flex().gap(px(4.)).child(weekdays).child(columns)),
                ),
            )
            .into_any_element()
    }

    fn render_lists(&self, all: &[(Habit, Ticks, HabitState)], year: i32, cx: &mut Context<Self>) -> AnyElement {
        let today = today();
        let mut running: Vec<&(Habit, Ticks, HabitState)> =
            all.iter().filter(|(_, _, s)| matches!(s, HabitState::Active | HabitState::Upcoming)).collect();
        running.sort_by_key(|(h, _, _)| h.end());
        let mut finished: Vec<&(Habit, Ticks, HabitState)> = all
            .iter()
            .filter(|(h, _, s)| {
                matches!(s, HabitState::Completed | HabitState::Incomplete | HabitState::Unfinished)
                    && h.end().year() == year
            })
            .collect();
        finished.sort_by_key(|(h, _, _)| std::cmp::Reverse(h.end()));
        let selected = self.graph_habit.clone();

        let card = |title: String, hint: &'static str, list: Stateful<Div>| {
            v_flex()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .pt(px(14.))
                .px_4()
                .pb_2()
                .bg(c(th::COLUMN))
                .child(
                    h_flex()
                        .h(px(24.))
                        .flex_shrink_0()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(11.))
                                .font_weight(FontWeight::BOLD)
                                .text_color(c(th::TEXT_MUTED))
                                .child(title),
                        )
                        .child(div().text_size(px(11.)).text_color(c(th::TEXT_MUTED)).child(hint)),
                )
                .child(list)
        };

        let mut run_list = v_flex();
        if running.is_empty() {
            run_list = run_list.child(div().py_3().text_sm().text_color(c(th::TEXT_MUTED)).child("Nothing running."));
        }
        for (h, t, s) in &running {
            let p = h.progress(t);
            let on = selected.as_deref() == Some(h.id.as_str());
            let (id_click, id_menu) = (h.id.clone(), h.id.clone());
            let when = if *s == HabitState::Upcoming {
                format!("{}  ·  starts {}", range_label(h), h.start.format("%a %-d %b"))
            } else {
                format!("{}  ·  {} days left", range_label(h), h.days_left(today))
            };
            run_list = run_list.child(
                h_flex()
                    .id(SharedString::from(format!("run-{}", h.id)))
                    .h(px(44.))
                    .flex_shrink_0()
                    .px_2()
                    .gap_4()
                    .cursor_pointer()
                    .when(on, |d| d.bg(c(th::BG)))
                    .hover(|d| d.bg(c(th::BG)))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(3.))
                            .child(
                                div().text_size(px(13.)).font_weight(FontWeight::BOLD).truncate().child(h.name.clone()),
                            )
                            .child(
                                h_flex().gap(px(4.)).text_size(px(11.)).text_color(c(th::TEXT_MUTED)).child(when).when(
                                    p.late > 0,
                                    |d| {
                                        d.child("·")
                                            .child(div().text_color(c(th::ORANGE)).child(format!("{} late", p.late)))
                                    },
                                ),
                            ),
                    )
                    .child(bar(140., p.score()))
                    .child(
                        h_flex()
                            .w(px(48.))
                            .flex_shrink_0()
                            .justify_end()
                            .text_size(px(13.))
                            .font_weight(FontWeight::BOLD)
                            .child(format!("{}/{}", p.ticked(), p.days)),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        let id = id_click.clone();
                        this.graph_habit =
                            if this.graph_habit.as_deref() == Some(id.as_str()) { None } else { Some(id) };
                        cx.notify();
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            this.open_menu(id_menu.clone(), ev.position, cx)
                        }),
                    ),
            );
        }

        let mut done_list = v_flex();
        if finished.is_empty() {
            done_list = done_list
                .child(div().py_3().text_sm().text_color(c(th::TEXT_MUTED)).child(format!("None finished in {year}.")));
        }
        let n_completed = finished.iter().filter(|(_, _, s)| *s == HabitState::Completed).count();
        for (h, t, s) in &finished {
            let p = h.progress(t);
            let on = selected.as_deref() == Some(h.id.as_str());
            let (id_click, id_menu) = (h.id.clone(), h.id.clone());
            let (chip_bg, chip_fg, chip) = match s {
                HabitState::Completed => (th::ACCENT, th::TEXT, "Completed"),
                HabitState::Unfinished => (th::WORKSPACE, th::ORANGE, "Unfinished"),
                _ => (th::WORKSPACE, th::TEXT_DIM, "Incomplete"),
            };
            done_list = done_list.child(
                h_flex()
                    .id(SharedString::from(format!("fin-{}", h.id)))
                    .h(px(36.))
                    .flex_shrink_0()
                    .px_2()
                    .gap_4()
                    .cursor_pointer()
                    .when(on, |d| d.bg(c(th::BG)))
                    .hover(|d| d.bg(c(th::BG)))
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(10.))
                            .child(
                                div().text_size(px(13.)).font_weight(FontWeight::BOLD).truncate().child(h.name.clone()),
                            )
                            .child(div().text_size(px(11.)).text_color(c(th::TEXT_MUTED)).truncate().child(format!(
                                "{} days  ·  {}",
                                h.days,
                                range_label(h)
                            ))),
                    )
                    .child(
                        div()
                            .w(px(76.))
                            .h(px(20.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(c(chip_bg))
                            .text_size(px(10.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(c(chip_fg))
                            .child(chip),
                    )
                    .child(bar(100., p.score()))
                    .child(h_flex().w(px(92.)).flex_shrink_0().justify_end().text_size(px(12.)).child(format!(
                        "{}/{}  ·  {}%",
                        p.ticked(),
                        p.days,
                        p.percent()
                    )))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        let id = id_click.clone();
                        this.graph_habit =
                            if this.graph_habit.as_deref() == Some(id.as_str()) { None } else { Some(id) };
                        cx.notify();
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            this.open_menu(id_menu.clone(), ev.position, cx)
                        }),
                    ),
            );
        }

        h_flex()
            .flex_1()
            .min_h_0()
            .items_stretch()
            .gap_3()
            .child(card(
                format!("IN PROGRESS  ·  {}", running.len()),
                "Click a habit to show only it on the graph",
                v_flex().id("run-list").flex_1().min_h_0().overflow_y_scroll().child(run_list),
            ))
            .child(card(
                format!("FINISHED  ·  {}  ·  {} completed", finished.len(), n_completed),
                "Right-click an incomplete habit to restart it",
                v_flex().id("done-list").flex_1().min_h_0().overflow_y_scroll().child(done_list),
            ))
            .into_any_element()
    }

    // ---------------------------------------------------------------- overlays

    fn render_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (id, pos) = self.menu.clone()?;
        let state = {
            let s = self.store.read(cx);
            let h = s.habit(&id)?;
            s.habit_state(h)
        };
        let item = |eid: &'static str, icon: IconName, label: &'static str| {
            h_flex()
                .id(eid)
                .h(px(32.))
                .px(px(10.))
                .gap(px(10.))
                .text_sm()
                .cursor_pointer()
                .hover(|d| d.bg(c(th::WORKSPACE)))
                .child(Icon::new(icon).size(px(14.)))
                .child(label)
        };
        let (id_edit, id_restart, id_delete) = (id.clone(), id.clone(), id);
        let menu = v_flex()
            .id("habit-menu")
            .occlude()
            .w(px(200.))
            .p_1()
            .bg(c(th::BG))
            .border_1()
            .border_color(c(th::BORDER))
            .shadow_lg()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.menu = None;
                cx.notify();
            }))
            .child(item("hm-edit", IconName::Pencil, "Edit").on_click(
                cx.listener(move |this, _: &ClickEvent, window, cx| this.open_modal(Some(id_edit.clone()), window, cx)),
            ))
            .when(matches!(state, HabitState::Unfinished | HabitState::Incomplete), |m| {
                m.child(item("hm-restart", IconName::RotateCcw, "Restart from today").on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        this.menu = None;
                        let id = id_restart.clone();
                        this.store.update(cx, |s, cx| s.restart_habit(&id, cx));
                    },
                )))
            })
            .child(div().h(px(1.)).my_1().bg(c(th::WORKSPACE)))
            .child(item("hm-delete", IconName::Trash, "Delete habit").on_click(cx.listener(
                move |this, _: &ClickEvent, _, cx| {
                    this.menu = None;
                    this.confirm_delete = Some(id_delete.clone());
                    cx.notify();
                },
            )));
        Some(
            deferred(anchored().position(pos).snap_to_window_with_margin(px(8.)).child(menu))
                .with_priority(3)
                .into_any_element(),
        )
    }

    fn render_confirm_delete(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = self.confirm_delete.clone()?;
        let (name, ticks) = {
            let s = self.store.read(cx);
            let h = s.habit(&id)?;
            (h.name.clone(), s.ticks_of(&id).len())
        };
        let dialog = v_flex()
            .id("habit-delete")
            .occlude()
            .w(px(420.))
            .p(px(24.))
            .gap_4()
            .bg(c(th::BG))
            .border_1()
            .border_color(c(th::BORDER))
            .shadow_lg()
            .child(div().text_size(px(20.)).font_weight(FontWeight::BOLD).child("Delete habit?"))
            .child(div().text_sm().text_color(c(th::TEXT_DIM)).child(format!(
                "\"{name}\" and its {ticks} tick{} will be deleted. This can't be undone.",
                if ticks == 1 { "" } else { "s" }
            )))
            .child(
                h_flex()
                    .gap_2()
                    .justify_end()
                    .child(dark_button("hd-cancel", "Cancel").bg(c(th::WORKSPACE)).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| {
                            this.confirm_delete = None;
                            cx.notify();
                        },
                    )))
                    .child(primary_button("hd-ok", "Delete").on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            this.confirm_delete = None;
                            if this.graph_habit.as_deref() == Some(id.as_str()) {
                                this.graph_habit = None;
                            }
                            let id = id.clone();
                            this.store.update(cx, |s, cx| s.delete_habit(&id, cx));
                        },
                    ))),
            );
        Some(overlay(window, dialog).into_any_element())
    }

    /// Restart / Skip for habits that ended below 100%, one at a time.
    fn render_unfinished(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.modal.is_some() || self.confirm_delete.is_some() {
            return None;
        }
        let (h, ticks, pending) = {
            let s = self.store.read(cx);
            let pending: Vec<Habit> =
                s.unfinished_habits().into_iter().filter(|h| !self.snoozed.contains(&h.id)).collect();
            let h = pending.first()?.clone();
            let ticks = s.ticks_of(&h.id).clone();
            (h, ticks, pending.len())
        };
        let today = today();
        let p = h.progress(&ticks);
        let missed = h.dates().filter(|d| *d < today && !ticks.contains_key(d)).count();
        let ended = match (today - h.end()).num_days() {
            0 => format!("{} ends today and can't reach 100% any more.", h.name),
            1 => format!("{} ended yesterday.", h.name),
            _ => format!("{} ended on {}.", h.name, h.end().format("%a %-d %b")),
        };
        let late = if p.late > 0 { format!(" ({} late)", p.late) } else { String::new() };

        let sq = match h.days {
            ..=31 => 14.,
            32..=70 => 9.,
            _ => 6.,
        };
        let mut strip = h_flex().flex_wrap().gap(px(if sq > 10. { 4. } else { 2. }));
        for d in h.dates() {
            let color = match habit::mark(&ticks, d) {
                Some(DayMark::OnTime) => th::ACCENT,
                Some(DayMark::Late) => th::ORANGE,
                None if d < today => th::BORDER,
                None => th::WORKSPACE,
            };
            strip = strip.child(div().size(px(sq)).bg(c(color)));
        }

        let new_end = today + ChronoDuration::days(h.days - 1);
        let restart_text = format!(
            "Start again today for {} days, until {}.{}",
            h.days,
            new_end.format("%a %-d %b"),
            if h.reminder_min.is_some() { " Same reminder." } else { "" }
        );
        let choice = |id: &'static str, icon: IconName, title: &'static str, text: String, primary: bool| {
            v_flex()
                .id(id)
                .flex_1()
                .gap(px(6.))
                .p(px(14.))
                .bg(c(th::COLUMN))
                .border_1()
                .border_color(c(if primary { th::ACCENT } else { th::WORKSPACE }))
                .cursor_pointer()
                .hover(|d| d.border_color(c(if primary { th::ACCENT_HOVER } else { th::TEXT_MUTED })))
                .child(
                    h_flex()
                        .gap_2()
                        .child(Icon::new(icon).size(px(15.)).text_color(c(if primary {
                            th::ACCENT
                        } else {
                            th::TEXT_DIM
                        })))
                        .child(div().text_sm().font_weight(FontWeight::BOLD).child(title)),
                )
                .child(div().text_xs().text_color(c(th::TEXT_DIM)).child(text))
        };
        let (id_restart, id_skip, id_later) = (h.id.clone(), h.id.clone(), h.id.clone());
        let dialog = v_flex()
            .id("habit-unfinished")
            .occlude()
            .w(px(460.))
            .p(px(24.))
            .gap_4()
            .bg(c(th::BG))
            .border_1()
            .border_color(c(th::BORDER))
            .shadow_lg()
            .child(
                v_flex()
                    .gap_1()
                    .child(div().text_size(px(20.)).font_weight(FontWeight::BOLD).child("Habit unfinished"))
                    .child(div().text_sm().text_color(c(th::TEXT_DIM)).child(format!(
                        "{ended} You ticked {} of {} days{late}.",
                        p.ticked(),
                        p.days
                    ))),
            )
            .child(
                v_flex()
                    .gap(px(10.))
                    .p_3()
                    .bg(c(th::COLUMN))
                    .child(
                        h_flex()
                            .justify_between()
                            .child(
                                v_flex()
                                    .min_w_0()
                                    .gap(px(3.))
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::BOLD)
                                            .truncate()
                                            .child(h.name.clone()),
                                    )
                                    .child(div().text_size(px(11.)).text_color(c(th::TEXT_MUTED)).child(format!(
                                        "{} days  ·  {}  ·  {missed} missed",
                                        h.days,
                                        range_label(&h)
                                    ))),
                            )
                            .child(div().text_size(px(13.)).font_weight(FontWeight::BOLD).child(format!(
                                "{}/{}  ·  {}%",
                                p.ticked(),
                                p.days,
                                p.percent()
                            ))),
                    )
                    .child(strip)
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(c(th::TEXT_MUTED))
                            .child("Late ticks count as ¾ day. Missed days can still be ticked late in the grid."),
                    ),
            )
            .child(
                h_flex()
                    .gap_3()
                    .items_stretch()
                    .child(choice("hu-restart", IconName::RotateCcw, "Restart", restart_text, true).on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            let id = id_restart.clone();
                            this.store.update(cx, |s, cx| s.restart_habit(&id, cx));
                            this.month = first_of_month(today);
                            cx.notify();
                        }),
                    ))
                    .child(
                        choice(
                            "hu-skip",
                            IconName::SkipForward,
                            "Skip",
                            "Save it as incomplete. It stays in Progress.".into(),
                            false,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            let id = id_skip.clone();
                            this.store.update(cx, |s, cx| s.skip_habit(&id, cx));
                        })),
                    ),
            )
            .child(
                h_flex()
                    .justify_between()
                    .child(div().text_xs().text_color(c(th::TEXT_MUTED)).child(format!("1 of {pending}")))
                    .child(dark_button("hu-later", "Ask me later").bg(c(th::WORKSPACE)).on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            this.snoozed.insert(id_later.clone());
                            cx.notify();
                        },
                    ))),
            );
        Some(overlay(window, dialog).into_any_element())
    }
}

impl Render for HabitsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match self.mode {
            Mode::Grid => v_flex()
                .flex_1()
                .min_h_0()
                .gap_3()
                .child(self.render_grid_toolbar(cx))
                .child(v_flex().flex_1().min_h_0().child(self.render_grid(cx)))
                .child(Self::render_legend())
                .into_any_element(),
            Mode::Progress => self.render_progress(cx),
        };
        let menu = self.render_menu(cx);
        let confirm = self.render_confirm_delete(window, cx);
        let prompt = self.render_unfinished(window, cx);
        let modal = self.modal.clone();

        v_flex()
            .id("habits-page")
            .track_focus(&self.focus)
            .size_full()
            .pt_4()
            .px_5()
            .pb(px(12.))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    this.on_escape(cx);
                }
            }))
            .child(content)
            .children(menu)
            .children(confirm)
            .children(prompt)
            .when_some(modal, |d, m| d.child(overlay(window, m)))
    }
}

impl Focusable for HabitsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::{days_in_month, range_label};
    use crate::habit::Habit;
    use chrono::NaiveDate;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn month_lengths() {
        assert_eq!(days_in_month(d(2026, 12, 1)), 31);
        assert_eq!(days_in_month(d(2026, 2, 1)), 28);
        assert_eq!(days_in_month(d(2028, 2, 1)), 29);
    }

    #[test]
    fn range_labels() {
        assert_eq!(range_label(&Habit::new("a", d(2026, 12, 1), 21)), "Dec 1 – 21");
        assert_eq!(range_label(&Habit::new("b", d(2026, 11, 20), 30)), "Nov 20 – Dec 19");
        assert_eq!(range_label(&Habit::new("c", d(2026, 12, 20), 21)), "Dec 20, 2026 – Jan 9, 2027");
    }
}

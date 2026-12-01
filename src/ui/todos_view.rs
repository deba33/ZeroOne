//! ToDo tab: Daily kanban board (To Do / In Progress / Done) for one day.

use std::rc::Rc;
use std::time::{Duration, Instant};

use chrono::{Datelike, NaiveDate};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::calendar::{Calendar, first_of_month};
use super::task_modal::{ModalEvent, TaskModal};
use super::theme::{self as th, c};
use super::{dark_button, overlay, primary_button};
use crate::model::{Subtask, TaskStatus, Todo, format_time_min, reminder_label, today};
use crate::store::{Store, store};

#[derive(Clone, Copy, PartialEq, Eq)]
enum ViewMode {
    Daily,
    Weekly,
}

#[derive(Clone)]
enum MenuTarget {
    Task(String),
    Subtask(String),
}

/// Payload carried while a card is dragged; also renders the drag preview.
#[derive(Clone)]
struct DraggedTask {
    id: String,
    title: SharedString,
    color: u32,
    /// Dragged from the Weekly view, where Alt + drop makes a copy.
    copyable: bool,
}

impl Render for DraggedTask {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        // Weekly view: holding Alt drops a copy instead of moving.
        let copying = self.copyable && window.modifiers().alt;
        h_flex()
            .w(px(300.))
            .h(px(44.))
            .bg(c(th::CARD))
            .border_1()
            .border_color(c(th::ACCENT))
            .shadow_lg()
            .opacity(0.92)
            .font_family(th::FONT)
            .child(div().w(px(3.)).h_full().bg(c(self.color)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px_3()
                    .text_sm()
                    .font_weight(FontWeight::BOLD)
                    .text_color(c(th::TEXT))
                    .truncate()
                    .child(self.title.clone()),
            )
            .when(copying, |d| {
                d.child(
                    div()
                        .mr_2()
                        .px(px(6.))
                        .py(px(2.))
                        .bg(c(th::ACCENT))
                        .text_size(px(11.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(c(th::TEXT))
                        .child("+ Copy"),
                )
            })
    }
}

pub struct TodosView {
    store: Entity<Store>,
    focus: FocusHandle,
    date: NaiveDate,
    /// Sunday of the week shown in the Weekly view.
    week_start: NaiveDate,
    mode: ViewMode,
    calendar_open: bool,
    calendar_month: NaiveDate,
    calendar_closed_at: Option<Instant>,
    modal: Option<Entity<TaskModal>>,
    subtask_input: Option<(String, Entity<InputState>)>,
    menu: Option<(MenuTarget, Point<Pixels>)>,
    go_pomodoro: Box<dyn Fn(&mut Window, &mut App)>,
    _subs: Vec<Subscription>,
    _input_subs: Vec<Subscription>,
    _modal_sub: Option<Subscription>,
}

/// Weeks run Sunday → Saturday.
fn week_start_of(d: NaiveDate) -> NaiveDate {
    d - chrono::Duration::days(d.weekday().num_days_from_sunday() as i64)
}

fn week_label(start: NaiveDate) -> String {
    let end = start + chrono::Duration::days(6);
    if start.year() != end.year() {
        format!("{} – {}", start.format("%-d %b %Y"), end.format("%-d %b %Y"))
    } else if start.month() != end.month() {
        format!("{} – {}", start.format("%-d %b"), end.format("%-d %b %Y"))
    } else {
        format!("{} – {}", start.format("%-d"), end.format("%-d %b %Y"))
    }
}

impl TodosView {
    pub fn new(go_pomodoro: Box<dyn Fn(&mut Window, &mut App)>, _: &mut Window, cx: &mut Context<Self>) -> Self {
        let store = store(cx);
        let today = today();
        Self {
            _subs: vec![cx.observe(&store, |_, _, cx| cx.notify())],
            store,
            focus: cx.focus_handle(),
            date: today,
            week_start: week_start_of(today),
            mode: ViewMode::Daily,
            calendar_open: false,
            calendar_month: first_of_month(today),
            calendar_closed_at: None,
            modal: None,
            subtask_input: None,
            menu: None,
            go_pomodoro,
            _input_subs: vec![],
            _modal_sub: None,
        }
    }

    // ---------------------------------------------------------------- actions

    /// `date` is the day a new task goes on (ignored when editing).
    fn open_modal(&mut self, existing: Option<Todo>, date: NaiveDate, window: &mut Window, cx: &mut Context<Self>) {
        let modal = cx.new(|cx| TaskModal::new(existing.as_ref(), date, window, cx));
        self._modal_sub = Some(cx.subscribe(&modal, |this, _, ev: &ModalEvent, cx| match ev {
            ModalEvent::Close => {
                this.modal = None;
                this._modal_sub = None;
                cx.notify();
            }
        }));
        self.modal = Some(modal);
        self.menu = None;
        self.calendar_open = false;
        cx.notify();
    }

    /// Show one day's Daily board (used by "Open task" in Reminders).
    pub fn show_day(&mut self, d: NaiveDate, cx: &mut Context<Self>) {
        self.mode = ViewMode::Daily;
        self.pick_date(d, cx);
    }

    fn pick_date(&mut self, d: NaiveDate, cx: &mut Context<Self>) {
        self.date = d;
        self.calendar_month = first_of_month(d);
        self.calendar_open = false;
        self.subtask_input = None;
        cx.notify();
    }

    fn toggle_calendar(&mut self, cx: &mut Context<Self>) {
        let just_closed = self.calendar_closed_at.is_some_and(|t| t.elapsed() < Duration::from_millis(250));
        if self.calendar_open || just_closed {
            self.calendar_open = false;
        } else {
            self.calendar_open = true;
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

    fn start_subtask_input(&mut self, todo_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Subtask name — Enter to add, Esc to cancel"));
        let id = todo_id.to_string();
        self._input_subs.clear();
        self._input_subs.push(cx.subscribe_in(&input, window, move |this, input, ev: &InputEvent, window, cx| {
            match ev {
                InputEvent::PressEnter { .. } => {
                    let title = input.read(cx).value().to_string();
                    if title.trim().is_empty() {
                        this.subtask_input = None;
                    } else {
                        this.store.update(cx, |s, cx| s.add_subtask(&id, &title, cx));
                        // stay open for the next one
                        input.update(cx, |i, cx| i.set_value("", window, cx));
                    }
                    cx.notify();
                }
                InputEvent::Blur => {
                    if input.read(cx).value().trim().is_empty() {
                        this.subtask_input = None;
                        cx.notify();
                    }
                }
                _ => {}
            }
        }));
        input.update(cx, |i, cx| i.focus(window, cx));
        self.subtask_input = Some((todo_id.to_string(), input));
        cx.notify();
    }

    fn on_escape(&mut self, cx: &mut Context<Self>) {
        if self.menu.take().is_some() || self.subtask_input.take().is_some() {
            cx.notify();
        } else if self.calendar_open {
            self.close_calendar(cx);
        }
    }

    // ---------------------------------------------------------------- toolbar

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let add = h_flex()
            .id("add-task")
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
            .child("Add Task")
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                let date = this.date;
                this.open_modal(None, date, window, cx)
            }));
        match self.mode {
            ViewMode::Daily => self.render_daily_nav(h_flex().gap_3().child(add), cx).into_any_element(),
            // Weekly adds tasks through each day's "+".
            ViewMode::Weekly => self.render_weekly_nav(h_flex().gap_3(), cx).into_any_element(),
        }
    }

    fn text_link(id: &'static str, label: &'static str) -> Stateful<Div> {
        div()
            .id(id)
            .text_sm()
            .text_color(c(th::TEXT_DIM))
            .cursor_pointer()
            .hover(|d| d.text_color(c(th::TEXT)))
            .child(label)
    }

    fn render_weekly_nav(&self, bar: Div, cx: &mut Context<Self>) -> impl IntoElement {
        let this_week = week_start_of(today());
        let arrow = |id: &'static str, icon: IconName, days: i64| {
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
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.week_start += chrono::Duration::days(days);
                    cx.notify();
                }))
        };
        bar.child(
            h_flex()
                .gap(px(2.))
                .child(arrow("prev-week", IconName::ChevronLeft, -7))
                .child(
                    div()
                        .h(px(36.))
                        .px_4()
                        .flex()
                        .items_center()
                        .bg(c(th::BG))
                        .text_sm()
                        .child(week_label(self.week_start)),
                )
                .child(arrow("next-week", IconName::ChevronRight, 7)),
        )
        .when(self.week_start != this_week, |d| {
            d.child(Self::text_link("this-week", "This week").on_click(cx.listener(
                move |this, _: &ClickEvent, _, cx| {
                    this.week_start = this_week;
                    cx.notify();
                },
            )))
        })
    }

    fn render_daily_nav(&self, bar: Div, cx: &mut Context<Self>) -> impl IntoElement {
        let is_today = self.date == today();
        let label = format!("{}{}", self.date.format("%a, %d %b %Y"), if is_today { "  ·  Today" } else { "" });
        bar.child(
            div()
                .relative()
                .child(
                    h_flex()
                        .id("date-picker")
                        .h(px(36.))
                        .pl(px(12.))
                        .pr(px(14.))
                        .gap(px(10.))
                        .bg(c(th::BG))
                        .hover(|d| d.bg(c(0x4A4A4A)))
                        .cursor_pointer()
                        .text_sm()
                        .child(Icon::new(IconName::Calendar).size(px(16.)))
                        .child(label)
                        .child(Icon::new(IconName::ChevronDown).size(px(14.)))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_calendar(cx))),
                )
                .when(self.calendar_open, |d| {
                    d.child(
                        div().absolute().top(px(42.)).left_0().child(deferred(
                            anchored().snap_to_window_with_margin(px(8.)).child(self.render_calendar(cx)),
                        )),
                    )
                }),
        )
        .when(!is_today, |d| {
            d.child(
                Self::text_link("back-to-today", "Back to today")
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.pick_date(today(), cx))),
            )
        })
    }

    fn render_calendar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let marked = self.store.read(cx).todos.iter().filter(|t| !t.is_done()).map(|t| t.date).collect();
        let this = cx.entity().downgrade();
        let (pick, month, close) = (this.clone(), this.clone(), this);
        Calendar {
            month: self.calendar_month,
            selected: self.date,
            marked,
            on_month: Rc::new(move |m, _, cx| {
                let _ = month.update(cx, |v, cx| {
                    v.calendar_month = m;
                    cx.notify();
                });
            }),
            on_pick: Rc::new(move |d, _, cx| {
                let _ = pick.update(cx, |v, cx| v.pick_date(d, cx));
            }),
            on_close: Rc::new(move |_, cx| {
                let _ = close.update(cx, |v, cx| v.close_calendar(cx));
            }),
        }
        .render()
    }

    // ---------------------------------------------------------------- board

    fn render_board(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut board = h_flex().flex_1().min_h_0().items_stretch().gap_4();
        for status in TaskStatus::ALL {
            board = board.child(self.render_column(status, window, cx));
        }
        board
    }

    fn render_column(&self, status: TaskStatus, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tasks = self.store.read(cx).column(self.date, status);
        let mut list = v_flex().gap(px(10.));
        if tasks.is_empty() {
            list = list.child(div().py_6().text_center().text_xs().text_color(c(th::TEXT_MUTED)).child(match status {
                TaskStatus::Todo => "No tasks. Use Add Task to plan this day.",
                TaskStatus::InProgress => "Drag a card here, or tick a subtask to start it.",
                TaskStatus::Done => "Drag finished cards here.",
            }));
        }
        for t in &tasks {
            list = list.child(self.render_card(t, window, cx));
        }

        v_flex()
            .id(SharedString::from(format!("col-{}", status.as_str())))
            .flex_1()
            .min_w_0()
            .h_full()
            .p_3()
            .gap(px(10.))
            .bg(c(th::COLUMN))
            .border_1()
            .border_color(c(th::COLUMN))
            .drag_over::<DraggedTask>(|style, _, _, _| style.border_color(c(th::ACCENT)).bg(c(0x2E2A38)))
            .on_drop(cx.listener(move |this, d: &DraggedTask, _, cx| {
                let id = d.id.clone();
                this.store.update(cx, |s, cx| s.set_status(&id, status, cx));
            }))
            .child(
                h_flex()
                    .gap_2()
                    .px_0p5()
                    .pb_1()
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(c(th::TEXT_DIM))
                            .child(status.label().to_uppercase()),
                    )
                    .child(
                        div()
                            .px(px(7.))
                            .py(px(1.))
                            .bg(c(th::WORKSPACE))
                            .text_size(px(11.))
                            .text_color(c(th::TEXT_DIM))
                            .child(tasks.len().to_string()),
                    ),
            )
            .child(
                div()
                    .id(SharedString::from(format!("col-scroll-{}", status.as_str())))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(list),
            )
    }

    fn checkbox(checked: bool) -> Div {
        div()
            .size(px(14.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .when(checked, |d| {
                d.bg(c(th::ACCENT)).child(Icon::new(IconName::Check).size(px(11.)).text_color(c(th::TEXT)))
            })
            .when(!checked, |d| d.border_1().border_color(c(th::TEXT_MUTED)))
    }

    fn render_card(&self, t: &Todo, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.store.read(cx);
        let subs: Vec<Subtask> = store.subtasks_of(&t.id).cloned().collect();
        let done = t.is_done();
        let prio = t.prio();
        let done_subs = subs.iter().filter(|s| s.done).count();
        let adding = self.subtask_input.as_ref().filter(|(id, _)| *id == t.id).map(|(_, i)| i.clone());
        let focused_on = store.pomodoro.todo_id.as_deref() == Some(t.id.as_str());

        // meta line: time · reminder · carried · pomodoros · (done) subtasks
        let mut meta = h_flex().gap(px(6.)).text_xs().text_color(c(th::TEXT_DIM)).flex_wrap();
        let mut has_meta = false;
        let icon = |name: IconName| Icon::new(name).size(px(12.)).text_color(c(th::TEXT_MUTED));
        if let Some(m) = t.time_min {
            meta = meta.child(icon(IconName::Clock)).child(format_time_min(m));
            has_meta = true;
        }
        if t.time_min.is_some() && t.reminder_offset.is_some() {
            meta = meta.child(div().w_1()).child(icon(IconName::Bell)).child(reminder_label(t.reminder_offset));
        }
        if t.date != t.origin_date {
            meta = meta
                .child(div().w_1())
                .child(icon(IconName::CalendarSync))
                .child(format!("from {}", t.origin_date.format("%d %b")));
            has_meta = true;
        }
        if t.pomodoros_done > 0 {
            meta = meta.child(div().w_1()).child(icon(IconName::Timer)).child(t.pomodoros_done.to_string());
            has_meta = true;
        }
        if done && !subs.is_empty() {
            meta = meta.child(div().w_1()).child(format!("{done_subs}/{} subtasks", subs.len()));
            has_meta = true;
        }

        let mut body = v_flex()
            .flex_1()
            .min_w_0()
            .gap_2()
            .pt_3()
            .pb(px(10.))
            .px_3()
            .child(
                h_flex()
                    .gap_2()
                    .items_start()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .when(done, |d| d.line_through())
                            .child(t.title.clone()),
                    )
                    .when(focused_on, |d| d.child(Icon::new(IconName::Timer).size(px(13.)).text_color(c(th::ACCENT))))
                    .child(div().pt(px(2.)).text_size(px(11.)).text_color(c(prio.color())).child(prio.label())),
            )
            .when(has_meta, |d| d.child(meta));

        if !done {
            // Same row style as the task modal: filled rows, × always visible.
            let mut list = v_flex().gap_1();
            for s in &subs {
                let (sid_toggle, sid_menu, sid_del) = (s.id.clone(), s.id.clone(), s.id.clone());
                list = list.child(
                    h_flex()
                        .id(SharedString::from(format!("sub-{}", s.id)))
                        .h(px(30.))
                        .pl(px(10.))
                        .pr_2()
                        .gap(px(10.))
                        .bg(c(th::COLUMN))
                        .cursor_pointer()
                        .child(Self::checkbox(s.done))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(13.))
                                .text_color(c(if s.done { th::TEXT_MUTED } else { th::TEXT_SOFT }))
                                .when(s.done, |d| d.line_through())
                                .child(s.title.clone()),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("sub-del-{}", s.id)))
                                .flex_shrink_0()
                                .size(px(18.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(c(th::TEXT_MUTED))
                                .hover(|d| d.text_color(c(th::TEXT)).bg(c(th::WORKSPACE)))
                                .child(Icon::new(IconName::X).size(px(12.)))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    cx.stop_propagation();
                                    let id = sid_del.clone();
                                    this.store.update(cx, |s, cx| s.delete_subtask(&id, cx));
                                })),
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            let id = sid_toggle.clone();
                            this.store.update(cx, |s, cx| s.toggle_subtask(&id, cx));
                        }))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.menu = Some((MenuTarget::Subtask(sid_menu.clone()), ev.position));
                                cx.notify();
                            }),
                        ),
                );
            }
            if let Some(input) = adding {
                list = list.child(
                    h_flex()
                        .h(px(30.))
                        .pl(px(10.))
                        .pr_2()
                        .gap(px(10.))
                        .bg(c(th::COLUMN))
                        .border_1()
                        .border_color(c(th::ACCENT))
                        .child(Self::checkbox(false).border_color(c(th::BORDER)))
                        .child(div().flex_1().min_w_0().child(
                            Input::new(&input).id("subtask-input").appearance(false).small().text_size(px(13.)),
                        )),
                );
            }
            body = body.when(!subs.is_empty() || self.subtask_input.as_ref().is_some_and(|(id, _)| *id == t.id), |d| {
                d.child(list)
            });

            let id_add = t.id.clone();
            body = body.child(
                h_flex()
                    .justify_between()
                    .text_xs()
                    .text_color(c(th::TEXT_MUTED))
                    .child(
                        div()
                            .id(SharedString::from(format!("add-sub-{}", t.id)))
                            .cursor_pointer()
                            .hover(|d| d.text_color(c(th::TEXT_DIM)))
                            .child("+  Add subtask")
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                cx.stop_propagation();
                                this.start_subtask_input(&id_add, window, cx);
                            })),
                    )
                    .when(!subs.is_empty(), |d| d.child(format!("{done_subs}/{}", subs.len()))),
            );
        }

        let drag =
            DraggedTask { id: t.id.clone(), title: t.title.clone().into(), color: prio.color(), copyable: false };
        let (todo_edit, id_menu) = (t.clone(), t.id.clone());
        div()
            .id(SharedString::from(format!("card-{}", t.id)))
            .flex()
            .flex_row()
            .w_full()
            .bg(c(th::CARD))
            .when(done, |d| d.opacity(0.55))
            .hover(|d| d.bg(c(0x232323)))
            .cursor(CursorStyle::OpenHand)
            .on_drag(drag, |d, _, _, cx| cx.new(|_| d.clone()))
            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                if ev.click_count() >= 2 {
                    let date = todo_edit.date;
                    this.open_modal(Some(todo_edit.clone()), date, window, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    this.menu = Some((MenuTarget::Task(id_menu.clone()), ev.position));
                    cx.notify();
                }),
            )
            .child(div().w(px(3.)).flex_shrink_0().bg(c(prio.color())))
            .child(body)
    }

    // ---------------------------------------------------------------- overlays

    fn render_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (target, pos) = self.menu.clone()?;
        let item = |id: &'static str, icon: IconName, label: &'static str, danger: bool| {
            h_flex()
                .id(id)
                .h(px(32.))
                .px_3()
                .gap(px(10.))
                .text_sm()
                .cursor_pointer()
                .text_color(c(if danger { 0xE5302A } else { th::TEXT }))
                .hover(|d| d.bg(c(th::WORKSPACE)))
                .child(Icon::new(icon).size(px(14.)))
                .child(label)
        };
        let mut menu = v_flex()
            .id("context-menu")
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
            }));

        match target {
            MenuTarget::Task(id) => {
                let todo = self.store.read(cx).todo(&id).cloned()?;
                let (id_focus, id_del) = (id.clone(), id.clone());
                menu = menu
                    .child(item("m-edit", IconName::Pencil, "Edit", false).on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| {
                            this.open_modal(Some(todo.clone()), todo.date, window, cx)
                        },
                    )))
                    .child(item("m-focus", IconName::Timer, "Start Pomodoro", false).on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| {
                            this.menu = None;
                            let id = id_focus.clone();
                            this.store.update(cx, |s, cx| s.focus_on(Some(id), cx));
                            (this.go_pomodoro)(window, cx);
                        },
                    )))
                    .child(div().h(px(1.)).my_1().bg(c(th::WORKSPACE)))
                    .child(item("m-delete", IconName::Trash, "Delete task", true).on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            this.menu = None;
                            let id = id_del.clone();
                            this.store.update(cx, |s, cx| s.delete_task(&id, cx));
                        },
                    )));
            }
            MenuTarget::Subtask(id) => {
                menu = menu.child(item("m-sub-delete", IconName::Trash, "Delete subtask", true).on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        this.menu = None;
                        let id = id.clone();
                        this.store.update(cx, |s, cx| s.delete_subtask(&id, cx));
                    },
                )));
            }
        }

        Some(
            deferred(anchored().position(pos).snap_to_window_with_margin(px(8.)).child(menu))
                .with_priority(3)
                .into_any_element(),
        )
    }

    fn render_carry_over(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.modal.is_some() {
            return None;
        }
        let tasks: Vec<(String, NaiveDate)> =
            self.store.read(cx).carry_over_candidates().iter().map(|t| (t.title.clone(), t.date)).collect();
        if tasks.is_empty() {
            return None;
        }
        let n = tasks.len();
        let mut list = v_flex().gap_1();
        for (title, date) in tasks.iter().take(6) {
            list = list.child(
                h_flex()
                    .gap_3()
                    .text_sm()
                    .child(div().w(px(56.)).text_color(c(th::TEXT_MUTED)).child(date.format("%d %b").to_string()))
                    .child(div().flex_1().truncate().child(title.clone())),
            );
        }
        if n > 6 {
            list = list.child(div().text_xs().text_color(c(th::TEXT_MUTED)).child(format!("…and {} more", n - 6)));
        }
        let dialog = v_flex()
            .id("carry-over")
            .occlude()
            .w(px(460.))
            .p(px(24.))
            .gap_4()
            .bg(c(th::BG))
            .border_1()
            .border_color(c(th::BORDER))
            .shadow_lg()
            .child(div().text_size(px(20.)).font_weight(FontWeight::BOLD).child("Unfinished tasks"))
            .child(div().text_sm().text_color(c(th::TEXT_DIM)).child(format!(
                "You have {n} unfinished task{} from earlier days. Carry {} over to today?",
                if n == 1 { "" } else { "s" },
                if n == 1 { "it" } else { "them" }
            )))
            .child(list)
            .child(
                h_flex()
                    .gap_2()
                    .justify_end()
                    .child(dark_button("carry-no", "No, keep on old dates").bg(c(th::WORKSPACE)).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| this.store.update(cx, |s, cx| s.resolve_carry_over(false, cx)),
                    )))
                    .child(primary_button("carry-yes", "Yes, carry over").on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| {
                            this.store.update(cx, |s, cx| s.resolve_carry_over(true, cx));
                            this.date = today();
                            cx.notify();
                        },
                    ))),
            );
        Some(overlay(window, dialog).into_any_element())
    }

    fn render_view_toggle(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let seg = |id: &'static str, label: &'static str, mode: ViewMode| {
            let active = self.mode == mode;
            div()
                .id(id)
                .w(px(56.))
                .h(px(24.))
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .cursor_pointer()
                .bg(c(if active { th::ACCENT } else { th::BG }))
                .text_color(c(if active { th::TEXT } else { th::TEXT_DIM }))
                .when(!active, |d| d.hover(|d| d.text_color(c(th::TEXT))))
                .child(label)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if mode == ViewMode::Weekly && this.mode != mode {
                        this.week_start = week_start_of(this.date);
                    }
                    this.mode = mode;
                    this.calendar_open = false;
                    this.subtask_input = None;
                    cx.notify();
                }))
        };
        h_flex().child(seg("view-daily", "Daily", ViewMode::Daily)).child(seg(
            "view-weekly",
            "Weekly",
            ViewMode::Weekly,
        ))
    }

    // ---------------------------------------------------------------- weekly

    fn render_week(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut board = h_flex().flex_1().min_h_0().items_stretch().gap_2();
        for i in 0..7 {
            let day = self.week_start + chrono::Duration::days(i);
            board = board.child(self.render_day_column(day, cx));
        }
        board
    }

    fn render_day_column(&self, day: NaiveDate, cx: &mut Context<Self>) -> impl IntoElement {
        let tasks = self.store.read(cx).day_tasks(day);
        let is_today = day == today();
        let key = day.format("%Y%m%d").to_string();

        let mut list = v_flex().gap_2();
        if tasks.is_empty() {
            list = list.child(div().px_0p5().text_size(px(11.)).text_color(c(th::BORDER)).child("No tasks"));
        }
        for t in &tasks {
            list = list.child(self.render_week_card(t, cx));
        }

        let header = h_flex()
            .gap(px(6.))
            .px_0p5()
            .pb_1()
            .child(
                // weekday + date: opens that day in the Daily view
                h_flex()
                    .id(SharedString::from(format!("day-head-{key}")))
                    .flex_1()
                    .gap(px(6.))
                    .cursor_pointer()
                    .text_color(c(if is_today { th::ACCENT } else { th::TEXT }))
                    .hover(|d| d.opacity(0.8))
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(c(if is_today { th::ACCENT } else { th::TEXT_DIM }))
                            .child(day.format("%a").to_string().to_uppercase()),
                    )
                    .child(div().text_base().font_weight(FontWeight::BOLD).child(day.day().to_string()))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.mode = ViewMode::Daily;
                        this.pick_date(day, cx);
                    })),
            )
            .when(!tasks.is_empty(), |d| {
                d.child(
                    div()
                        .px(px(6.))
                        .py(px(1.))
                        .bg(c(th::WORKSPACE))
                        .text_size(px(10.))
                        .text_color(c(th::TEXT_DIM))
                        .child(tasks.len().to_string()),
                )
            })
            .child(
                div()
                    .id(SharedString::from(format!("day-add-{key}")))
                    .p(px(2.))
                    .cursor_pointer()
                    .text_color(c(th::TEXT_DIM))
                    .hover(|d| d.text_color(c(th::TEXT)).bg(c(th::WORKSPACE)))
                    .child(Icon::new(IconName::Plus).size(px(13.)))
                    .on_click(
                        cx.listener(move |this, _: &ClickEvent, window, cx| this.open_modal(None, day, window, cx)),
                    ),
            );

        v_flex()
            .id(SharedString::from(format!("day-{key}")))
            .flex_1()
            .min_w_0()
            .h_full()
            .p_2()
            .gap_2()
            .bg(c(th::COLUMN))
            .border_1()
            .border_color(c(if is_today { th::ACCENT } else { th::COLUMN }))
            .drag_over::<DraggedTask>(|style, _, _, _| style.border_color(c(th::ACCENT)).bg(c(0x2E2A38)))
            .on_drop(cx.listener(move |this, d: &DraggedTask, window, cx| {
                let id = d.id.clone();
                if window.modifiers().alt {
                    this.store.update(cx, |s, cx| s.duplicate_task(&id, day, cx));
                } else {
                    this.store.update(cx, |s, cx| s.reschedule(&id, day, cx));
                }
            }))
            .child(header)
            .child(
                div()
                    .id(SharedString::from(format!("day-scroll-{key}")))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(list),
            )
    }

    fn render_week_card(&self, t: &Todo, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.store.read(cx);
        let prio = t.prio();
        let done = t.is_done();
        let in_progress = t.status == TaskStatus::InProgress;
        let (total, checked) = store.subtasks_of(&t.id).fold((0, 0), |(n, k), s| (n + 1, k + usize::from(s.done)));

        let mut parts: Vec<String> = vec![];
        if let Some(m) = t.time_min {
            parts.push(format_time_min(m));
        }
        if total > 0 {
            parts.push(format!("{checked}/{total}"));
        }
        if parts.is_empty() && in_progress {
            parts.push("In progress".into());
        }
        let meta = parts.join("  ·  ");

        let drag = DraggedTask { id: t.id.clone(), title: t.title.clone().into(), color: prio.color(), copyable: true };
        let (todo_edit, id_menu) = (t.clone(), t.id.clone());
        div()
            .id(SharedString::from(format!("wcard-{}", t.id)))
            .flex()
            .flex_row()
            .w_full()
            .bg(c(th::CARD))
            .when(done, |d| d.opacity(0.55))
            .hover(|d| d.bg(c(0x232323)))
            .cursor(CursorStyle::OpenHand)
            .on_drag(drag, |d, _, _, cx| cx.new(|_| d.clone()))
            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                if ev.click_count() >= 2 {
                    let date = todo_edit.date;
                    this.open_modal(Some(todo_edit.clone()), date, window, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    this.menu = Some((MenuTarget::Task(id_menu.clone()), ev.position));
                    cx.notify();
                }),
            )
            .child(div().w(px(3.)).flex_shrink_0().bg(c(prio.color())))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .p_2()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .when(done, |d| d.line_through())
                            .child(t.title.clone()),
                    )
                    .when(!meta.is_empty(), |d| {
                        d.child(
                            h_flex()
                                .gap(px(5.))
                                .text_size(px(11.))
                                .text_color(c(th::TEXT_DIM))
                                .when(in_progress, |d| d.child(div().size(px(6.)).rounded_full().bg(c(th::ACCENT))))
                                .child(meta),
                        )
                    }),
            )
    }
}

impl Render for TodosView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match self.mode {
            ViewMode::Daily => self.render_board(window, cx).into_any_element(),
            ViewMode::Weekly => self.render_week(cx).into_any_element(),
        };
        let modal = self.modal.clone();
        let menu = self.render_menu(cx);
        let carry = self.render_carry_over(window, cx);

        v_flex()
            .id("todos-page")
            .track_focus(&self.focus)
            .size_full()
            .pt_4()
            .px_5()
            .pb(px(10.))
            .gap_4()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    this.on_escape(cx);
                }
            }))
            .child(self.render_toolbar(cx))
            .child(content)
            .child(self.render_view_toggle(cx))
            .children(menu)
            .children(carry)
            .when_some(modal, |d, m| d.child(overlay(window, m)))
    }
}

impl Focusable for TodosView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::{week_label, week_start_of};
    use chrono::NaiveDate;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn weeks_start_on_sunday() {
        assert_eq!(week_start_of(d(2026, 11, 29)), d(2026, 11, 29)); // Sunday
        assert_eq!(week_start_of(d(2026, 12, 2)), d(2026, 11, 29)); // Wednesday
        assert_eq!(week_start_of(d(2026, 12, 5)), d(2026, 11, 29)); // Saturday
    }

    #[test]
    fn week_labels() {
        assert_eq!(week_label(d(2026, 11, 29)), "29 Nov – 5 Dec 2026");
        assert_eq!(week_label(d(2026, 11, 1)), "1 – 7 Nov 2026");
        assert_eq!(week_label(d(2026, 12, 27)), "27 Dec 2026 – 2 Jan 2027");
    }
}

//! Add / Edit Task modal: name, time (optional), reminder (optional, relative
//! to the time), priority.

use std::time::{Duration, Instant};

use chrono::NaiveDate;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::theme::{self as th, c};
use super::{dark_button, primary_button};
use crate::model::{
    Priority, REMINDER_OFFSETS, Todo, format_time_min, is_partial_time, parse_time_min, reminder_label,
};
use crate::store::{SubtaskDraft, TaskInput, store};

/// A subtask row inside the modal; edits stay here until Save.
struct SubRow {
    id: Option<String>,
    input: Entity<InputState>,
    done: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Dropdown {
    Reminder,
    Priority,
}

pub enum ModalEvent {
    Close,
}
impl EventEmitter<ModalEvent> for TaskModal {}

pub struct TaskModal {
    editing: Option<String>,
    date: NaiveDate,
    title: Entity<InputState>,
    time: Entity<InputState>,
    priority: Priority,
    reminder: Option<i64>,
    open: Option<Dropdown>,
    last_closed: Option<(Dropdown, Instant)>,
    error: Option<SharedString>,
    focus: FocusHandle,
    sub_rows: Vec<SubRow>,
    new_sub: Entity<InputState>,
    _subs: Vec<Subscription>,
}

impl TaskModal {
    pub fn new(existing: Option<&Todo>, date: NaiveDate, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let title_text = existing.map(|t| t.title.clone()).unwrap_or_default();
        let time_text = existing.and_then(|t| t.time_min).map(format_time_min).unwrap_or_default();
        let title = cx.new(|cx| {
            InputState::new(window, cx).placeholder("What needs to be done?").default_value(title_text)
        });
        let time = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("HH:MM")
                .default_value(time_text)
                // only keystrokes that can still form a 24-hour time
                .validate(|s, _| is_partial_time(s))
        });
        title.update(cx, |i, cx| i.focus(window, cx));

        let existing_subs: Vec<(String, String, bool)> = existing
            .map(|t| {
                store(cx).read(cx).subtasks_of(&t.id).map(|s| (s.id.clone(), s.title.clone(), s.done)).collect()
            })
            .unwrap_or_default();
        let sub_rows = existing_subs
            .into_iter()
            .map(|(id, text, done)| SubRow {
                id: Some(id),
                input: cx.new(|cx| InputState::new(window, cx).default_value(text)),
                done,
            })
            .collect();
        let new_sub = cx.new(|cx| InputState::new(window, cx).placeholder("Add a subtask — Enter to add"));

        let subs = vec![
            cx.subscribe_in(&new_sub, window, |this, input, ev: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = ev {
                    let text = input.read(cx).value().trim().to_string();
                    if !text.is_empty() {
                        let row_input = cx.new(|cx| InputState::new(window, cx).default_value(text));
                        this.sub_rows.push(SubRow { id: None, input: row_input, done: false });
                        input.update(cx, |i, cx| i.set_value("", window, cx));
                        cx.notify();
                    }
                }
            }),
            cx.subscribe_in(&title, window, |this, _, ev: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = ev {
                    this.save(window, cx);
                }
            }),
            cx.subscribe_in(&time, window, |this, input, ev: &InputEvent, window, cx| match ev {
                InputEvent::PressEnter { .. } => this.save(window, cx),
                InputEvent::Change => {
                    this.error = None;
                    cx.notify();
                }
                // tidy "930" / "9:30" to "09:30" when leaving the field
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
        Self {
            editing: existing.map(|t| t.id.clone()),
            date: existing.map(|t| t.date).unwrap_or(date),
            title,
            time,
            priority: existing.map(|t| t.prio()).unwrap_or(Priority::Medium),
            reminder: existing.and_then(|t| t.reminder_offset),
            open: None,
            last_closed: None,
            error: None,
            focus: cx.focus_handle(),
            sub_rows,
            new_sub,
            _subs: subs,
        }
    }

    /// Rows as they should be saved, including text typed in the add box but
    /// not yet confirmed with Enter.
    fn subtask_drafts(&self, cx: &App) -> Vec<SubtaskDraft> {
        let mut drafts: Vec<SubtaskDraft> = self
            .sub_rows
            .iter()
            .map(|r| SubtaskDraft { id: r.id.clone(), title: r.input.read(cx).value().to_string(), done: r.done })
            .collect();
        let pending = self.new_sub.read(cx).value().trim().to_string();
        if !pending.is_empty() {
            drafts.push(SubtaskDraft { id: None, title: pending, done: false });
        }
        drafts
    }

    fn render_subtasks(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let total = self.sub_rows.len();
        let done = self.sub_rows.iter().filter(|r| r.done).count();

        let mut list = v_flex().gap_1();
        for (i, row) in self.sub_rows.iter().enumerate() {
            let focused = row.input.read(cx).focus_handle(cx).is_focused(window);
            list = list.child(
                h_flex()
                    .relative()
                    .h(px(34.))
                    .pl(px(10.))
                    .pr(px(34.)) // room for the pinned × below
                    .gap(px(10.))
                    .bg(c(th::COLUMN))
                    .border_1()
                    .border_color(c(if focused { th::ACCENT } else { th::COLUMN }))
                    .child(
                        div()
                            .id(SharedString::from(format!("sub-check-{i}")))
                            .size(px(14.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .when(row.done, |d| {
                                d.bg(c(th::ACCENT)).child(Icon::new(IconName::Check).size(px(11.)))
                            })
                            .when(!row.done, |d| d.border_1().border_color(c(th::TEXT_MUTED)))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if let Some(r) = this.sub_rows.get_mut(i) {
                                    r.done = !r.done;
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&row.input)
                                .id(SharedString::from(format!("sub-input-{i}")))
                                .appearance(false)
                                .text_size(px(13.))
                                .text_color(c(if row.done { th::TEXT_MUTED } else { th::TEXT })),
                        ),
                    )
                    .child(
                        // Pinned to the right edge so the input can never push it out.
                        div()
                            .id(SharedString::from(format!("sub-remove-{i}")))
                            .absolute()
                            .right(px(8.))
                            .top(px(7.))
                            .size(px(20.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .text_color(c(th::TEXT_MUTED))
                            .hover(|d| d.text_color(c(th::TEXT)).bg(c(th::WORKSPACE)))
                            .child(Icon::new(IconName::X).size(px(13.)))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if i < this.sub_rows.len() {
                                    this.sub_rows.remove(i);
                                    cx.notify();
                                }
                            })),
                    ),
            );
        }

        v_flex()
            .gap_1p5()
            .child(
                h_flex()
                    .justify_between()
                    .child(Self::field_label("Subtasks"))
                    .when(total > 0, |d| {
                        d.child(div().text_xs().text_color(c(th::TEXT_MUTED)).child(format!("{done}/{total} done")))
                    }),
            )
            .child(div().id("sub-scroll").max_h(px(190.)).overflow_y_scroll().child(list))
            .child(
                Input::new(&self.new_sub)
                    .id("sub-new")
                    .prefix(Icon::new(IconName::Plus).size(px(13.)).text_color(c(th::TEXT_MUTED))),
            )
    }

    /// `Ok(None)` = no time entered, `Err` = something typed that isn't a time.
    fn parsed_time(&self, cx: &App) -> Result<Option<i64>, ()> {
        let raw = self.time.read(cx).value();
        if raw.trim().is_empty() {
            return Ok(None);
        }
        parse_time_min(&raw).map(Some).ok_or(())
    }

    fn save(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let title = self.title.read(cx).value().trim().to_string();
        if title.is_empty() {
            self.error = Some("Give the task a name".into());
            cx.notify();
            return;
        }
        let Ok(time_min) = self.parsed_time(cx) else {
            self.error = Some("Time should look like 09:30 (24-hour), or leave it empty".into());
            cx.notify();
            return;
        };
        let input = TaskInput {
            title,
            priority: self.priority,
            date: self.date,
            time_min,
            reminder_offset: time_min.and(self.reminder),
        };
        let drafts = self.subtask_drafts(cx);
        let store = store(cx);
        let id = match self.editing.clone() {
            Some(id) => {
                store.update(cx, |s, cx| s.edit_task(&id, input, cx));
                Some(id)
            }
            None => store.update(cx, |s, cx| s.add_task(input, cx)),
        };
        if let Some(id) = id {
            store.update(cx, |s, cx| s.save_subtasks(&id, drafts, cx));
        }
        cx.emit(ModalEvent::Close);
    }

    fn toggle(&mut self, which: Dropdown, cx: &mut Context<Self>) {
        // The outside-click that just closed this list must not reopen it.
        let just_closed = self
            .last_closed
            .is_some_and(|(d, at)| d == which && at.elapsed() < Duration::from_millis(250));
        self.open = if self.open == Some(which) || just_closed { None } else { Some(which) };
        cx.notify();
    }

    fn close_dropdown(&mut self, cx: &mut Context<Self>) {
        if let Some(d) = self.open.take() {
            self.last_closed = Some((d, Instant::now()));
            cx.notify();
        }
    }

    fn field_label(text: &str) -> Div {
        div().text_xs().text_color(c(th::TEXT_DIM)).child(text.to_string())
    }

    fn select_box(id: &'static str, enabled: bool) -> Stateful<Div> {
        h_flex()
            .id(id)
            .h(px(40.))
            .px_3()
            .gap_2()
            .bg(c(th::COLUMN))
            .border_1()
            .border_color(c(th::BORDER))
            .when(enabled, |d| d.cursor_pointer().hover(|d| d.border_color(c(th::TEXT_MUTED))))
            .when(!enabled, |d| d.opacity(0.5))
    }

    fn dropdown_list(&self, width: Pixels, rows: Vec<AnyElement>, cx: &mut Context<Self>) -> impl IntoElement {
        // Priority above the modal's own overlay layer (2), or the list is drawn behind it.
        div().absolute().top(px(44.)).left_0().child(deferred(
            anchored().snap_to_window_with_margin(px(8.)).child(
                v_flex()
                    .id("dropdown-list")
                    .occlude()
                    .w(width)
                    .p_1()
                    .bg(c(th::BG))
                    .border_1()
                    .border_color(c(th::BORDER))
                    .shadow_lg()
                    .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_dropdown(cx)))
                    .children(rows),
            ),
        )
        .with_priority(5))
    }

    fn option_row(id: SharedString, selected: bool) -> Stateful<Div> {
        h_flex()
            .id(id)
            .h(px(34.))
            .px(px(10.))
            .gap(px(10.))
            .text_sm()
            .cursor_pointer()
            .when(selected, |d| d.bg(c(th::WORKSPACE)))
            .hover(|d| d.bg(c(th::WORKSPACE)))
    }

    fn render_reminder(&self, has_time: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let value = if has_time { self.reminder } else { None };
        let mut field = div().relative().child(
            Self::select_box("reminder-select", has_time)
                .child(Icon::new(IconName::Bell).size(px(15.)).text_color(c(th::TEXT_DIM)))
                .child(
                    div()
                        .flex_1()
                        .text_sm()
                        .text_color(c(if value.is_some() { th::TEXT } else { th::TEXT_MUTED }))
                        .child(if has_time { reminder_label(value) } else { "Set a time first".into() }),
                )
                .child(Icon::new(IconName::ChevronDown).size(px(15.)).text_color(c(th::TEXT_DIM)))
                .when(has_time, |d| {
                    d.on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle(Dropdown::Reminder, cx)))
                }),
        );
        if self.open == Some(Dropdown::Reminder) && has_time {
            let options = std::iter::once(None).chain(REMINDER_OFFSETS.iter().map(|m| Some(*m)));
            let rows = options
                .enumerate()
                .map(|(i, opt)| {
                    Self::option_row(SharedString::from(format!("rem-opt-{i}")), opt == self.reminder)
                        .child(div().flex_1().child(reminder_label(opt)))
                        .when(opt == self.reminder, |d| d.child(Icon::new(IconName::Check).size(px(14.))))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.reminder = opt;
                            this.close_dropdown(cx);
                        }))
                        .into_any_element()
                })
                .collect();
            field = field.child(self.dropdown_list(px(199.), rows, cx));
        }
        field
    }

    fn render_priority(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.priority;
        let mut field = div().relative().child(
            Self::select_box("priority-select", true)
                .gap(px(10.))
                .child(div().size(px(10.)).rounded_full().bg(c(p.color())))
                .child(div().flex_1().text_sm().child(p.label()))
                .child(Icon::new(IconName::ChevronDown).size(px(15.)).text_color(c(th::TEXT_DIM)))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle(Dropdown::Priority, cx))),
        );
        if self.open == Some(Dropdown::Priority) {
            let rows = Priority::ALL
                .into_iter()
                .map(|opt| {
                    Self::option_row(SharedString::from(format!("prio-opt-{}", opt as i64)), opt == p)
                        .child(div().size(px(10.)).rounded_full().bg(c(opt.color())))
                        .child(div().flex_1().child(opt.label()))
                        .when(opt == p, |d| d.child(Icon::new(IconName::Check).size(px(14.))))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.priority = opt;
                            this.close_dropdown(cx);
                        }))
                        .into_any_element()
                })
                .collect();
            field = field.child(self.dropdown_list(px(410.), rows, cx));
        }
        field
    }
}

impl Render for TaskModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let has_time = matches!(self.parsed_time(cx), Ok(Some(_)));
        let heading = if self.editing.is_some() { "Edit Task" } else { "Add Task" };
        let save_label = if self.editing.is_some() { "Save" } else { "Add Task" };

        v_flex()
            .id("task-modal")
            .track_focus(&self.focus)
            .occlude()
            .w(px(460.))
            .p(px(24.))
            .gap(px(18.))
            .bg(c(th::BG))
            .border_1()
            .border_color(c(th::BORDER))
            .shadow_lg()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    if this.open.is_some() {
                        this.close_dropdown(cx);
                    } else {
                        cx.emit(ModalEvent::Close);
                    }
                }
            }))
            .child(
                h_flex()
                    .justify_between()
                    .child(div().text_size(px(20.)).font_weight(FontWeight::BOLD).child(heading))
                    .child(
                        div()
                            .id("modal-close")
                            .cursor_pointer()
                            .text_color(c(th::TEXT_DIM))
                            .hover(|d| d.text_color(c(th::TEXT)))
                            .child(Icon::new(IconName::X).size(px(18.)))
                            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(ModalEvent::Close))),
                    ),
            )
            .child(
                v_flex()
                    .gap_1p5()
                    .child(Self::field_label("Task name"))
                    .child(Input::new(&self.title).id("task-title")),
            )
            .child(
                h_flex()
                    .gap_3()
                    .items_start()
                    .child(
                        v_flex()
                            .flex_1()
                            .gap_1p5()
                            .child(Self::field_label("Time  (optional)"))
                            .child(
                                Input::new(&self.time)
                                    .id("task-time")
                                    .h(px(40.)) // same height as the Reminder dropdown
                                    .prefix(Icon::new(IconName::Clock).size(px(15.)).text_color(c(th::TEXT_DIM))),
                            ),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .gap_1p5()
                            .child(Self::field_label("Reminder  (optional)"))
                            .child(self.render_reminder(has_time, cx)),
                    ),
            )
            .child(v_flex().gap_1p5().child(Self::field_label("Priority")).child(self.render_priority(cx)))
            .child(self.render_subtasks(window, cx))
            .child(
                h_flex()
                    .gap_2()
                    .pt_1()
                    .child(div().flex_1().when_some(self.error.clone(), |d, e| {
                        d.text_xs().text_color(c(0xE5302A)).child(e)
                    }))
                    .child(
                        dark_button("modal-cancel", "Cancel")
                            .bg(c(th::WORKSPACE))
                            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(ModalEvent::Close))),
                    )
                    .child(
                        primary_button("modal-save", save_label)
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.save(window, cx))),
                    ),
            )
    }
}

impl Focusable for TaskModal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

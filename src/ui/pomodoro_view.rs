//! Pomodoro tab: phase switcher + big timer + "Working on" (left) and a Today
//! panel with stats, the session log and the timer settings (right).

use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::theme::{self as th, c};
use crate::model::{PomodoroKind, PomodoroSession, Settings, TaskStatus, Todo, format_time_min, to_local, today};
use crate::pomodoro::{TimerStatus, format_mmss};
use crate::store::{Store, store};

const BREAK_GREEN: u32 = 0x3FA34D;
const LONG_BREAK_BLUE: u32 = 0x3B82C4;

fn kind_color(kind: PomodoroKind) -> u32 {
    match kind {
        PomodoroKind::Focus => th::ACCENT,
        PomodoroKind::ShortBreak => BREAK_GREEN,
        PomodoroKind::LongBreak => LONG_BREAK_BLUE,
    }
}

fn duration_label(mins: i64) -> String {
    match (mins / 60, mins % 60) {
        (0, m) => format!("{m} m"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} m"),
    }
}

pub struct PomodoroView {
    store: Entity<Store>,
    focus: FocusHandle,
    picker_open: bool,
    picker_closed_at: Option<Instant>,
    _sub: Subscription,
}

impl PomodoroView {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        let store = store(cx);
        Self {
            _sub: cx.observe(&store, |_, _, cx| cx.notify()),
            store,
            focus: cx.focus_handle(),
            picker_open: false,
            picker_closed_at: None,
        }
    }

    fn toggle_picker(&mut self, cx: &mut Context<Self>) {
        let just_closed = self.picker_closed_at.is_some_and(|t| t.elapsed() < Duration::from_millis(250));
        self.picker_open = !(self.picker_open || just_closed);
        cx.notify();
    }

    fn close_picker(&mut self, cx: &mut Context<Self>) {
        if self.picker_open {
            self.picker_open = false;
            self.picker_closed_at = Some(Instant::now());
            cx.notify();
        }
    }

    // ---------------------------------------------------------------- left

    fn render_phase_switcher(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.store.read(cx);
        let current = s.pomodoro.kind;
        let st = &s.settings;
        let phases = [
            (PomodoroKind::Focus, "Focus", st.focus_minutes),
            (PomodoroKind::ShortBreak, "Short break", st.short_break_minutes),
            (PomodoroKind::LongBreak, "Long break", st.long_break_minutes),
        ];
        let mut seg = h_flex().gap(px(2.));
        for (kind, label, mins) in phases {
            let on = kind == current;
            seg = seg.child(
                h_flex()
                    .id(label)
                    .h(px(36.))
                    .px_4()
                    .gap_2()
                    .cursor_pointer()
                    .text_sm()
                    .bg(c(if on { th::ACCENT } else { th::BG }))
                    .text_color(c(if on { th::TEXT } else { th::TEXT_DIM }))
                    .when(on, |d| d.font_weight(FontWeight::BOLD))
                    .when(!on, |d| d.hover(|d| d.text_color(c(th::TEXT))))
                    .child(label)
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::NORMAL)
                            .text_color(c(if on { 0xD9CCFC } else { th::TEXT_MUTED }))
                            .child(mins.to_string()),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.store.update(cx, |s, cx| s.switch_phase(kind, cx));
                    })),
            );
        }

        let every = st.long_break_every.max(1);
        let done = s.pomodoro.focus_done_in_cycle % every;
        let status = match current {
            PomodoroKind::Focus => format!("Session {} of {every}  ·  long break after {every}", done + 1),
            PomodoroKind::ShortBreak => format!("Break after session {done} of {every}"),
            PomodoroKind::LongBreak => "Long break  ·  new cycle next".to_string(),
        };
        h_flex()
            .justify_between()
            .child(seg)
            .child(div().text_size(px(13.)).text_color(c(th::TEXT_MUTED)).child(status))
    }

    fn render_timer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.store.read(cx);
        let p = &s.pomodoro;
        let now = Instant::now();
        let color = kind_color(p.kind);
        let every = s.settings.long_break_every.max(1);
        let done = p.focus_done_in_cycle % every;
        let status = p.status;

        let mut cycle = h_flex().gap_2();
        for i in 0..every {
            let filled = i < done;
            let current = i == done && p.kind == PomodoroKind::Focus;
            cycle =
                cycle.child(div().size(px(10.)).when(filled, |d| d.bg(c(th::ACCENT))).when(!filled, |d| {
                    d.border(px(1.5)).border_color(c(if current { th::ACCENT } else { th::BORDER }))
                }));
        }

        let square_btn = |id: &'static str, icon: IconName, tip_muted: bool| {
            div()
                .id(id)
                .size(px(48.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .bg(c(th::BG))
                .text_color(c(if tip_muted { th::TEXT_DIM } else { th::TEXT }))
                .hover(|d| d.bg(c(0x4A4A4A)).text_color(c(th::TEXT)))
                .child(Icon::new(icon).size(px(18.)))
        };
        let (main_icon, main_label) = match status {
            TimerStatus::Running => (IconName::Pause, "Pause"),
            TimerStatus::Paused => (IconName::Play, "Resume"),
            TimerStatus::Idle => (IconName::Play, "Start"),
        };

        v_flex()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .gap_4()
            .bg(c(th::COLUMN))
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(c(color))
                    .child(p.kind.label().to_uppercase()),
            )
            .child(
                div()
                    .text_size(px(120.))
                    .line_height(px(120.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(c(if status == TimerStatus::Paused { th::TEXT_DIM } else { th::TEXT }))
                    .child(format_mmss(p.remaining(now))),
            )
            .child(
                div()
                    .w(px(520.))
                    .h(px(4.))
                    .bg(c(th::WORKSPACE))
                    .child(div().h_full().w(px(520. * p.progress(now).clamp(0., 1.))).bg(c(color))),
            )
            .child(cycle)
            .child(
                h_flex()
                    .pt_2()
                    .gap(px(10.))
                    .child(square_btn("pomo-reset", IconName::RotateCcw, true).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| this.store.update(cx, |s, cx| s.reset_timer(cx))),
                    ))
                    .child(
                        h_flex()
                            .id("pomo-toggle")
                            .w(px(180.))
                            .h(px(48.))
                            .gap(px(10.))
                            .justify_center()
                            .cursor_pointer()
                            .bg(c(th::ACCENT))
                            .hover(|d| d.bg(c(th::ACCENT_HOVER)))
                            .text_base()
                            .font_weight(FontWeight::BOLD)
                            .child(Icon::new(main_icon).size(px(16.)))
                            .child(main_label)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.store.update(cx, |s, cx| s.toggle_timer(cx))
                            })),
                    )
                    .child(square_btn("pomo-skip", IconName::SkipForward, true).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| this.store.update(cx, |s, cx| s.skip_phase(cx))),
                    )),
            )
    }

    fn render_working_on(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.store.read(cx);
        let linked: Option<Todo> = s.pomodoro.todo_id.as_deref().and_then(|id| s.todo(id)).cloned();
        let subtasks = linked.as_ref().map(|t| {
            let (n, k) = s.subtasks_of(&t.id).fold((0, 0), |(n, k), st| (n + 1, k + usize::from(st.done)));
            (k, n)
        });

        let change_btn = h_flex()
            .id("pomo-change")
            .h(px(30.))
            .pl_3()
            .pr(px(10.))
            .gap_2()
            .cursor_pointer()
            .bg(c(th::WORKSPACE))
            .hover(|d| d.bg(c(0x4A4A4A)))
            .text_xs()
            .text_color(c(th::TEXT_SOFT))
            .child(if linked.is_some() { "Change" } else { "Pick a task" })
            .child(Icon::new(IconName::ChevronDown).size(px(12.)))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_picker(cx)));

        let row = match &linked {
            Some(t) => {
                let prio = t.prio();
                let mut meta = vec![prio.label().to_string()];
                if let Some(m) = t.time_min {
                    meta.push(format_time_min(m));
                }
                if let Some((k, n)) = subtasks.filter(|(_, n)| *n > 0) {
                    meta.push(format!("{k}/{n} subtasks"));
                }
                h_flex()
                    .h(px(56.))
                    .bg(c(th::CARD))
                    .child(div().w(px(3.)).h_full().bg(c(prio.color())))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .px(px(14.))
                            .gap_1()
                            .child(div().text_sm().font_weight(FontWeight::BOLD).truncate().child(t.title.clone()))
                            .child(div().text_size(px(11.)).text_color(c(th::TEXT_DIM)).child(meta.join("  ·  "))),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.))
                            .pr(px(14.))
                            .text_xs()
                            .text_color(c(th::TEXT_DIM))
                            .child(Icon::new(IconName::Timer).size(px(14.)).text_color(c(th::ACCENT)))
                            .child(format!("{} done", t.pomodoros_done)),
                    )
                    .child(div().relative().mr_3().child(change_btn))
            }
            None => h_flex()
                .h(px(56.))
                .px(px(14.))
                .bg(c(th::CARD))
                .child(div().flex_1().text_sm().text_color(c(th::TEXT_DIM)).child("Free focus — not linked to a task"))
                .child(div().relative().child(change_btn)),
        };

        v_flex()
            .h(px(148.))
            .flex_shrink_0()
            .p_5()
            .gap_3()
            .bg(c(th::COLUMN))
            .child(
                h_flex()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(c(th::TEXT_MUTED))
                            .child("WORKING ON"),
                    )
                    .when(linked.is_some(), |d| {
                        d.child(
                            div()
                                .id("pomo-free")
                                .text_xs()
                                .cursor_pointer()
                                .text_color(c(th::TEXT_DIM))
                                .hover(|d| d.text_color(c(th::TEXT)))
                                .child("Switch to free focus")
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.store.update(cx, |s, cx| s.unlink_task(cx))
                                })),
                        )
                    }),
            )
            .child(div().relative().child(row).when(self.picker_open, |d| d.child(self.render_picker(cx))))
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(c(th::TEXT_MUTED))
                    .child("Tip: right-click any ToDo card → Start Pomodoro to focus on it."),
            )
    }

    /// Today's unfinished tasks to focus on.
    fn render_picker(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.store.read(cx);
        let mut tasks: Vec<Todo> =
            s.todos.iter().filter(|t| t.date == today() && t.status != TaskStatus::Done).cloned().collect();
        tasks.sort_by(crate::store::board_order);
        let current = s.pomodoro.todo_id.clone();

        let mut list = v_flex()
            .id("pomo-picker")
            .occlude()
            .w(px(360.))
            .max_h(px(300.))
            .overflow_y_scroll()
            .p_1()
            .bg(c(th::BG))
            .border_1()
            .border_color(c(th::BORDER))
            .shadow_lg()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_picker(cx)));
        if tasks.is_empty() {
            list =
                list.child(div().p_3().text_xs().text_color(c(th::TEXT_MUTED)).child("No unfinished tasks for today."));
        }
        for t in tasks {
            let selected = current.as_deref() == Some(t.id.as_str());
            let id = t.id.clone();
            list = list.child(
                h_flex()
                    .id(SharedString::from(format!("pick-{}", t.id)))
                    .h(px(34.))
                    .px(px(10.))
                    .gap(px(10.))
                    .text_sm()
                    .cursor_pointer()
                    .when(selected, |d| d.bg(c(th::WORKSPACE)))
                    .hover(|d| d.bg(c(th::WORKSPACE)))
                    .child(div().size(px(8.)).rounded_full().bg(c(t.prio().color())))
                    .child(div().flex_1().min_w_0().truncate().child(t.title.clone()))
                    .when_some(t.time_min, |d, m| {
                        d.child(div().text_xs().text_color(c(th::TEXT_MUTED)).child(format_time_min(m)))
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        let id = id.clone();
                        this.store.update(cx, |s, cx| s.link_task(&id, cx));
                        this.close_picker(cx);
                    })),
            );
        }
        div()
            .absolute()
            .top(px(60.))
            .right_0()
            .child(deferred(anchored().snap_to_window_with_margin(px(8.)).child(list)).with_priority(3))
    }

    // ---------------------------------------------------------------- right

    fn render_session(&self, sess: &PomodoroSession, cx: &App) -> impl IntoElement {
        let s = self.store.read(cx);
        let is_focus = sess.kind == PomodoroKind::Focus;
        let name = match sess.kind {
            PomodoroKind::Focus => sess
                .todo_id
                .as_deref()
                .and_then(|id| s.todo_title(id))
                .map(str::to_string)
                .unwrap_or_else(|| "Free focus".into()),
            k => k.label().to_string(),
        };
        let mins = ((sess.ended_at - sess.started_at).max(0) + 30) / 60;
        h_flex()
            .h(px(34.))
            .flex_shrink_0()
            .px_3()
            .gap(px(10.))
            .bg(c(th::BG))
            .child(
                div()
                    .text_xs()
                    .text_color(c(th::TEXT_MUTED))
                    .child(to_local(sess.started_at).format("%H:%M").to_string()),
            )
            .child(div().size(px(6.)).flex_shrink_0().bg(c(kind_color(sess.kind))))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.))
                    .text_color(c(if is_focus { th::TEXT_SOFT } else { th::TEXT_MUTED }))
                    .child(name),
            )
            .child(div().text_size(px(11.)).text_color(c(th::TEXT_MUTED)).child(format!("{mins}m")))
    }

    fn stepper(
        &self,
        id: &'static str,
        label: &'static str,
        value: u32,
        (min, max): (u32, u32),
        set: fn(&mut Settings, u32),
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let btn = |suffix: &str, icon: IconName, delta: i32| {
            div()
                .id(SharedString::from(format!("{id}-{suffix}")))
                .size(px(22.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .text_color(c(th::TEXT_DIM))
                .hover(|d| d.text_color(c(th::TEXT)).bg(c(th::WORKSPACE)))
                .child(Icon::new(icon).size(px(12.)))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    let v = (value as i32 + delta).clamp(min as i32, max as i32) as u32;
                    this.store.update(cx, |s, cx| s.update_settings(cx, |st| set(st, v)));
                }))
        };
        h_flex()
            .flex_1()
            .h(px(40.))
            .pl_3()
            .pr_2()
            .justify_between()
            .bg(c(th::BG))
            .child(div().text_xs().text_color(c(th::TEXT_DIM)).child(label))
            .child(
                h_flex()
                    .gap_1()
                    .child(btn("dec", IconName::Minus, -1))
                    .child(
                        div()
                            .w(px(24.))
                            .text_center()
                            .text_size(px(13.))
                            .font_weight(FontWeight::BOLD)
                            .child(value.to_string()),
                    )
                    .child(btn("inc", IconName::Plus, 1)),
            )
    }

    fn render_today(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (count, minutes, sessions, st) = {
            let s = self.store.read(cx);
            (s.focus_today, s.focus_minutes_today(), s.sessions_today.clone(), s.settings.clone())
        };
        let tile = |value: String, label: &'static str| {
            v_flex()
                .flex_1()
                .py_3()
                .px(px(14.))
                .gap_0p5()
                .bg(c(th::BG))
                .child(div().text_size(px(28.)).font_weight(FontWeight::BOLD).child(value))
                .child(div().text_size(px(11.)).text_color(c(th::TEXT_MUTED)).child(label))
        };
        let section = |text: &'static str| {
            div().text_size(px(11.)).font_weight(FontWeight::BOLD).text_color(c(th::TEXT_MUTED)).child(text)
        };

        let mut log = v_flex().gap_1();
        if sessions.is_empty() {
            log = log.child(
                div().py_2().text_xs().text_color(c(th::TEXT_MUTED)).child("No sessions yet today. Press Start!"),
            );
        }
        for sess in &sessions {
            log = log.child(self.render_session(sess, cx));
        }

        let auto = st.auto_start_next;
        v_flex()
            .w(px(400.))
            .h_full()
            .flex_shrink_0()
            .p(px(20.))
            .gap(px(14.))
            .bg(c(th::COLUMN))
            .child(div().text_size(px(18.)).font_weight(FontWeight::BOLD).child("Today"))
            .child(
                h_flex()
                    .gap(px(10.))
                    .child(tile(count.to_string(), if count == 1 { "focus session" } else { "focus sessions" }))
                    .child(tile(duration_label(minutes), "focused")),
            )
            .child(section("SESSIONS"))
            .child(div().id("pomo-log").flex_1().min_h_0().overflow_y_scroll().child(log))
            .child(section("TIMER"))
            .child(
                h_flex()
                    .gap_2()
                    .child(self.stepper(
                        "st-focus",
                        "Focus",
                        st.focus_minutes,
                        (1, 180),
                        |s, v| s.focus_minutes = v,
                        cx,
                    ))
                    .child(self.stepper(
                        "st-short",
                        "Short",
                        st.short_break_minutes,
                        (1, 60),
                        |s, v| s.short_break_minutes = v,
                        cx,
                    )),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(self.stepper(
                        "st-long",
                        "Long",
                        st.long_break_minutes,
                        (1, 90),
                        |s, v| s.long_break_minutes = v,
                        cx,
                    ))
                    .child(self.stepper(
                        "st-every",
                        "Long every",
                        st.long_break_every,
                        (1, 12),
                        |s, v| s.long_break_every = v,
                        cx,
                    )),
            )
            .child(
                h_flex()
                    .id("st-auto")
                    .h(px(40.))
                    .px_3()
                    .justify_between()
                    .cursor_pointer()
                    .bg(c(th::BG))
                    .child(div().text_xs().text_color(c(th::TEXT_DIM)).child("Auto-start next phase"))
                    .child(
                        div()
                            .w(px(34.))
                            .h(px(18.))
                            .p(px(2.))
                            .flex()
                            .items_center()
                            .bg(c(if auto { th::ACCENT } else { th::BORDER }))
                            .when(auto, |d| d.justify_end())
                            .child(div().size(px(14.)).bg(c(if auto { th::TEXT } else { th::TEXT_DIM }))),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.store.update(cx, |s, cx| s.update_settings(cx, |st| st.auto_start_next = !auto));
                    })),
            )
    }
}

impl Render for PomodoroView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .id("pomodoro-page")
            .track_focus(&self.focus)
            .size_full()
            .items_start()
            .p_4()
            .pr(px(20.))
            .gap_5()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    this.close_picker(cx);
                }
            }))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .gap_4()
                    .child(self.render_phase_switcher(cx))
                    .child(self.render_timer(cx))
                    .child(self.render_working_on(cx)),
            )
            .child(self.render_today(cx))
    }
}

impl Focusable for PomodoroView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::duration_label;

    #[test]
    fn durations() {
        assert_eq!(duration_label(0), "0 m");
        assert_eq!(duration_label(45), "45 m");
        assert_eq!(duration_label(60), "1 h");
        assert_eq!(duration_label(100), "1 h 40 m");
    }
}

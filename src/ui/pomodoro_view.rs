use std::time::Instant;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::{card, muted, page_header};
use crate::model::PomodoroKind;
use crate::pomodoro::{TimerStatus, format_mmss};
use crate::store::{Store, store};

pub struct PomodoroView {
    store: Entity<Store>,
    _sub: Subscription,
}

impl PomodoroView {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        let store = store(cx);
        Self { _sub: cx.observe(&store, |_, _, cx| cx.notify()), store }
    }
}

impl Render for PomodoroView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.store.read(cx);
        let p = &s.pomodoro;
        let now = Instant::now();
        let theme = cx.theme();

        let accent = match p.kind {
            PomodoroKind::Focus => gpui_kit::rgb(0xe5483c).into(),
            PomodoroKind::ShortBreak => theme.success,
            PomodoroKind::LongBreak => theme.info,
        };
        let task_title = p.todo_id.as_deref().and_then(|id| s.todo_title(id)).map(str::to_string);
        let cycle = s.settings.long_break_every.max(1);
        let in_cycle = p.focus_done_in_cycle % cycle;
        let status = p.status;
        let open_tasks: Vec<(String, String)> = s
            .todos
            .iter()
            .filter(|t| !t.is_done() && Some(&t.id) != p.todo_id.as_ref())
            .take(6)
            .map(|t| (t.id.clone(), t.title.clone()))
            .collect();

        let subtitle = Some(format!(
            "{} focus / {} short / {} long break · {} focus sessions today",
            s.settings.focus_minutes, s.settings.short_break_minutes, s.settings.long_break_minutes, s.focus_today
        ));

        let primary_label = match status {
            TimerStatus::Running => "Pause",
            TimerStatus::Paused => "Resume",
            TimerStatus::Idle => "Start",
        };

        let timer = card(cx)
            .items_center()
            .py_8()
            .child(
                h_flex().gap_2().child(div().size_2().rounded_full().bg(accent)).child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(accent)
                        .child(p.kind.label().to_uppercase()),
                ),
            )
            .child(
                div()
                    .text_size(px(88.))
                    .font_weight(FontWeight::BOLD)
                    .line_height(relative(1.0))
                    .child(format_mmss(p.remaining(now))),
            )
            .child(div().w(px(360.)).child(Progress::new("pomo-progress").color(accent).value(p.progress(now) * 100.0)))
            .child(
                // cycle dots: filled for completed focus sessions in this cycle
                h_flex().gap_2().children((0..cycle).map(|i| {
                    div()
                        .size_2p5()
                        .rounded_full()
                        .border_1()
                        .border_color(accent)
                        .when(i < in_cycle, |d| d.bg(accent))
                })),
            )
            .child(
                h_flex()
                    .gap_2()
                    .pt_2()
                    .child(
                        Button::new("pomo-toggle")
                            .primary()
                            .large()
                            .icon(if status == TimerStatus::Running { IconName::Pause } else { IconName::Play })
                            .label(primary_label)
                            .on_click(cx.listener(|this, _, _, cx| this.store.update(cx, |s, cx| s.toggle_timer(cx)))),
                    )
                    .child(
                        Button::new("pomo-reset")
                            .outline()
                            .large()
                            .icon(IconName::RotateCcw)
                            .tooltip("Reset this phase")
                            .on_click(cx.listener(|this, _, _, cx| this.store.update(cx, |s, cx| s.reset_timer(cx)))),
                    )
                    .child(
                        Button::new("pomo-skip")
                            .outline()
                            .large()
                            .icon(IconName::SkipForward)
                            .tooltip("Skip to next phase")
                            .on_click(cx.listener(|this, _, _, cx| this.store.update(cx, |s, cx| s.skip_phase(cx)))),
                    ),
            );

        let mut task_card = card(cx).child(div().font_weight(FontWeight::SEMIBOLD).child("Working on"));
        task_card = match task_title {
            Some(title) => task_card.child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().truncate().child(format!("🍅 {title}")))
                    .child(
                        Button::new("unlink")
                            .small()
                            .ghost()
                            .icon(IconName::X)
                            .label("Free focus")
                            .on_click(cx.listener(|this, _, _, cx| this.store.update(cx, |s, cx| s.unlink_task(cx)))),
                    ),
            ),
            None => task_card.child(muted("Free focus (no task linked). Pick one below or press ▶ on a todo.", cx)),
        };
        if !open_tasks.is_empty() {
            let mut chips = h_flex().flex_wrap().gap_2();
            for (id, title) in open_tasks {
                let short: String = if title.chars().count() > 28 {
                    format!("{}…", title.chars().take(27).collect::<String>())
                } else {
                    title
                };
                chips = chips.child(
                    Button::new(SharedString::from(format!("pick-{id}")))
                        .small()
                        .outline()
                        .label(short)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let id = id.clone();
                            this.store.update(cx, |s, cx| s.focus_on(Some(id), cx));
                        })),
                );
            }
            task_card = task_card.child(muted("Focus on:", cx)).child(chips);
        }

        v_flex()
            .id("pomodoro-page")
            .size_full()
            .p_6()
            .gap_4()
            .overflow_y_scroll()
            .child(page_header("Pomodoro", subtitle, cx))
            .child(timer)
            .child(task_card)
    }
}

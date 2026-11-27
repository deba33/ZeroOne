use std::time::Instant;

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::pomodoro_view::PomodoroView;
use super::reminders_view::RemindersView;
use super::settings_view::SettingsView;
use super::todos_view::TodosView;
use crate::pomodoro::{TimerStatus, format_mmss};
use crate::store::{Store, store};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Todos,
    Pomodoro,
    Reminders,
    Settings,
}

impl Page {
    const ALL: [Page; 4] = [Page::Todos, Page::Pomodoro, Page::Reminders, Page::Settings];

    fn label(self) -> &'static str {
        match self {
            Page::Todos => "Todos",
            Page::Pomodoro => "Pomodoro",
            Page::Reminders => "Reminders",
            Page::Settings => "Settings",
        }
    }

    fn icon(self) -> IconName {
        match self {
            Page::Todos => IconName::ListTodo,
            Page::Pomodoro => IconName::Timer,
            Page::Reminders => IconName::Bell,
            Page::Settings => IconName::Settings,
        }
    }
}

pub struct RootView {
    page: Page,
    store: Entity<Store>,
    todos: Entity<TodosView>,
    pomodoro: Entity<PomodoroView>,
    reminders: Entity<RemindersView>,
    settings: Entity<SettingsView>,
    _sub: Subscription,
}

impl RootView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let store = store(cx);
        let root = cx.entity().downgrade();
        let go_pomodoro = move |_: &mut Window, cx: &mut App| {
            if let Some(root) = root.upgrade() {
                root.update(cx, |r, cx| {
                    r.page = Page::Pomodoro;
                    cx.notify();
                });
            }
        };
        Self {
            page: Page::Todos,
            todos: cx.new(|cx| TodosView::new(Box::new(go_pomodoro), window, cx)),
            pomodoro: cx.new(|cx| PomodoroView::new(window, cx)),
            reminders: cx.new(|cx| RemindersView::new(window, cx)),
            settings: cx.new(|cx| SettingsView::new(window, cx)),
            _sub: cx.observe(&store, |_, _, cx| cx.notify()),
            store,
        }
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let mut nav = v_flex().gap_1().px_2();
        for page in Page::ALL {
            let active = page == self.page;
            nav = nav.child(
                h_flex()
                    .id(page.label())
                    .gap_2()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .cursor_pointer()
                    .text_sm()
                    .when(active, |d| {
                        d.bg(theme.sidebar_accent)
                            .text_color(theme.sidebar_accent_foreground)
                            .font_weight(FontWeight::SEMIBOLD)
                    })
                    .when(!active, |d| d.text_color(theme.sidebar_foreground).hover(|d| d.bg(theme.sidebar_accent)))
                    .child(Icon::new(page.icon()).small())
                    .child(page.label())
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.page = page;
                        cx.notify();
                    })),
            );
        }

        v_flex()
            .w(px(200.))
            .h_full()
            .flex_shrink_0()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.sidebar_border)
            .child(
                h_flex()
                    .gap_2()
                    .px_5()
                    .pt_5()
                    .pb_4()
                    .child(div().size_3().rounded_full().bg(gpui_kit::rgb(0xe5483c)))
                    .child(div().text_lg().font_weight(FontWeight::BOLD).child("ZeroOne")),
            )
            .child(nav)
            .child(div().flex_1())
            .child(self.render_mini_timer(cx))
    }

    fn render_mini_timer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.store.read(cx);
        let p = &store.pomodoro;
        let theme = cx.theme();
        let status = match p.status {
            TimerStatus::Running => "running",
            TimerStatus::Paused => "paused",
            TimerStatus::Idle => "ready",
        };
        v_flex()
            .id("mini-timer")
            .m_3()
            .p_3()
            .gap_1()
            .rounded_lg()
            .border_1()
            .border_color(theme.sidebar_border)
            .cursor_pointer()
            .hover(|d| d.bg(theme.sidebar_accent))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.page = Page::Pomodoro;
                cx.notify();
            }))
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(format!("{} · {status}", p.kind.label())),
            )
            .child(
                div()
                    .text_xl()
                    .font_weight(FontWeight::BOLD)
                    .child(format_mmss(p.remaining(Instant::now()))),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(format!("🍅 {} today", store.focus_today)),
            )
    }
}

impl Render for RootView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content: AnyView = match self.page {
            Page::Todos => self.todos.clone().into(),
            Page::Pomodoro => self.pomodoro.clone().into(),
            Page::Reminders => self.reminders.clone().into(),
            Page::Settings => self.settings.clone().into(),
        };
        let flash = self.store.read(cx).flash.as_ref().map(|(m, _)| m.clone());
        let theme = cx.theme();

        h_flex()
            .size_full()
            .items_start()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(self.render_sidebar(cx))
            .child(
                v_flex()
                    .flex_1()
                    .h_full()
                    .min_w_0()
                    .child(div().flex_1().min_h_0().child(content))
                    .when_some(flash, |d, msg| {
                        d.child(
                            div()
                                .px_4()
                                .py_2()
                                .text_sm()
                                .border_t_1()
                                .border_color(cx.theme().border)
                                .bg(cx.theme().muted)
                                .child(msg),
                        )
                    }),
            )
    }
}

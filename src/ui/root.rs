use std::time::Instant;

use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::habits_view::HabitsView;
use super::pocket_view::PocketView;
use super::pomodoro_view::PomodoroView;
use super::reminders_view::RemindersView;
use super::security_view::SecurityView;
use super::settings_view::SettingsView;
use super::theme::{self as th, c};
use super::todos_view::TodosView;
use crate::pomodoro::{TimerStatus, format_mmss};
use crate::store::{Store, store};

const TAB_W: f32 = 125.;
const TAB_H: f32 = 40.;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Todos,
    Reminders,
    Pomodoro,
    Habits,
    Pocket,
    Settings,
}

impl Page {
    const TABS: [Page; 5] = [Page::Todos, Page::Reminders, Page::Pomodoro, Page::Habits, Page::Pocket];

    fn label(self) -> &'static str {
        match self {
            Page::Todos => "ToDo",
            Page::Reminders => "Reminders",
            Page::Pomodoro => "Pomodoro",
            Page::Habits => "Habits",
            Page::Pocket => "Pocket",
            Page::Settings => "Settings",
        }
    }
}

pub struct RootView {
    page: Page,
    store: Entity<Store>,
    todos: Entity<TodosView>,
    pomodoro: Entity<PomodoroView>,
    reminders: Entity<RemindersView>,
    habits: Entity<HabitsView>,
    pocket: Entity<PocketView>,
    settings: Entity<SettingsView>,
    security: Entity<SecurityView>,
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
        let todos = cx.new(|cx| TodosView::new(Box::new(go_pomodoro), window, cx));
        // "Open task" in Reminders: jump to that day's Daily board.
        let (root2, todos2) = (cx.entity().downgrade(), todos.downgrade());
        let open_task = move |date: chrono::NaiveDate, _: &mut Window, cx: &mut App| {
            let _ = todos2.update(cx, |t, cx| t.show_day(date, cx));
            if let Some(root) = root2.upgrade() {
                root.update(cx, |r, cx| r.set_page(Page::Todos, cx));
            }
        };
        // "Open habit" in Reminders: the Habits grid at the current month.
        let habits = cx.new(|cx| HabitsView::new(window, cx));
        let (root3, habits2) = (cx.entity().downgrade(), habits.downgrade());
        let open_habits = move |_: &mut Window, cx: &mut App| {
            let _ = habits2.update(cx, |h, cx| h.show_today(cx));
            if let Some(root) = root3.upgrade() {
                root.update(cx, |r, cx| r.set_page(Page::Habits, cx));
            }
        };
        Self {
            page: Page::Todos,
            todos,
            pomodoro: cx.new(|cx| PomodoroView::new(window, cx)),
            reminders: cx.new(|cx| RemindersView::new(Box::new(open_task), Box::new(open_habits), window, cx)),
            habits,
            pocket: cx.new(|cx| PocketView::new(window, cx)),
            settings: cx.new(|cx| SettingsView::new(window, cx)),
            security: cx.new(|cx| SecurityView::new(window, cx)),
            _sub: cx.observe(&store, |_, _, cx| cx.notify()),
            store,
        }
    }

    fn set_page(&mut self, page: Page, cx: &mut Context<Self>) {
        if page == Page::Habits && self.page != Page::Habits {
            // unfinished habits put off with "Ask me later" ask again
            self.habits.update(cx, |h, cx| h.shown(cx));
        }
        if page == Page::Pocket && self.page != Page::Pocket {
            // look for moved or deleted files again
            self.pocket.update(cx, |p, cx| p.shown(cx));
        }
        self.page = page;
        cx.notify();
    }

    fn render_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = &self.store.read(cx).pomodoro;
        let timer_text = (p.status != TimerStatus::Idle).then(|| {
            format!(
                "{} {}{}",
                p.kind.label(),
                format_mmss(p.remaining(Instant::now())),
                if p.status == TimerStatus::Paused { " · paused" } else { "" }
            )
        });
        let settings_active = self.page == Page::Settings;

        let mut row = h_flex().h(px(TAB_H)).flex_shrink_0();
        for page in Page::TABS {
            let active = page == self.page;
            row = row.child(
                div()
                    .id(page.label())
                    .w(px(TAB_W))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_base()
                    .font_weight(FontWeight::BOLD)
                    .cursor_pointer()
                    .when(active, |d| d.bg(c(th::WORKSPACE)).text_color(c(th::TEXT)))
                    .when(!active, |d| {
                        d.bg(c(th::COLUMN)).text_color(c(th::TEXT_MUTED)).hover(|d| d.text_color(c(th::TEXT_DIM)))
                    })
                    .child(page.label())
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.set_page(page, cx))),
            );
        }
        row.child(div().flex_1())
            .when_some(timer_text, |d, t| {
                d.child(
                    h_flex()
                        .id("tab-timer")
                        .px_4()
                        .gap_2()
                        .text_sm()
                        .text_color(c(th::TEXT_DIM))
                        .cursor_pointer()
                        .child(div().size_2().rounded_full().bg(c(th::ACCENT)))
                        .child(t)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.set_page(Page::Pomodoro, cx))),
                )
            })
            .child(
                div()
                    .id("settings-btn")
                    .w(px(TAB_H))
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .bg(c(if settings_active { th::WORKSPACE } else { th::BG }))
                    .text_color(c(if settings_active { th::TEXT } else { th::TEXT_MUTED }))
                    .hover(|d| d.text_color(c(th::TEXT)))
                    .child(Icon::new(IconName::Settings).size(px(18.)))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        let next = if this.page == Page::Settings { Page::Todos } else { Page::Settings };
                        this.set_page(next, cx);
                    })),
            )
    }
}

impl Render for RootView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content: AnyView = match self.page {
            Page::Todos => self.todos.clone().into(),
            Page::Pomodoro => self.pomodoro.clone().into(),
            Page::Reminders => self.reminders.clone().into(),
            Page::Habits => self.habits.clone().into(),
            Page::Pocket => self.pocket.clone().into(),
            Page::Settings => self.settings.clone().into(),
        };
        let flash = self.store.read(cx).flash.as_ref().map(|(m, _)| m.clone());
        let open = self.store.read(cx).is_open();

        // Any input counts as activity for the idle lock.
        let activity = |this: &mut Self, cx: &mut Context<Self>| this.store.update(cx, |s, _| s.note_activity());
        let root = v_flex()
            .id("root")
            .size_full()
            .bg(c(th::BG))
            .text_color(c(th::TEXT))
            .font_family(th::FONT)
            .on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _, cx| activity(this, cx)))
            .capture_any_mouse_down(cx.listener(move |this, _: &MouseDownEvent, _, cx| activity(this, cx)))
            .capture_key_down(cx.listener(move |this, _: &KeyDownEvent, _, cx| activity(this, cx)))
            .on_scroll(cx.listener(move |this, _: &ScrollEvent, _, cx| activity(this, cx)));

        if !open {
            // Not unlocked (or idle-locked): only the password screen is reachable.
            return root.child(self.security.clone());
        }

        root.child(
            v_flex()
                .flex_1()
                .min_h_0()
                .child(self.render_tabs(cx))
                .child(div().flex_1().min_h_0().bg(c(th::WORKSPACE)).child(content))
                .when_some(flash, |d, msg| {
                    d.child(
                        div().mt_2().px_3().py_1().text_sm().text_color(c(th::TEXT_DIM)).bg(c(th::COLUMN)).child(msg),
                    )
                }),
        )
    }
}

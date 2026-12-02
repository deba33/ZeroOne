pub mod calendar;
pub mod habit_modal;
pub mod habits_view;
pub mod pocket_modal;
pub mod pocket_view;
pub mod pomodoro_view;
pub mod reminders_view;
pub mod root;
pub mod security_view;
pub mod settings_view;
pub mod task_modal;
pub mod theme;
pub mod todos_view;

use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::*;

use theme::{self as th, c, ca};

/// Section heading used at the top of the secondary pages.
pub fn page_header(title: &str, subtitle: Option<String>, cx: &App) -> Div {
    let mut col =
        div().flex().flex_col().gap_1().child(div().text_2xl().font_weight(FontWeight::BOLD).child(title.to_string()));
    if let Some(sub) = subtitle {
        col = col.child(div().text_sm().text_color(cx.theme().muted_foreground).child(sub));
    }
    h_flex().justify_between().items_end().pb_4().child(col)
}

/// A bordered card container.
pub fn card(_: &App) -> Div {
    div().flex().flex_col().gap_3().p_4().border_1().border_color(c(th::BORDER)).bg(c(th::COLUMN))
}

/// Muted helper text.
pub fn muted(text: impl Into<SharedString>, cx: &App) -> Div {
    div().text_sm().text_color(cx.theme().muted_foreground).child(text.into())
}

/// Flat purple action button from the design (36px high, square).
pub fn primary_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    h_flex()
        .id(id)
        .h(px(36.))
        .px(px(18.))
        .gap_2()
        .justify_center()
        .bg(c(th::ACCENT))
        .hover(|d| d.bg(c(th::ACCENT_HOVER)))
        .cursor_pointer()
        .text_sm()
        .font_weight(FontWeight::BOLD)
        .text_color(c(th::TEXT))
        .child(label.into())
}

/// Flat dark button from the design.
pub fn dark_button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    h_flex()
        .id(id)
        .h(px(36.))
        .px(px(18.))
        .gap_2()
        .justify_center()
        .bg(c(th::BG))
        .hover(|d| d.bg(c(0x4A4A4A)))
        .cursor_pointer()
        .text_sm()
        .text_color(c(th::TEXT))
        .child(label.into())
}

/// Full-window dimmed layer centring `content`.
pub fn overlay(window: &Window, content: impl IntoElement) -> impl IntoElement {
    let size = window.viewport_size();
    deferred(
        anchored().position(point(px(0.), px(0.))).child(
            div()
                .id("scrim")
                .occlude()
                .w(size.width)
                .h(size.height)
                .bg(ca(th::SCRIM))
                .flex()
                .items_center()
                .justify_center()
                .child(content),
        ),
    )
    .with_priority(2)
}

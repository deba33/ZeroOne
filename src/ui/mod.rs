pub mod pomodoro_view;
pub mod reminders_view;
pub mod root;
pub mod settings_view;
pub mod todos_view;

use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::*;

/// Section heading used at the top of every page.
pub fn page_header(title: &str, subtitle: Option<String>, cx: &App) -> Div {
    let mut col = div().flex().flex_col().gap_1().child(
        div().text_2xl().font_weight(FontWeight::BOLD).child(title.to_string()),
    );
    if let Some(sub) = subtitle {
        col = col.child(div().text_sm().text_color(cx.theme().muted_foreground).child(sub));
    }
    h_flex().justify_between().items_end().pb_4().child(col)
}

/// A bordered card container.
pub fn card(cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_3()
        .p_4()
        .rounded_lg()
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().background)
}

/// Muted helper text.
pub fn muted(text: impl Into<SharedString>, cx: &App) -> Div {
    div().text_sm().text_color(cx.theme().muted_foreground).child(text.into())
}

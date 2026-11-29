//! Month calendar dropdown shared by the ToDo date picker and the reminder form.

use std::collections::HashSet;
use std::rc::Rc;

use chrono::{Datelike, Months, NaiveDate};
use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::theme::{self as th, c};
use crate::model::today;

pub fn first_of_month(d: NaiveDate) -> NaiveDate {
    d.with_day(1).unwrap_or(d)
}

pub type DateHandler = Rc<dyn Fn(NaiveDate, &mut Window, &mut App)>;
pub type Handler = Rc<dyn Fn(&mut Window, &mut App)>;

pub struct Calendar {
    /// Any day in the month shown.
    pub month: NaiveDate,
    pub selected: NaiveDate,
    /// Days that get a small dot (e.g. days with unfinished tasks).
    pub marked: HashSet<NaiveDate>,
    /// Called with the first day of the month to show next.
    pub on_month: DateHandler,
    pub on_pick: DateHandler,
    /// Click outside the calendar.
    pub on_close: Handler,
}

impl Calendar {
    pub fn render(self) -> Stateful<Div> {
        let month = first_of_month(self.month);
        let today = today();
        let start = month - chrono::Duration::days(month.weekday().num_days_from_monday() as i64);

        let nav = |id: &'static str, icon: IconName, target: NaiveDate, on_month: DateHandler| {
            div()
                .id(id)
                .p_1()
                .cursor_pointer()
                .hover(|d| d.bg(c(th::WORKSPACE)))
                .child(Icon::new(icon).size(px(14.)))
                .on_click(move |_: &ClickEvent, window, cx| on_month(target, window, cx))
        };

        let mut weeks = v_flex();
        for w in 0..6 {
            let mut row = h_flex().gap(px(2.)).h(px(28.));
            for d in 0..7 {
                let day = start + chrono::Duration::days(w * 7 + d);
                let in_month = day.month() == month.month();
                let selected = day == self.selected;
                let is_today = day == today;
                let on_pick = self.on_pick.clone();
                row = row.child(
                    v_flex()
                        .id(SharedString::from(format!("cal-{day}")))
                        .w(px(34.))
                        .h(px(28.))
                        .items_center()
                        .justify_center()
                        .text_size(px(13.))
                        .cursor_pointer()
                        .text_color(c(if !in_month { th::BORDER } else { th::TEXT }))
                        .when(is_today && !selected, |d| d.border_1().border_color(c(th::ACCENT)))
                        .when(selected, |d| d.bg(c(th::ACCENT)).font_weight(FontWeight::BOLD))
                        .when(!selected, |d| d.hover(|d| d.bg(c(th::WORKSPACE))))
                        .child(day.day().to_string())
                        .when(self.marked.contains(&day) && !selected, |d| {
                            d.child(div().size(px(3.)).rounded_full().bg(c(th::TEXT_DIM)))
                        })
                        .on_click(move |_: &ClickEvent, window, cx| on_pick(day, window, cx)),
                );
            }
            weeks = weeks.child(row);
        }

        let mut weekday_row = h_flex().gap(px(2.)).h(px(22.));
        for name in ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"] {
            weekday_row = weekday_row
                .child(div().w(px(34.)).text_center().text_xs().text_color(c(th::TEXT_MUTED)).child(name));
        }

        let (on_close, on_today) = (self.on_close.clone(), self.on_pick.clone());
        v_flex()
            .id("calendar")
            .occlude()
            .w(px(278.))
            .p(px(14.))
            .gap_2()
            .bg(c(th::BG))
            .border_1()
            .border_color(c(th::BORDER))
            .shadow_lg()
            .on_mouse_down_out(move |_, window, cx| on_close(window, cx))
            .child(
                h_flex()
                    .justify_between()
                    .px_1()
                    .child(nav("cal-prev", IconName::ChevronLeft, month - Months::new(1), self.on_month.clone()))
                    .child(div().text_sm().font_weight(FontWeight::BOLD).child(month.format("%B %Y").to_string()))
                    .child(nav("cal-next", IconName::ChevronRight, month + Months::new(1), self.on_month.clone())),
            )
            .child(weekday_row)
            .child(weeks)
            .child(
                h_flex()
                    .justify_between()
                    .pt_1()
                    .px_1()
                    .child(
                        div()
                            .id("cal-today")
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .cursor_pointer()
                            .hover(|d| d.text_color(c(th::ACCENT_HOVER)))
                            .child("Today")
                            .on_click(move |_: &ClickEvent, window, cx| on_today(today, window, cx)),
                    )
                    .child(div().text_xs().text_color(c(th::TEXT_MUTED)).child("Esc to close")),
            )
    }
}

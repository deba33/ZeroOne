//! Add / Edit Pocket item: a link, a text or a local file (path only), with a
//! required name, an optional description and an optional category. There
//! are no built-in categories; the list offers the ones already in use.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::theme::{self as th, c};
use super::{dark_button, primary_button};
use crate::model::{POCKET_TEXT_MAX, PocketItem, PocketKind, char_count, file_stem_name, normalize_url};
use crate::store::store;

pub enum PocketModalEvent {
    /// Closed; `Some(id)` when an item was saved.
    Close(Option<String>),
}
impl EventEmitter<PocketModalEvent> for PocketModal {}

pub struct PocketModal {
    /// The item being edited (its kind can't change).
    editing: Option<PocketItem>,
    kind: PocketKind,
    url: Entity<InputState>,
    text: Entity<TextareaState>,
    path: String,
    name: Entity<InputState>,
    description: Entity<InputState>,
    category: Entity<InputState>,
    categories_open: bool,
    categories_closed_at: Option<Instant>,
    error: Option<SharedString>,
    focus: FocusHandle,
    _subs: Vec<Subscription>,
    _browse: Option<Task<()>>,
}

impl PocketModal {
    pub fn new(existing: Option<&PocketItem>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let kind = existing.map(|p| p.kind).unwrap_or(PocketKind::Link);
        let content = |k: PocketKind| existing.filter(|p| p.kind == k).map(|p| p.content.clone()).unwrap_or_default();
        let url =
            cx.new(|cx| InputState::new(window, cx).placeholder("https://…").default_value(content(PocketKind::Link)));
        let text = cx.new(|cx| TextareaState::new(window, cx).rows(6).placeholder("Paste or type any text"));
        let initial_text = content(PocketKind::Text);
        if !initial_text.is_empty() {
            text.update(cx, |t, cx| t.set_value(initial_text, window, cx));
        }
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("What is it?")
                .default_value(existing.map(|p| p.name.clone()).unwrap_or_default())
        });
        let description = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("What is it for?")
                .default_value(existing.map(|p| p.description.clone()).unwrap_or_default())
        });
        let category = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Pick one or type a new one")
                .default_value(existing.map(|p| p.category.clone()).unwrap_or_default())
        });
        match kind {
            PocketKind::Link => url.update(cx, |i, cx| i.focus(window, cx)),
            PocketKind::Text => text.update(cx, |i, cx| i.focus(window, cx)),
            PocketKind::File => name.update(cx, |i, cx| i.focus(window, cx)),
        }

        let enter_saves = |this: &mut Self, ev: &InputEvent, window: &mut Window, cx: &mut Context<Self>| match ev {
            InputEvent::PressEnter { .. } => this.save(window, cx),
            InputEvent::Change => this.clear_error(cx),
            _ => {}
        };
        let subs = vec![
            cx.subscribe_in(&url, window, move |this, _, ev: &InputEvent, window, cx| {
                enter_saves(this, ev, window, cx)
            }),
            cx.subscribe_in(&name, window, move |this, _, ev: &InputEvent, window, cx| {
                enter_saves(this, ev, window, cx)
            }),
            cx.subscribe_in(&description, window, move |this, _, ev: &InputEvent, window, cx| {
                enter_saves(this, ev, window, cx)
            }),
            // the character counter follows the text
            cx.subscribe_in(&text, window, |this, _, ev: &InputEvent, _, cx| {
                if let InputEvent::Change = ev {
                    this.error = None;
                    cx.notify();
                }
            }),
            cx.subscribe_in(&category, window, |this, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => {
                    this.categories_open = true;
                    this.error = None;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    if this.categories_open {
                        this.categories_open = false;
                        cx.notify();
                    } else {
                        this.save(window, cx);
                    }
                }
                _ => {}
            }),
        ];
        Self {
            editing: existing.cloned(),
            kind,
            url,
            text,
            path: content(PocketKind::File),
            name,
            description,
            category,
            categories_open: false,
            categories_closed_at: None,
            error: None,
            focus: cx.focus_handle(),
            _subs: subs,
            _browse: None,
        }
    }

    fn clear_error(&mut self, cx: &mut Context<Self>) {
        if self.error.take().is_some() {
            cx.notify();
        }
    }

    fn fail(&mut self, msg: &str, cx: &mut Context<Self>) {
        self.error = Some(msg.to_string().into());
        cx.notify();
    }

    fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Add to Pocket".into()),
        });
        self._browse = Some(cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |this, window, cx| this.picked(path, window, cx));
            }
        }));
    }

    fn picked(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.path = path.display().to_string();
        self.error = None;
        if self.name.read(cx).value().trim().is_empty() {
            let stem = file_stem_name(&self.path);
            self.name.update(cx, |i, cx| i.set_value(stem, window, cx));
        }
        cx.notify();
    }

    fn save(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let content = match self.kind {
            PocketKind::Link => normalize_url(&self.url.read(cx).value()),
            PocketKind::Text => self.text.read(cx).value().to_string(),
            PocketKind::File => self.path.clone(),
        };
        if content.trim().is_empty() {
            let msg = match self.kind {
                PocketKind::Link => "Enter the link",
                PocketKind::Text => "Enter some text",
                PocketKind::File => "Choose a file with Browse…",
            };
            return self.fail(msg, cx);
        }
        if self.kind == PocketKind::Text && char_count(&content) > POCKET_TEXT_MAX {
            return self.fail("Text is longer than 100,000 characters", cx);
        }
        let name = self.name.read(cx).value().trim().to_string();
        if name.is_empty() {
            return self.fail("Give it a name", cx);
        }
        let mut item = match self.editing.clone() {
            Some(old) => PocketItem { name, content, ..old },
            None => PocketItem::new(self.kind, name, content),
        };
        item.description = self.description.read(cx).value().to_string();
        item.category = self.category.read(cx).value().to_string();
        let id = store(cx).update(cx, |s, cx| s.save_pocket(item, cx));
        cx.emit(PocketModalEvent::Close(id));
    }

    fn field_label(text: &str, hint: Option<&str>) -> Div {
        h_flex()
            .justify_between()
            .child(div().text_xs().text_color(c(th::TEXT_DIM)).child(text.to_string()))
            .when_some(hint, |d, h| {
                d.child(div().text_size(px(11.)).text_color(c(th::TEXT_MUTED)).child(h.to_string()))
            })
    }

    fn kind_icon(kind: PocketKind) -> IconName {
        match kind {
            PocketKind::Link => IconName::Link,
            PocketKind::Text => IconName::FileText,
            PocketKind::File => IconName::File,
        }
    }

    fn render_kind_switch(&self, cx: &mut Context<Self>) -> AnyElement {
        let locked = self.editing.is_some();
        let mut row = h_flex().h(px(40.)).bg(c(th::COLUMN));
        for kind in PocketKind::ALL {
            let on = kind == self.kind;
            row = row.child(
                h_flex()
                    .id(SharedString::from(format!("kind-{}", kind.as_str())))
                    .flex_1()
                    .h_full()
                    .gap_2()
                    .justify_center()
                    .text_size(px(13.))
                    .bg(c(if on { th::ACCENT } else { th::COLUMN }))
                    .text_color(c(if on { th::TEXT } else { th::TEXT_DIM }))
                    .when(on, |d| d.font_weight(FontWeight::BOLD))
                    .when(!on && locked, |d| d.opacity(0.4))
                    .when(!on && !locked, |d| d.cursor_pointer().hover(|d| d.text_color(c(th::TEXT))))
                    .child(Icon::new(Self::kind_icon(kind)).size(px(14.)))
                    .child(kind.label())
                    .when(!locked, |d| {
                        d.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.kind = kind;
                            this.error = None;
                            match kind {
                                PocketKind::Link => this.url.update(cx, |i, cx| i.focus(window, cx)),
                                PocketKind::Text => this.text.update(cx, |i, cx| i.focus(window, cx)),
                                PocketKind::File => {}
                            }
                            cx.notify();
                        }))
                    }),
            );
        }
        row.into_any_element()
    }

    fn render_content_field(&self, cx: &mut Context<Self>) -> AnyElement {
        match self.kind {
            PocketKind::Link => v_flex()
                .gap_1p5()
                .child(Self::field_label("Link", None))
                .child(Input::new(&self.url).id("pocket-url"))
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(c(th::TEXT_MUTED))
                        .child("Opens in your browser. ZeroOne never loads it itself."),
                )
                .into_any_element(),
            PocketKind::Text => {
                let n = char_count(&self.text.read(cx).value());
                let over = n > POCKET_TEXT_MAX;
                v_flex()
                    .gap_1p5()
                    .child(
                        h_flex()
                            .justify_between()
                            .child(div().text_xs().text_color(c(th::TEXT_DIM)).child("Text"))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(c(if over { th::ORANGE } else { th::TEXT_MUTED }))
                                    .child(format!("{} / {}", group_digits(n), group_digits(POCKET_TEXT_MAX))),
                            ),
                    )
                    .child(Textarea::new(&self.text).h(px(150.)))
                    .into_any_element()
            }
            PocketKind::File => v_flex()
                .gap_1p5()
                .child(Self::field_label("File", None))
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            h_flex()
                                .flex_1()
                                .min_w_0()
                                .h(px(40.))
                                .px_3()
                                .gap_2()
                                .bg(c(th::COLUMN))
                                .border_1()
                                .border_color(c(th::BORDER))
                                .child(Icon::new(IconName::File).size(px(14.)).text_color(c(th::TEXT_DIM)))
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(13.))
                                        .text_color(c(if self.path.is_empty() { th::TEXT_MUTED } else { th::TEXT }))
                                        .child(if self.path.is_empty() {
                                            "No file chosen".to_string()
                                        } else {
                                            self.path.clone()
                                        }),
                                ),
                        )
                        .child(
                            dark_button("pocket-browse", "Browse…")
                                .h(px(40.))
                                .px(px(14.))
                                .bg(c(th::WORKSPACE))
                                .child(Icon::new(IconName::FolderOpen).size(px(15.)))
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.browse(window, cx))),
                        ),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(c(th::TEXT_MUTED))
                        .child("Only a link is saved. If the file moves, Pocket asks you to relocate it."),
                )
                .into_any_element(),
        }
    }

    fn render_category(&self, cx: &mut Context<Self>) -> AnyElement {
        let typed = self.category.read(cx).value().trim().to_string();
        let all = store(cx).read(cx).pocket_categories();
        let shown: Vec<String> = all
            .iter()
            .filter(|c| typed.is_empty() || c.to_lowercase().contains(&typed.to_lowercase()))
            .cloned()
            .collect();
        let exact = all.iter().any(|c| c.eq_ignore_ascii_case(&typed));

        let chevron = div()
            .id("cat-toggle")
            .cursor_pointer()
            .text_color(c(th::TEXT_DIM))
            .hover(|d| d.text_color(c(th::TEXT)))
            .child(Icon::new(IconName::ChevronDown).size(px(15.)))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                let just_closed = this.categories_closed_at.is_some_and(|t| t.elapsed() < Duration::from_millis(250));
                this.categories_open = !this.categories_open && !just_closed;
                cx.notify();
            }));

        let mut field = div().relative().child(Input::new(&self.category).id("pocket-category").suffix(chevron));
        if self.categories_open {
            let mut list = v_flex()
                .id("cat-list")
                .occlude()
                .w(px(432.))
                .max_h(px(220.))
                .overflow_y_scroll()
                .py_1()
                .bg(c(th::COLUMN))
                .border_1()
                .border_color(c(th::BORDER))
                .shadow_lg()
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    if this.categories_open {
                        this.categories_open = false;
                        this.categories_closed_at = Some(Instant::now());
                        cx.notify();
                    }
                }));
            for (i, cat) in shown.into_iter().enumerate() {
                let on = cat.eq_ignore_ascii_case(&typed);
                list = list.child(
                    h_flex()
                        .id(SharedString::from(format!("cat-{i}")))
                        .h(px(32.))
                        .px_3()
                        .text_size(px(13.))
                        .cursor_pointer()
                        .when(on, |d| d.bg(c(th::WORKSPACE)))
                        .hover(|d| d.bg(c(th::WORKSPACE)))
                        .child(div().flex_1().child(cat.clone()))
                        .when(on, |d| d.child(Icon::new(IconName::Check).size(px(14.))))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.category.update(cx, |i, cx| i.set_value(cat.clone(), window, cx));
                            this.categories_open = false;
                            cx.notify();
                        })),
                );
            }
            let hint = if all.is_empty() && typed.is_empty() {
                "No categories yet. Type a name to create one.".to_string()
            } else if !typed.is_empty() && !exact {
                format!("\"{typed}\" will be a new category")
            } else {
                "Type a new name to create a category".to_string()
            };
            list = list.child(
                div()
                    .mt_1()
                    .pt_2()
                    .px_3()
                    .pb_1()
                    .border_t_1()
                    .border_color(c(th::WORKSPACE))
                    .text_size(px(11.))
                    .text_color(c(th::TEXT_MUTED))
                    .child(hint),
            );
            // Above the modal's own overlay layer (2), or it is drawn behind it.
            field = field.child(
                div()
                    .absolute()
                    .top(px(44.))
                    .left_0()
                    .child(deferred(anchored().snap_to_window_with_margin(px(8.)).child(list)).with_priority(5)),
            );
        }
        field.into_any_element()
    }
}

/// 100000 → "100,000".
fn group_digits(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

impl Render for PocketModal {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let heading = if self.editing.is_some() { "Edit item" } else { "Add to Pocket" };
        let save_label = if self.editing.is_some() { "Save" } else { "Add to Pocket" };
        let kind_switch = self.render_kind_switch(cx);
        let content = self.render_content_field(cx);
        let category = self.render_category(cx);

        v_flex()
            .id("pocket-modal")
            .track_focus(&self.focus)
            .occlude()
            .w(px(480.))
            .p(px(24.))
            .gap(px(16.))
            .bg(c(th::BG))
            .border_1()
            .border_color(c(th::BORDER))
            .shadow_lg()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    if this.categories_open {
                        this.categories_open = false;
                        cx.notify();
                    } else {
                        cx.emit(PocketModalEvent::Close(None));
                    }
                }
            }))
            .child(
                h_flex()
                    .justify_between()
                    .child(div().text_size(px(20.)).font_weight(FontWeight::BOLD).child(heading))
                    .child(
                        div()
                            .id("pocket-modal-close")
                            .cursor_pointer()
                            .text_color(c(th::TEXT_DIM))
                            .hover(|d| d.text_color(c(th::TEXT)))
                            .child(Icon::new(IconName::X).size(px(18.)))
                            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(PocketModalEvent::Close(None)))),
                    ),
            )
            .child(kind_switch)
            .child(content)
            .child(
                v_flex()
                    .gap_1p5()
                    .child(Self::field_label(
                        "Name",
                        Some(if self.kind == PocketKind::File {
                            "Required  ·  filled from the file name"
                        } else {
                            "Required"
                        }),
                    ))
                    .child(Input::new(&self.name).id("pocket-name")),
            )
            .child(
                v_flex()
                    .gap_1p5()
                    .child(Self::field_label("Description", Some("Optional")))
                    .child(Input::new(&self.description).id("pocket-description")),
            )
            .child(v_flex().gap_1p5().child(Self::field_label("Category", Some("Optional"))).child(category))
            .child(
                h_flex()
                    .gap_2()
                    .pt_1()
                    .child(
                        div()
                            .flex_1()
                            .when_some(self.error.clone(), |d, e| d.text_xs().text_color(c(th::ORANGE)).child(e)),
                    )
                    .child(
                        dark_button("pocket-cancel", "Cancel")
                            .bg(c(th::WORKSPACE))
                            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(PocketModalEvent::Close(None)))),
                    )
                    .child(
                        primary_button("pocket-save", save_label)
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.save(window, cx))),
                    ),
            )
    }
}

impl Focusable for PocketModal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::group_digits;

    #[test]
    fn groups_thousands() {
        assert_eq!(group_digits(0), "0");
        assert_eq!(group_digits(1284), "1,284");
        assert_eq!(group_digits(100_000), "100,000");
    }
}

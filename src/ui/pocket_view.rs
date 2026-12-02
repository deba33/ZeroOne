//! Pocket tab: saved links, texts and local file shortcuts, newest first, with
//! type and category filters, search, and a detail panel. File items only
//! store a path; a file that can't be found turns orange with Relocate /
//! Remove. Links open in the browser; ZeroOne never fetches them.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use chrono::{Datelike, Duration as ChronoDuration};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::pocket_modal::{PocketModal, PocketModalEvent};
use super::theme::{self as th, c};
use super::{dark_button, overlay, primary_button};
use crate::model::{PocketItem, PocketKind, char_count, short_url, to_local, today};
use crate::store::{Store, store};

pub struct PocketView {
    store: Entity<Store>,
    focus: FocusHandle,
    kind_filter: Option<PocketKind>,
    category_filter: Option<String>,
    categories_open: bool,
    categories_closed_at: Option<Instant>,
    search: Entity<InputState>,
    selected: Option<String>,
    modal: Option<Entity<PocketModal>>,
    confirm_delete: Option<String>,
    /// File items whose path doesn't exist (checked off the UI thread).
    missing: HashSet<String>,
    _subs: Vec<Subscription>,
    _modal_sub: Option<Subscription>,
    _task: Option<Task<()>>,
}

fn kind_icon(kind: PocketKind) -> IconName {
    match kind {
        PocketKind::Link => IconName::Link,
        PocketKind::Text => IconName::FileText,
        PocketKind::File => IconName::File,
    }
}

/// "TODAY · 2 DEC", "YESTERDAY · 1 DEC", "NOVEMBER 2026".
fn group_title(item: &PocketItem) -> String {
    let d = to_local(item.created_at).date_naive();
    let today = today();
    if d == today {
        format!("TODAY  ·  {}", d.format("%-d %b").to_string().to_uppercase())
    } else if d == today - ChronoDuration::days(1) {
        format!("YESTERDAY  ·  {}", d.format("%-d %b").to_string().to_uppercase())
    } else {
        d.format("%B %Y").to_string().to_uppercase()
    }
}

/// "10:42" today or yesterday, "28 Nov" this year, else "28 Nov 2025".
fn when_label(item: &PocketItem) -> String {
    let t = to_local(item.created_at);
    let today = today();
    let d = t.date_naive();
    if d >= today - ChronoDuration::days(1) {
        t.format("%H:%M").to_string()
    } else if d.year() == today.year() {
        t.format("%-d %b").to_string()
    } else {
        t.format("%-d %b %Y").to_string()
    }
}

/// The second line of a row: URL, character count or path.
fn summary(item: &PocketItem) -> String {
    match item.kind {
        PocketKind::Link => short_url(&item.content),
        PocketKind::Text => format!("{} characters", group(char_count(&item.content))),
        PocketKind::File => item.content.clone(),
    }
}

fn group(n: usize) -> String {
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

fn chip(text: String, bg: u32, fg: u32) -> Div {
    h_flex().h(px(20.)).px(px(8.)).flex_shrink_0().bg(c(bg)).text_size(px(11.)).text_color(c(fg)).child(text)
}

fn small_button(id: SharedString, label: &'static str) -> Stateful<Div> {
    h_flex()
        .id(id)
        .h(px(28.))
        .px(px(12.))
        .flex_shrink_0()
        .bg(c(th::WORKSPACE))
        .hover(|d| d.bg(c(th::BORDER)))
        .cursor_pointer()
        .text_size(px(12.))
        .child(label)
}

impl PocketView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let store = store(cx);
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search Pocket"));
        let subs = vec![
            cx.observe(&store, |_, _, cx| cx.notify()),
            cx.subscribe_in(&search, window, |_, _, ev: &InputEvent, _, cx| {
                if let InputEvent::Change = ev {
                    cx.notify();
                }
            }),
        ];
        let mut this = Self {
            store,
            focus: cx.focus_handle(),
            kind_filter: None,
            category_filter: None,
            categories_open: false,
            categories_closed_at: None,
            search,
            selected: None,
            modal: None,
            confirm_delete: None,
            missing: HashSet::new(),
            _subs: subs,
            _modal_sub: None,
            _task: None,
        };
        this.check_files(cx);
        this
    }

    /// The tab was opened: look for moved or deleted files again.
    pub fn shown(&mut self, cx: &mut Context<Self>) {
        self.check_files(cx);
    }

    /// Check every file item's path off the UI thread (a network path can be slow).
    fn check_files(&mut self, cx: &mut Context<Self>) {
        let files: Vec<(String, String)> = self
            .store
            .read(cx)
            .pocket
            .iter()
            .filter(|p| p.kind == PocketKind::File)
            .map(|p| (p.id.clone(), p.content.clone()))
            .collect();
        let check = cx.background_executor().spawn(async move {
            files.into_iter().filter(|(_, p)| !Path::new(p).exists()).map(|(id, _)| id).collect::<HashSet<_>>()
        });
        self._task = Some(cx.spawn(async move |this, cx| {
            let missing = check.await;
            let _ = this.update(cx, |this, cx| {
                this.missing = missing;
                cx.notify();
            });
        }));
    }

    // ---------------------------------------------------------------- actions

    fn open_modal(&mut self, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let existing = id.and_then(|id| self.store.read(cx).pocket_item(&id).cloned());
        let modal = cx.new(|cx| PocketModal::new(existing.as_ref(), window, cx));
        self._modal_sub = Some(cx.subscribe(&modal, |this, _, ev: &PocketModalEvent, cx| match ev {
            PocketModalEvent::Close(saved) => {
                if let Some(id) = saved {
                    this.selected = Some(id.clone());
                }
                this.modal = None;
                this._modal_sub = None;
                this.check_files(cx);
                cx.notify();
            }
        }));
        self.modal = Some(modal);
        cx.notify();
    }

    fn flash(&self, msg: impl Into<SharedString>, cx: &mut Context<Self>) {
        let msg = msg.into();
        self.store.update(cx, |s, cx| {
            s.set_flash(msg);
            cx.notify();
        });
    }

    fn open_item(&mut self, item: &PocketItem, cx: &mut Context<Self>) {
        match item.kind {
            PocketKind::Link => cx.open_url(&item.content),
            PocketKind::File => {
                if Path::new(&item.content).exists() {
                    cx.open_with_system(Path::new(&item.content));
                } else {
                    self.missing.insert(item.id.clone());
                    self.flash("File not found. Relocate it or remove it from Pocket.", cx);
                    cx.notify();
                }
            }
            PocketKind::Text => {}
        }
    }

    fn show_in_folder(&mut self, item: &PocketItem, cx: &mut Context<Self>) {
        if Path::new(&item.content).exists() {
            cx.reveal_path(Path::new(&item.content));
        } else {
            self.missing.insert(item.id.clone());
            cx.notify();
        }
    }

    fn copy(&self, text: String, what: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.flash(format!("Copied {what}"), cx);
    }

    /// Pick the file again for an item whose file moved.
    fn relocate(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Relocate".into()),
        });
        self._task = Some(cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update(cx, |this, cx| this.relocated(&id, path, cx));
            }
        }));
    }

    fn relocated(&mut self, id: &str, path: PathBuf, cx: &mut Context<Self>) {
        let Some(mut item) = self.store.read(cx).pocket_item(id).cloned() else { return };
        item.content = path.display().to_string();
        self.store.update(cx, |s, cx| s.save_pocket(item, cx));
        self.missing.remove(id);
        self.flash("File relocated", cx);
        self.check_files(cx);
    }

    fn close_categories(&mut self, cx: &mut Context<Self>) {
        if self.categories_open {
            self.categories_open = false;
            self.categories_closed_at = Some(Instant::now());
            cx.notify();
        }
    }

    /// Items passing the type, category and search filters (newest first).
    fn visible(&self, cx: &App) -> Vec<PocketItem> {
        let query = self.search.read(cx).value().trim().to_string();
        self.store
            .read(cx)
            .pocket
            .iter()
            .filter(|p| self.kind_filter.is_none_or(|k| p.kind == k))
            .filter(|p| self.category_filter.as_ref().is_none_or(|cat| p.category.eq_ignore_ascii_case(cat)))
            .filter(|p| query.is_empty() || p.matches(&query))
            .cloned()
            .collect()
    }

    // ---------------------------------------------------------------- toolbar

    fn render_toolbar(&self, shown: usize, cx: &mut Context<Self>) -> AnyElement {
        let (total, counts, categories) = {
            let s = self.store.read(cx);
            let count = |k: PocketKind| s.pocket.iter().filter(|p| p.kind == k).count();
            (s.pocket.len(), PocketKind::ALL.map(count), s.pocket_categories())
        };

        let add = h_flex()
            .id("add-pocket")
            .h(px(36.))
            .pl(px(14.))
            .pr(px(16.))
            .gap_2()
            .flex_shrink_0()
            .bg(c(th::ACCENT))
            .hover(|d| d.bg(c(th::ACCENT_HOVER)))
            .cursor_pointer()
            .text_sm()
            .font_weight(FontWeight::BOLD)
            .child(Icon::new(IconName::Plus).size(px(14.)))
            .child("Add to Pocket")
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.open_modal(None, window, cx)));

        let segment = |id: &'static str, label: &'static str, n: usize, filter: Option<PocketKind>, on: bool| {
            h_flex()
                .id(id)
                .h_full()
                .px(px(14.))
                .gap(px(6.))
                .cursor_pointer()
                .bg(c(if on { th::ACCENT } else { th::BG }))
                .when(!on, |d| d.hover(|d| d.bg(c(0x4A4A4A))))
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(c(if on { th::TEXT } else { th::TEXT_DIM }))
                        .when(on, |d| d.font_weight(FontWeight::BOLD))
                        .child(label),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(c(if on { th::TEXT } else { th::TEXT_MUTED }))
                        .child(n.to_string()),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.kind_filter = filter;
                    cx.notify();
                }))
        };
        let mut types = h_flex().h(px(36.)).flex_shrink_0().child(segment(
            "pf-all",
            "All",
            total,
            None,
            self.kind_filter.is_none(),
        ));
        for (i, kind) in PocketKind::ALL.into_iter().enumerate() {
            let id = match kind {
                PocketKind::Link => "pf-link",
                PocketKind::Text => "pf-text",
                PocketKind::File => "pf-file",
            };
            types = types.child(segment(id, kind.plural(), counts[i], Some(kind), self.kind_filter == Some(kind)));
        }

        let cat_label = self.category_filter.clone().unwrap_or_else(|| "All categories".into());
        let category =
            div()
                .relative()
                .flex_shrink_0()
                .child(
                    h_flex()
                        .id("pocket-cat-filter")
                        .h(px(36.))
                        .pl(px(14.))
                        .pr(px(12.))
                        .gap(px(20.))
                        .bg(c(th::BG))
                        .hover(|d| d.bg(c(0x4A4A4A)))
                        .cursor_pointer()
                        .child(div().max_w(px(160.)).truncate().text_size(px(13.)).child(cat_label))
                        .child(Icon::new(IconName::ChevronDown).size(px(14.)).text_color(c(th::TEXT_DIM)))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            let just_closed =
                                this.categories_closed_at.is_some_and(|t| t.elapsed() < Duration::from_millis(250));
                            this.categories_open = !this.categories_open && !just_closed;
                            cx.notify();
                        })),
                )
                .when(self.categories_open, |d| {
                    let mut list = v_flex()
                        .id("pocket-cat-list")
                        .occlude()
                        .w(px(220.))
                        .max_h(px(300.))
                        .overflow_y_scroll()
                        .p_1()
                        .bg(c(th::BG))
                        .border_1()
                        .border_color(c(th::BORDER))
                        .shadow_lg()
                        .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_categories(cx)));
                    let options = std::iter::once(None).chain(categories.iter().cloned().map(Some));
                    for (i, opt) in options.enumerate() {
                        let on = opt == self.category_filter;
                        let label = opt.clone().unwrap_or_else(|| "All categories".into());
                        list = list.child(
                            h_flex()
                                .id(SharedString::from(format!("pcat-{i}")))
                                .h(px(32.))
                                .px(px(10.))
                                .gap_2()
                                .text_sm()
                                .cursor_pointer()
                                .when(on, |d| d.bg(c(th::WORKSPACE)))
                                .hover(|d| d.bg(c(th::WORKSPACE)))
                                .child(div().flex_1().truncate().child(label))
                                .when(on, |d| d.child(Icon::new(IconName::Check).size(px(14.))))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.category_filter = opt.clone();
                                    this.close_categories(cx);
                                })),
                        );
                    }
                    if categories.is_empty() {
                        list = list.child(
                            div()
                                .px(px(10.))
                                .py_2()
                                .text_xs()
                                .text_color(c(th::TEXT_MUTED))
                                .child("No categories yet. Add one when you save an item."),
                        );
                    }
                    d.child(
                        div().absolute().top(px(40.)).left_0().child(
                            deferred(anchored().snap_to_window_with_margin(px(8.)).child(list)).with_priority(3),
                        ),
                    )
                });

        let has_query = !self.search.read(cx).value().is_empty();
        let search_suffix: AnyElement = if has_query {
            div()
                .id("pocket-search-clear")
                .cursor_pointer()
                .text_color(c(th::TEXT_MUTED))
                .hover(|d| d.text_color(c(th::TEXT)))
                .child(Icon::new(IconName::X).size(px(13.)))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.search.update(cx, |i, cx| i.set_value("", window, cx));
                    cx.notify();
                }))
                .into_any_element()
        } else {
            div().text_size(px(11.)).text_color(c(th::BORDER)).child("Ctrl+F").into_any_element()
        };
        let status = if shown == total {
            format!("{total} item{}  ·  newest first", if total == 1 { "" } else { "s" })
        } else {
            format!("{shown} of {total} shown")
        };

        h_flex()
            .gap_3()
            .child(add)
            .child(types)
            .child(category)
            .child(div().flex_1())
            .child(div().flex_shrink_0().text_size(px(13.)).text_color(c(th::TEXT_MUTED)).child(status))
            .child(
                div().w(px(280.)).flex_shrink_0().child(
                    Input::new(&self.search)
                        .id("pocket-search")
                        .h(px(36.))
                        .bg(c(th::BG))
                        .prefix(Icon::new(IconName::Search).size(px(14.)).text_color(c(th::TEXT_DIM)))
                        .suffix(search_suffix),
                ),
            )
            .into_any_element()
    }

    // ---------------------------------------------------------------- list

    fn render_row(&self, item: &PocketItem, selected: bool, cx: &mut Context<Self>) -> AnyElement {
        let missing = item.kind == PocketKind::File && self.missing.contains(&item.id);
        let icon_box = div().size(px(36.)).flex_shrink_0().flex().items_center().justify_center().bg(c(th::BG)).child(
            if missing {
                Icon::new(IconName::TriangleAlert).size(px(15.)).text_color(c(th::ORANGE))
            } else {
                Icon::new(kind_icon(item.kind)).size(px(15.)).text_color(c(if selected {
                    th::ACCENT
                } else {
                    th::TEXT_DIM
                }))
            },
        );

        let second: AnyElement = if missing {
            div()
                .min_w_0()
                .truncate()
                .text_size(px(12.))
                .text_color(c(th::ORANGE))
                .child(format!("File not found  ·  {}", item.content))
                .into_any_element()
        } else {
            h_flex()
                .min_w_0()
                .gap(px(6.))
                .text_size(px(12.))
                .when(!item.description.is_empty(), |d| {
                    d.child(
                        div()
                            .flex_shrink_0()
                            .max_w(px(260.))
                            .truncate()
                            .text_color(c(th::TEXT_DIM))
                            .child(item.description.clone()),
                    )
                    .child(div().text_color(c(th::TEXT_MUTED)).child("·"))
                })
                .child(div().min_w_0().truncate().text_color(c(th::TEXT_MUTED)).child(summary(item)))
                .into_any_element()
        };

        let (id_sel, id_reloc, id_rm) = (item.id.clone(), item.id.clone(), item.id.clone());
        h_flex()
            .id(SharedString::from(format!("pocket-{}", item.id)))
            .h(px(58.))
            .flex_shrink_0()
            .px_3()
            .gap_3()
            .cursor_pointer()
            .when(selected, |d| d.bg(c(th::WORKSPACE)))
            .when(!selected, |d| d.hover(|d| d.bg(c(0x333333))))
            .child(icon_box)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(4.))
                    .child(div().truncate().text_size(px(14.)).font_weight(FontWeight::BOLD).child(item.name.clone()))
                    .child(second),
            )
            .when(missing, |d| {
                d.child(small_button(SharedString::from(format!("reloc-{}", item.id)), "Relocate…").on_click(
                    cx.listener(move |this, _: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.relocate(id_reloc.clone(), window, cx);
                    }),
                ))
                .child(
                    small_button(SharedString::from(format!("rm-{}", item.id)), "Remove").on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.confirm_delete = Some(id_rm.clone());
                            cx.notify();
                        },
                    )),
                )
            })
            .when(!item.category.is_empty(), |d| {
                d.child(chip(
                    item.category.clone(),
                    if selected { th::BORDER } else { th::WORKSPACE },
                    if selected { th::TEXT } else { th::TEXT_DIM },
                ))
            })
            .child(
                h_flex()
                    .w(px(64.))
                    .flex_shrink_0()
                    .justify_end()
                    .text_size(px(12.))
                    .text_color(c(if selected { th::TEXT_DIM } else { th::TEXT_MUTED }))
                    .child(when_label(item)),
            )
            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                this.selected = Some(id_sel.clone());
                if ev.click_count() >= 2 {
                    this.open_modal(Some(id_sel.clone()), window, cx);
                }
                cx.notify();
            }))
            .into_any_element()
    }

    fn render_list(
        &self,
        items: &[PocketItem],
        selected: Option<&str>,
        total: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut list = v_flex().gap(px(2.));
        if items.is_empty() {
            let (title, hint) = if total == 0 {
                ("Your Pocket is empty", "Save links, texts and shortcuts to local files with + Add to Pocket.")
            } else {
                ("Nothing matches", "Try another search, type or category.")
            };
            list = list.child(
                v_flex()
                    .py_8()
                    .items_center()
                    .gap_1()
                    .child(div().text_base().font_weight(FontWeight::BOLD).child(title))
                    .child(div().text_sm().text_color(c(th::TEXT_MUTED)).child(hint)),
            );
        }
        let mut last: Option<String> = None;
        for item in items {
            let title = group_title(item);
            if last.as_ref() != Some(&title) {
                list = list.child(
                    div()
                        .h(px(30.))
                        .flex_shrink_0()
                        .px_3()
                        .pb(px(6.))
                        .flex()
                        .items_end()
                        .text_size(px(11.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(c(th::TEXT_MUTED))
                        .child(title.clone()),
                );
                last = Some(title);
            }
            list = list.child(self.render_row(item, selected == Some(item.id.as_str()), cx));
        }
        div()
            .id("pocket-list")
            .flex_1()
            .min_w_0()
            .h_full()
            .px_2()
            .pt_1()
            .pb_2()
            .bg(c(th::COLUMN))
            .overflow_y_scroll()
            .child(list)
            .into_any_element()
    }

    // ---------------------------------------------------------------- detail

    fn render_detail(&self, item: Option<&PocketItem>, cx: &mut Context<Self>) -> AnyElement {
        let panel = v_flex().w(px(468.)).flex_shrink_0().h_full().p(px(20.)).gap(px(14.)).bg(c(th::COLUMN));
        let Some(item) = item.cloned() else {
            return panel
                .items_center()
                .justify_center()
                .child(div().text_sm().text_color(c(th::TEXT_MUTED)).child("Select an item to see it here."))
                .into_any_element();
        };
        let missing = item.kind == PocketKind::File && self.missing.contains(&item.id);
        let icon_btn = |id: &'static str, icon: IconName| {
            div()
                .id(id)
                .size(px(30.))
                .flex()
                .items_center()
                .justify_center()
                .bg(c(th::BG))
                .text_color(c(th::TEXT_DIM))
                .hover(|d| d.text_color(c(th::TEXT)).bg(c(0x4A4A4A)))
                .cursor_pointer()
                .child(Icon::new(icon).size(px(14.)))
        };
        let (id_edit, id_del) = (item.id.clone(), item.id.clone());
        let top = h_flex()
            .justify_between()
            .child(
                h_flex()
                    .h(px(24.))
                    .px(px(8.))
                    .gap(px(6.))
                    .bg(c(th::BG))
                    .text_size(px(12.))
                    .text_color(c(th::TEXT_DIM))
                    .child(Icon::new(kind_icon(item.kind)).size(px(12.)))
                    .child(item.kind.label()),
            )
            .child(
                h_flex()
                    .gap(px(6.))
                    .child(icon_btn("pd-edit", IconName::Pencil).on_click(cx.listener(
                        move |this, _: &ClickEvent, window, cx| this.open_modal(Some(id_edit.clone()), window, cx),
                    )))
                    .child(icon_btn("pd-delete", IconName::Trash).on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            this.confirm_delete = Some(id_del.clone());
                            cx.notify();
                        },
                    ))),
            );

        let added = to_local(item.created_at);
        let added = if added.date_naive() == today() {
            format!("Added today, {}", added.format("%H:%M"))
        } else {
            format!("Added {}", added.format("%a %-d %b %Y, %H:%M"))
        };
        let extra = match item.kind {
            PocketKind::Text => format!("  ·  {} characters", group(char_count(&item.content))),
            _ => String::new(),
        };
        let heading = v_flex()
            .gap(px(6.))
            .child(div().text_size(px(20.)).font_weight(FontWeight::BOLD).child(item.name.clone()))
            .when(!item.description.is_empty(), |d| {
                d.child(div().text_size(px(13.)).text_color(c(th::TEXT_DIM)).child(item.description.clone()))
            })
            .child(
                h_flex()
                    .gap(px(10.))
                    .when(!item.category.is_empty(), |d| {
                        d.child(chip(item.category.clone(), th::WORKSPACE, th::TEXT_DIM))
                    })
                    .child(div().text_size(px(12.)).text_color(c(th::TEXT_MUTED)).child(format!("{added}{extra}"))),
            );

        let content = div()
            .id("pocket-content")
            .flex_1()
            .min_h_0()
            .p(px(14.))
            .bg(c(th::BG))
            .overflow_y_scroll()
            .text_size(px(13.))
            .line_height(rems(1.6))
            .child(match item.kind {
                PocketKind::Text => div().child(item.content.clone()),
                PocketKind::Link => div().text_color(c(0xB9A2FA)).child(item.content.clone()),
                PocketKind::File => v_flex().gap_2().child(div().child(item.content.clone())).child(
                    div().text_size(px(12.)).text_color(c(if missing { th::ORANGE } else { th::TEXT_MUTED })).child(
                        if missing {
                            "File not found. It may have been moved, renamed or deleted."
                        } else {
                            "Only this link is saved; the file stays where it is."
                        },
                    ),
                ),
            });

        let footer =
            match (item.kind, missing) {
                (PocketKind::Text, _) => {
                    let text = item.content.clone();
                    h_flex().gap_2().child(
                        primary_button("pd-copy", "Copy text").child(Icon::new(IconName::Copy).size(px(14.))).on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| this.copy(text.clone(), "text", cx)),
                        ),
                    )
                }
                (PocketKind::Link, _) => {
                    let (open, url) = (item.clone(), item.content.clone());
                    h_flex()
                        .gap_2()
                        .child(
                            primary_button("pd-open", "Open in browser")
                                .child(Icon::new(IconName::ExternalLink).size(px(14.)))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.open_item(&open, cx))),
                        )
                        .child(dark_button("pd-copy-link", "Copy link").bg(c(th::WORKSPACE)).on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| this.copy(url.clone(), "link", cx)),
                        ))
                }
                (PocketKind::File, false) => {
                    let (open, reveal) = (item.clone(), item.clone());
                    h_flex()
                        .gap_2()
                        .child(
                            primary_button("pd-open-file", "Open")
                                .child(Icon::new(IconName::ExternalLink).size(px(14.)))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.open_item(&open, cx))),
                        )
                        .child(
                            dark_button("pd-reveal", "Show in folder")
                                .bg(c(th::WORKSPACE))
                                .child(Icon::new(IconName::FolderOpen).size(px(14.)))
                                .on_click(
                                    cx.listener(move |this, _: &ClickEvent, _, cx| this.show_in_folder(&reveal, cx)),
                                ),
                        )
                }
                (PocketKind::File, true) => {
                    let (id_reloc, id_rm) = (item.id.clone(), item.id.clone());
                    h_flex()
                        .gap_2()
                        .child(primary_button("pd-relocate", "Relocate…").on_click(cx.listener(
                            move |this, _: &ClickEvent, window, cx| this.relocate(id_reloc.clone(), window, cx),
                        )))
                        .child(dark_button("pd-remove", "Remove").bg(c(th::WORKSPACE)).on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                this.confirm_delete = Some(id_rm.clone());
                                cx.notify();
                            },
                        )))
                }
            };

        panel.child(top).child(heading).child(content).child(footer).into_any_element()
    }

    fn render_confirm_delete(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = self.confirm_delete.clone()?;
        let (name, kind) = {
            let s = self.store.read(cx);
            let p = s.pocket_item(&id)?;
            (p.name.clone(), p.kind)
        };
        let what = match kind {
            PocketKind::File => "Only the shortcut is removed; the file itself isn't touched.",
            _ => "This can't be undone.",
        };
        let dialog = v_flex()
            .id("pocket-delete")
            .occlude()
            .w(px(420.))
            .p(px(24.))
            .gap_4()
            .bg(c(th::BG))
            .border_1()
            .border_color(c(th::BORDER))
            .shadow_lg()
            .child(div().text_size(px(20.)).font_weight(FontWeight::BOLD).child("Remove from Pocket?"))
            .child(div().text_sm().text_color(c(th::TEXT_DIM)).child(format!("\"{name}\" will be removed. {what}")))
            .child(
                h_flex()
                    .gap_2()
                    .justify_end()
                    .child(dark_button("pdel-cancel", "Cancel").bg(c(th::WORKSPACE)).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| {
                            this.confirm_delete = None;
                            cx.notify();
                        },
                    )))
                    .child(primary_button("pdel-ok", "Remove").on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            this.confirm_delete = None;
                            if this.selected.as_deref() == Some(id.as_str()) {
                                this.selected = None;
                            }
                            this.missing.remove(&id);
                            let id = id.clone();
                            this.store.update(cx, |s, cx| s.delete_pocket(&id, cx));
                        },
                    ))),
            );
        Some(overlay(window, dialog).into_any_element())
    }
}

impl Render for PocketView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let items = self.visible(cx);
        let total = self.store.read(cx).pocket.len();
        // the selected item, or the newest one shown
        let selected =
            self.selected.as_ref().and_then(|id| items.iter().find(|p| &p.id == id)).or(items.first()).cloned();
        let selected_id = selected.as_ref().map(|p| p.id.clone());

        let toolbar = self.render_toolbar(items.len(), cx);
        let list = self.render_list(&items, selected_id.as_deref(), total, cx);
        let detail = self.render_detail(selected.as_ref(), cx);
        let confirm = self.render_confirm_delete(window, cx);
        let modal = self.modal.clone();

        v_flex()
            .id("pocket-page")
            .track_focus(&self.focus)
            .size_full()
            .pt_4()
            .px_5()
            .pb(px(12.))
            .gap_4()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                let k = &ev.keystroke;
                if k.key == "escape" {
                    if this.confirm_delete.take().is_some() {
                        cx.notify();
                    } else {
                        this.close_categories(cx);
                    }
                } else if k.modifiers.control && k.key == "f" {
                    this.search.update(cx, |i, cx| i.focus(window, cx));
                }
            }))
            .child(toolbar)
            .child(h_flex().flex_1().min_h_0().gap_3().items_stretch().child(list).child(detail))
            .children(confirm)
            .when_some(modal, |d, m| d.child(overlay(window, m)))
    }
}

impl Focusable for PocketView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::{group, summary};
    use crate::model::{PocketItem, PocketKind};

    #[test]
    fn row_summaries() {
        assert_eq!(summary(&PocketItem::new(PocketKind::Link, "x", "https://gpui.rs/")), "gpui.rs");
        assert_eq!(summary(&PocketItem::new(PocketKind::Text, "x", "a".repeat(1284))), "1,284 characters");
        assert_eq!(summary(&PocketItem::new(PocketKind::File, "x", r"D:\a.pdf")), r"D:\a.pdf");
        assert_eq!(group(100_000), "100,000");
    }
}

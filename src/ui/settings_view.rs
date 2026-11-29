//! Settings: general toggles and backup export / import. Uses the app's own
//! flat controls (purple accent, square switch) rather than the component
//! library's Button/Switch, which don't follow the theme here.

use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::theme::{self as th, c};
use super::{card, muted, page_header};
use crate::export::Backup;
use crate::model::{Settings, to_local};
use crate::store::{Store, store};

#[derive(Clone, Copy)]
enum Look {
    Primary,
    Dark,
    Danger,
    Ghost,
}

/// Flat 36px button with an optional leading icon.
fn button(id: &'static str, icon: Option<IconName>, label: &'static str, look: Look) -> Stateful<Div> {
    let (bg, hover, fg) = match look {
        Look::Primary => (Some(th::ACCENT), th::ACCENT_HOVER, th::TEXT),
        Look::Dark => (Some(th::BG), 0x4A4A4A, th::TEXT),
        Look::Danger => (Some(0x7A1F1C), 0x93302B, th::TEXT),
        Look::Ghost => (None, th::WORKSPACE, th::TEXT_DIM),
    };
    h_flex()
        .id(id)
        .h(px(36.))
        .px_4()
        .gap_2()
        .cursor_pointer()
        .text_sm()
        .text_color(c(fg))
        .when_some(bg, |d, bg| d.bg(c(bg)))
        .when(matches!(look, Look::Primary), |d| d.font_weight(FontWeight::BOLD))
        .hover(move |d| d.bg(c(hover)).text_color(c(th::TEXT)))
        .when_some(icon, |d, i| d.child(Icon::new(i).size(px(15.))))
        .child(label)
}

/// The square on/off switch used across the app.
fn switch(on: bool) -> Div {
    div()
        .w(px(34.))
        .h(px(18.))
        .p(px(2.))
        .flex()
        .items_center()
        .flex_shrink_0()
        .bg(c(if on { th::ACCENT } else { th::BORDER }))
        .when(on, |d| d.justify_end())
        .child(div().size(px(14.)).bg(c(if on { th::TEXT } else { th::TEXT_DIM })))
}

pub struct SettingsView {
    store: Entity<Store>,
    _sub: Subscription,
}

impl SettingsView {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        let store = store(cx);
        Self { _sub: cx.observe(&store, |_, _, cx| cx.notify()), store }
    }

    fn toggle(
        &self,
        id: &'static str,
        label: &'static str,
        hint: &'static str,
        checked: bool,
        set: fn(&mut Settings, bool),
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        h_flex()
            .id(id)
            .justify_between()
            .gap_4()
            .cursor_pointer()
            .child(v_flex().child(div().text_sm().child(label)).child(muted(hint, cx).text_xs()))
            .child(switch(checked))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.store.update(cx, |s, cx| s.update_settings(cx, |st| set(st, !checked)));
            }))
    }

    fn export(&mut self, cx: &mut Context<Self>) {
        let dir = directories::UserDirs::new()
            .and_then(|u| u.document_dir().map(|d| d.to_path_buf()))
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        let rx = cx.prompt_for_new_path(&dir, Some(&Backup::default_file_name()));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = rx.await {
                let _ = this.update(cx, |this, cx| this.store.update(cx, |s, cx| s.export_to(path, cx)));
            }
        })
        .detach();
    }

    fn import(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update(cx, |this, cx| this.store.update(cx, |s, cx| s.load_import(path, cx)));
            }
        })
        .detach();
    }

    fn render_import_confirm(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let s = self.store.read(cx);
        let (path, b) = s.pending_import.as_ref()?;
        let summary = format!(
            "{} — {} tasks, {} subtasks, {} reminders, {} pomodoro sessions (exported {})",
            path.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default(),
            b.todos.len(),
            b.subtasks.len(),
            b.reminders.len(),
            b.pomodoro_sessions.len(),
            to_local(b.exported_at).format("%d %b %Y %H:%M"),
        );
        Some(
            v_flex()
                .gap_2()
                .p_3()
                .border_1()
                .border_color(c(th::ACCENT))
                .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child("Import this backup?"))
                .child(muted(summary, cx))
                .child(muted(
                    "Merge keeps your current data and adds/updates from the file (newer edits win). \
                     Replace wipes current data first (a .bak copy of the database is saved).",
                    cx,
                ))
                .child(
                    h_flex()
                        .gap_2()
                        .pt_1()
                        .child(button("imp-merge", None, "Merge", Look::Primary).on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| this.store.update(cx, |s, cx| s.confirm_import(false, cx)),
                        )))
                        .child(button("imp-replace", None, "Replace all", Look::Danger).on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| this.store.update(cx, |s, cx| s.confirm_import(true, cx)),
                        )))
                        .child(button("imp-cancel", None, "Cancel", Look::Ghost).on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| this.store.update(cx, |s, cx| s.cancel_import(cx)),
                        ))),
                ),
        )
    }
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let st = self.store.read(cx).settings.clone();
        let data_path = self.store.read(cx).data_path();
        let has_tray = self.store.read(cx).has_tray();

        // Timer settings live in the Pomodoro tab.
        let general = card(cx)
            .child(div().font_weight(FontWeight::SEMIBOLD).child("General"))
            .child(self.toggle(
                "sound",
                "Notification sound",
                "Play a sound with reminders and timer alerts",
                st.sound,
                |s, v| s.sound = v,
                cx,
            ))
            .child(self.toggle(
                "startup",
                "Start with Windows",
                "Launch quietly into the tray when you sign in",
                st.start_with_windows,
                |s, v| s.start_with_windows = v,
                cx,
            ))
            .when(!has_tray, |d| d.child(muted("Tray icon unavailable: closing the window will quit the app.", cx)));

        let data = card(cx)
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Your data"))
            .child(muted(
                "Everything is stored only on this PC. Export a backup before uninstalling, and import it later to restore.",
                cx,
            ))
            .when_some(data_path.clone(), |d, p| d.child(muted(format!("Database: {}", p.display()), cx).text_xs()))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        button("export", Some(IconName::Download), "Export backup…", Look::Primary)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.export(cx))),
                    )
                    .child(
                        button("import", Some(IconName::Upload), "Import backup…", Look::Dark)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.import(cx))),
                    )
                    .when_some(data_path.and_then(|p| p.parent().map(|p| p.to_path_buf())), |d, dir| {
                        d.child(button("open-dir", Some(IconName::FolderOpen), "Open data folder", Look::Ghost).on_click(
                            move |_: &ClickEvent, _, _| {
                                let _ = std::process::Command::new("explorer").arg(&dir).spawn();
                            },
                        ))
                    }),
            )
            .children(self.render_import_confirm(cx));

        v_flex()
            .id("settings-page")
            .size_full()
            .p_6()
            .gap_4()
            .overflow_y_scroll()
            .child(page_header("Settings", None, cx))
            .child(general)
            .child(data)
    }
}

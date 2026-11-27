use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, Theme, ThemeMode, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::{card, muted, page_header};
use crate::export::Backup;
use crate::model::{Settings, to_local};
use crate::store::{Store, store};

pub struct SettingsView {
    store: Entity<Store>,
    _sub: Subscription,
}

pub fn apply_theme(dark: bool, window: Option<&mut Window>, cx: &mut App) {
    Theme::change(if dark { ThemeMode::Dark } else { ThemeMode::Light }, window, cx);
}

impl SettingsView {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        let store = store(cx);
        Self { _sub: cx.observe(&store, |_, _, cx| cx.notify()), store }
    }

    fn stepper(
        &self,
        id: &'static str,
        label: &'static str,
        value: u32,
        min: u32,
        max: u32,
        set: fn(&mut Settings, u32),
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let change = move |delta: i32| {
            move |this: &mut Self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>| {
                let v = (value as i32 + delta).clamp(min as i32, max as i32) as u32;
                this.store.update(cx, |s, cx| s.update_settings(cx, |st| set(st, v)));
            }
        };
        h_flex()
            .justify_between()
            .child(div().text_sm().child(label))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new(SharedString::from(format!("{id}-dec")))
                            .xsmall()
                            .outline()
                            .icon(IconName::Minus)
                            .on_click(cx.listener(change(-1))),
                    )
                    .child(div().w(px(36.)).text_center().font_weight(FontWeight::SEMIBOLD).child(value.to_string()))
                    .child(
                        Button::new(SharedString::from(format!("{id}-inc")))
                            .xsmall()
                            .outline()
                            .icon(IconName::Plus)
                            .on_click(cx.listener(change(1))),
                    ),
            )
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
            .justify_between()
            .gap_4()
            .child(v_flex().child(div().text_sm().child(label)).child(muted(hint, cx).text_xs()))
            .child(Switch::new(id).checked(checked).accessibility_label(label).on_click(cx.listener(
                move |this, v: &bool, window, cx| {
                    let v = *v;
                    this.store.update(cx, |s, cx| s.update_settings(cx, |st| set(st, v)));
                    if id == "dark" {
                        apply_theme(v, Some(window), cx);
                    }
                },
            )))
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
            "{} — {} todos, {} reminders, {} pomodoro sessions (exported {})",
            path.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default(),
            b.todos.len(),
            b.reminders.len(),
            b.pomodoro_sessions.len(),
            to_local(b.exported_at).format("%d %b %Y %H:%M"),
        );
        Some(
            v_flex()
                .gap_2()
                .p_3()
                .rounded_md()
                .border_1()
                .border_color(cx.theme().warning)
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
                        .child(Button::new("imp-merge").small().primary().label("Merge").on_click(
                            cx.listener(|this, _, _, cx| this.store.update(cx, |s, cx| s.confirm_import(false, cx))),
                        ))
                        .child(Button::new("imp-replace").small().danger().label("Replace all").on_click(
                            cx.listener(|this, _, window, cx| {
                                this.store.update(cx, |s, cx| s.confirm_import(true, cx));
                                let dark = this.store.read(cx).settings.dark_mode;
                                apply_theme(dark, Some(window), cx);
                            }),
                        ))
                        .child(Button::new("imp-cancel").small().ghost().label("Cancel").on_click(
                            cx.listener(|this, _, _, cx| this.store.update(cx, |s, cx| s.cancel_import(cx))),
                        )),
                ),
        )
    }
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let st = self.store.read(cx).settings.clone();
        let data_path = self.store.read(cx).data_path();
        let has_tray = self.store.read(cx).has_tray();

        let pomodoro = card(cx)
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Pomodoro"))
            .child(self.stepper("focus", "Focus (minutes)", st.focus_minutes, 1, 180, |s, v| s.focus_minutes = v, cx))
            .child(self.stepper("short", "Short break (minutes)", st.short_break_minutes, 1, 60, |s, v| s.short_break_minutes = v, cx))
            .child(self.stepper("long", "Long break (minutes)", st.long_break_minutes, 1, 90, |s, v| s.long_break_minutes = v, cx))
            .child(self.stepper("every", "Long break after N focus sessions", st.long_break_every, 1, 12, |s, v| s.long_break_every = v, cx))
            .child(self.toggle(
                "auto",
                "Auto-start next phase",
                "Start the break / next focus automatically",
                st.auto_start_next,
                |s, v| s.auto_start_next = v,
                cx,
            ));

        let general = card(cx)
            .child(div().font_weight(FontWeight::SEMIBOLD).child("General"))
            .child(self.toggle("dark", "Dark mode", "Switch between dark and light theme", st.dark_mode, |s, v| s.dark_mode = v, cx))
            .child(self.toggle("sound", "Notification sound", "Play a sound with reminders and timer alerts", st.sound, |s, v| s.sound = v, cx))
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
                        Button::new("export")
                            .small()
                            .primary()
                            .icon(IconName::Download)
                            .label("Export backup…")
                            .on_click(cx.listener(|this, _, _, cx| this.export(cx))),
                    )
                    .child(
                        Button::new("import")
                            .small()
                            .outline()
                            .icon(IconName::Upload)
                            .label("Import backup…")
                            .on_click(cx.listener(|this, _, _, cx| this.import(cx))),
                    )
                    .when_some(data_path.and_then(|p| p.parent().map(|p| p.to_path_buf())), |d, dir| {
                        d.child(
                            Button::new("open-dir")
                                .small()
                                .ghost()
                                .icon(IconName::FolderOpen)
                                .label("Open data folder")
                                .on_click(move |_, _, _| {
                                    let _ = std::process::Command::new("explorer").arg(&dir).spawn();
                                }),
                        )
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
            .child(pomodoro)
            .child(general)
            .child(data)
    }
}

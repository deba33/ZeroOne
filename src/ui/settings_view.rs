//! Settings: general toggles, security (password, auto-lock) and encrypted
//! backup export / import. Uses the app's own flat controls (purple accent,
//! square switch) rather than the component library's Button/Switch, which
//! don't follow the theme here.

use std::path::PathBuf;

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use zeroize::Zeroizing;

use super::security_view::{password_input, strength_meter};
use super::theme::{self as th, c};
use super::{card, muted, overlay, page_header};
use crate::crypto::{self, BACKUP_MAGIC, KdfParams, MIN_PASSWORD_LEN, SecretKey, atomic_write};
use crate::export::Backup;
use crate::model::Settings;
use crate::store::{Store, store};

const WARN: u32 = 0xD4A72C;
const GOOD: u32 = 0x3FA34D;
const AUTO_LOCK_CHOICES: [(u32, &str); 5] = [(0, "Off"), (5, "5 min"), (15, "15 min"), (30, "30 min"), (60, "1 hour")];

#[derive(Clone, Copy)]
enum Look {
    Primary,
    Dark,
    Ghost,
}

/// Flat 36px button with an optional leading icon.
fn button(
    id: impl Into<ElementId>,
    icon: Option<IconName>,
    label: impl Into<SharedString>,
    look: Look,
) -> Stateful<Div> {
    let (bg, hover, fg) = match look {
        Look::Primary => (Some(th::ACCENT), th::ACCENT_HOVER, th::TEXT),
        Look::Dark => (Some(th::BG), 0x4A4A4A, th::TEXT),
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
        .child(label.into())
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

fn field_label(text: &'static str) -> Div {
    div().text_xs().text_color(c(th::TEXT_DIM)).child(text)
}

fn warning_box(text: &'static str) -> Div {
    h_flex()
        .items_start()
        .gap(px(10.))
        .p_3()
        .bg(gpui_kit::rgba(0xD4A72C14))
        .border_1()
        .border_color(c(WARN))
        .child(Icon::new(IconName::TriangleAlert).size(px(16.)).text_color(c(WARN)))
        .child(div().flex_1().min_w_0().text_xs().text_color(c(th::TEXT_SOFT)).child(text))
}

/// A backup file chosen for import.
enum ImportFile {
    Encrypted(Vec<u8>),
    /// Older, unencrypted `.json` backup.
    Plain(Backup),
}

enum DialogKind {
    ChangePassword { current: Entity<InputState>, new: Entity<InputState>, confirm: Entity<InputState> },
    Export { password: Entity<InputState>, confirm: Entity<InputState> },
    Import { path: PathBuf, file: ImportFile, password: Entity<InputState>, replace: bool },
}

struct Dialog {
    kind: DialogKind,
    show: bool,
    busy: bool,
    error: Option<SharedString>,
}

pub struct SettingsView {
    store: Entity<Store>,
    dialog: Option<Dialog>,
    _sub: Subscription,
    _dialog_subs: Vec<Subscription>,
    _task: Option<Task<()>>,
    /// Deleting the old plain database is in progress.
    cleaning: bool,
    _cleanup: Option<Task<()>>,
}

impl SettingsView {
    pub fn new(_: &mut Window, cx: &mut Context<Self>) -> Self {
        let store = store(cx);
        Self {
            _sub: cx.observe(&store, |_, _, cx| cx.notify()),
            store,
            dialog: None,
            _dialog_subs: vec![],
            _task: None,
            cleaning: false,
            _cleanup: None,
        }
    }

    /// Delete the plain database left by an older version (retries off the UI thread).
    fn delete_legacy(&mut self, cx: &mut Context<Self>) {
        if self.cleaning {
            return;
        }
        self.cleaning = true;
        cx.notify();
        let job = cx.background_executor().spawn(async { crate::vault::remove_legacy() });
        self._cleanup = Some(cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.cleaning = false;
                let msg = match result {
                    Ok(()) => "Old unencrypted copy deleted.".to_string(),
                    Err(e) => format!("{e:#}. Close any program using it and try again."),
                };
                this.store.update(cx, |s, cx| {
                    s.set_flash(msg);
                    cx.notify();
                });
                cx.notify();
            });
        }));
    }

    /// Notice shown while an unencrypted database from an older version is
    /// still on disk next to the encrypted one.
    fn render_legacy_notice(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let leftovers = crate::vault::legacy_leftovers();
        let first = leftovers.first()?;
        Some(
            h_flex()
                .items_start()
                .gap(px(10.))
                .p_3()
                .bg(gpui_kit::rgba(0xD4A72C14))
                .border_1()
                .border_color(c(WARN))
                .child(Icon::new(IconName::TriangleAlert).size(px(16.)).text_color(c(WARN)))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .text_xs()
                        .text_color(c(th::TEXT_SOFT))
                        .child("An old, unencrypted copy of your data is still on this PC:")
                        .child(div().text_color(c(th::TEXT_DIM)).child(first.display().to_string()))
                        .child("Your data is safe in the encrypted database, so this copy isn't needed any more."),
                )
                .child(
                    button(
                        "delete-legacy",
                        Some(IconName::Trash),
                        if self.cleaning { "Deleting…" } else { "Delete it" },
                        Look::Dark,
                    )
                    .flex_shrink_0()
                    .when(!self.cleaning, |d| {
                        d.on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.delete_legacy(cx)))
                    }),
                )
                .into_any_element(),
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

    // ---------------------------------------------------------------- dialogs

    fn masked_input(placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        cx.new(|cx| InputState::new(window, cx).masked(true).placeholder(placeholder))
    }

    /// Enter submits, typing clears the error.
    fn watch(&mut self, input: &Entity<InputState>, window: &mut Window, cx: &mut Context<Self>) {
        self._dialog_subs.push(cx.subscribe_in(input, window, |this, _, ev: &InputEvent, window, cx| match ev {
            InputEvent::PressEnter { .. } => this.submit_dialog(window, cx),
            InputEvent::Change => {
                if let Some(d) = &mut this.dialog {
                    d.error = None;
                    cx.notify();
                }
            }
            _ => {}
        }));
    }

    fn open_dialog(&mut self, kind: DialogKind, window: &mut Window, cx: &mut Context<Self>) {
        self._dialog_subs.clear();
        let inputs: Vec<Entity<InputState>> = match &kind {
            DialogKind::ChangePassword { current, new, confirm } => vec![current.clone(), new.clone(), confirm.clone()],
            DialogKind::Export { password, confirm } => vec![password.clone(), confirm.clone()],
            DialogKind::Import { password, .. } => vec![password.clone()],
        };
        for i in &inputs {
            self.watch(i, window, cx);
        }
        if let Some(first) = inputs.first() {
            first.update(cx, |i, cx| i.focus(window, cx));
        }
        self.dialog = Some(Dialog { kind, show: false, busy: false, error: None });
        cx.notify();
    }

    fn close_dialog(&mut self, cx: &mut Context<Self>) {
        self.dialog = None;
        self._dialog_subs.clear();
        self._task = None;
        cx.notify();
    }

    fn fail(&mut self, msg: impl Into<SharedString>, cx: &mut Context<Self>) {
        if let Some(d) = &mut self.dialog {
            d.error = Some(msg.into());
            d.busy = false;
        }
        cx.notify();
    }

    fn toggle_show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = &mut self.dialog else { return };
        d.show = !d.show;
        let masked = !d.show;
        let inputs: Vec<Entity<InputState>> = match &d.kind {
            DialogKind::ChangePassword { current, new, confirm } => vec![current.clone(), new.clone(), confirm.clone()],
            DialogKind::Export { password, confirm } => vec![password.clone(), confirm.clone()],
            DialogKind::Import { password, .. } => vec![password.clone()],
        };
        for i in inputs {
            i.update(cx, |i, cx| i.set_masked(masked, window, cx));
        }
        cx.notify();
    }

    fn start_change_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let kind = DialogKind::ChangePassword {
            current: Self::masked_input("Current password", window, cx),
            new: Self::masked_input("New password", window, cx),
            confirm: Self::masked_input("Confirm the new password", window, cx),
        };
        self.open_dialog(kind, window, cx);
    }

    fn start_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let kind = DialogKind::Export {
            password: Self::masked_input("Backup password", window, cx),
            confirm: Self::masked_input("Confirm backup password", window, cx),
        };
        self.open_dialog(kind, window, cx);
    }

    fn start_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import".into()),
        });
        self._task = Some(cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |this, window, cx| this.import_picked(path, window, cx));
            }
        }));
    }

    fn import_picked(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) => {
                self.store.update(cx, |s, cx| {
                    s.set_flash(format!("Can't read {}: {e}", path.display()));
                    cx.notify();
                });
                return;
            }
        };
        let file = if crypto::is_sealed(BACKUP_MAGIC, &bytes) {
            ImportFile::Encrypted(bytes)
        } else {
            match std::str::from_utf8(&bytes)
                .map_err(|_| anyhow::anyhow!("not a ZeroOne backup"))
                .and_then(Backup::from_json)
            {
                Ok(b) => ImportFile::Plain(b),
                Err(e) => {
                    self.store.update(cx, |s, cx| {
                        s.set_flash(format!("Can't import {}: {e:#}", path.display()));
                        cx.notify();
                    });
                    return;
                }
            }
        };
        let kind = DialogKind::Import {
            path,
            file,
            password: Self::masked_input("Backup password", window, cx),
            replace: false,
        };
        self.open_dialog(kind, window, cx);
    }

    fn submit_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = &mut self.dialog else { return };
        if d.busy {
            return;
        }
        let read = |e: &Entity<InputState>, cx: &App| Zeroizing::new(e.read(cx).value().to_string());
        match &d.kind {
            DialogKind::ChangePassword { current, new, confirm } => {
                let (cur, new_pw, conf) = (read(current, cx), read(new, cx), read(confirm, cx));
                if cur.is_empty() {
                    return self.fail("Enter your current password.", cx);
                }
                if new_pw.chars().count() < MIN_PASSWORD_LEN {
                    return self.fail(format!("Use at least {MIN_PASSWORD_LEN} characters."), cx);
                }
                if *new_pw != *conf {
                    return self.fail("The new passwords don't match.", cx);
                }
                let Some(key) = self.store.read(cx).vault_key() else {
                    return self.fail("The database isn't encrypted.", cx);
                };
                d.busy = true;
                cx.notify();
                self._task = Some(cx.spawn_in(window, async move |this, cx| {
                    let res = cx
                        .background_executor()
                        .spawn(async move {
                            if !key.matches(&cur) {
                                return Err("Your current password is wrong.".to_string());
                            }
                            SecretKey::generate(&new_pw, KdfParams::DEFAULT).map_err(|e| e.to_string())
                        })
                        .await;
                    let _ = this.update(cx, |this, cx| match res {
                        Ok(key) => {
                            if this.store.update(cx, |s, cx| s.set_vault_key(key, cx)) {
                                this.close_dialog(cx);
                            } else {
                                this.fail("Couldn't save with the new password. Nothing was changed.", cx);
                            }
                        }
                        Err(e) => this.fail(e, cx),
                    });
                }));
            }
            DialogKind::Export { password, confirm } => {
                let (pw, conf) = (read(password, cx), read(confirm, cx));
                if pw.chars().count() < MIN_PASSWORD_LEN {
                    return self.fail(format!("Use at least {MIN_PASSWORD_LEN} characters."), cx);
                }
                if *pw != *conf {
                    return self.fail("The passwords don't match.", cx);
                }
                let json = match self.store.read(cx).backup_json() {
                    Ok(j) => j,
                    Err(e) => return self.fail(format!("{e:#}"), cx),
                };
                let dir = directories::UserDirs::new()
                    .and_then(|u| u.document_dir().map(|d| d.to_path_buf()))
                    .unwrap_or_else(|| PathBuf::from("."));
                let rx = cx.prompt_for_new_path(&dir, Some(&Backup::default_file_name()));
                self._task = Some(cx.spawn_in(window, async move |this, cx| {
                    let Ok(Ok(Some(path))) = rx.await else { return };
                    let _ = this.update(cx, |this, cx| {
                        if let Some(d) = &mut this.dialog {
                            d.busy = true;
                        }
                        cx.notify();
                    });
                    let target = path.clone();
                    let res = cx
                        .background_executor()
                        .spawn(async move {
                            let key = SecretKey::generate(&pw, KdfParams::DEFAULT).map_err(|e| e.to_string())?;
                            let sealed = key.seal(BACKUP_MAGIC, json.as_bytes()).map_err(|e| e.to_string())?;
                            atomic_write(&target, &sealed).map_err(|e| format!("Can't write {}: {e}", target.display()))
                        })
                        .await;
                    let _ = this.update(cx, |this, cx| match res {
                        Ok(()) => {
                            this.close_dialog(cx);
                            this.store.update(cx, |s, cx| {
                                s.set_flash(format!("Encrypted backup saved to {}", path.display()));
                                cx.notify();
                            });
                        }
                        Err(e) => this.fail(e, cx),
                    });
                }));
            }
            DialogKind::Import { file, password, replace, .. } => {
                let replace = *replace;
                match file {
                    ImportFile::Plain(backup) => {
                        let backup = backup.clone();
                        self.store.update(cx, |s, cx| s.import_backup(backup, replace, cx));
                        self.close_dialog(cx);
                    }
                    ImportFile::Encrypted(bytes) => {
                        let pw = read(password, cx);
                        if pw.is_empty() {
                            return self.fail("Enter the backup's password.", cx);
                        }
                        let bytes = bytes.clone();
                        d.busy = true;
                        cx.notify();
                        self._task = Some(cx.spawn_in(window, async move |this, cx| {
                            let res = cx
                                .background_executor()
                                .spawn(async move {
                                    let (plain, _) = crypto::open(&pw, BACKUP_MAGIC, &bytes).map_err(|e| match e {
                                        crypto::CryptoError::WrongPassword => {
                                            "Wrong password for this backup.".to_string()
                                        }
                                        other => other.to_string(),
                                    })?;
                                    let text = std::str::from_utf8(&plain)
                                        .map_err(|_| "The backup is damaged.".to_string())?;
                                    Backup::from_json(text).map_err(|e| format!("{e:#}"))
                                })
                                .await;
                            let _ = this.update(cx, |this, cx| match res {
                                Ok(backup) => {
                                    this.store.update(cx, |s, cx| s.import_backup(backup, replace, cx));
                                    this.close_dialog(cx);
                                }
                                Err(e) => this.fail(e, cx),
                            });
                        }));
                    }
                }
            }
        }
    }

    fn render_dialog(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = self.dialog.as_ref()?;
        let entity = cx.entity().downgrade();
        let toggle = move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            let _ = entity.update(cx, |this, cx| this.toggle_show(window, cx));
        };
        let field = |label: &'static str, id: &'static str, state: &Entity<InputState>, eye: bool| {
            let input = password_input(id, state, d.show, toggle.clone()).bg(c(th::COLUMN));
            v_flex().gap_1p5().child(field_label(label)).child(if eye { input } else { input.suffix(div()) })
        };

        let (title, body, submit): (&str, AnyElement, &str) = match &d.kind {
            DialogKind::ChangePassword { current, new, confirm } => {
                let new_text = new.read(cx).value().to_string();
                (
                    "Change password",
                    v_flex()
                        .gap_4()
                        .child(field("Current password", "cp-current", current, true))
                        .child(field("New password", "cp-new", new, false).child(strength_meter(&new_text)))
                        .child(field("Confirm new password", "cp-confirm", confirm, false))
                        .child(div().text_xs().text_color(c(th::TEXT_MUTED)).child(
                            "Your data is re-encrypted with the new password. Backups you already exported keep \
                             their own password.",
                        ))
                        .into_any_element(),
                    "Change password",
                )
            }
            DialogKind::Export { password, confirm } => (
                "Export encrypted backup",
                v_flex()
                    .gap_4()
                    .child(div().text_size(px(13.)).text_color(c(th::TEXT_DIM)).child(
                        "Choose a password for this backup file. You'll need it to import the backup, on this PC \
                         or another one.",
                    ))
                    .child(field("Backup password", "ex-password", password, true))
                    .child(field("Confirm backup password", "ex-confirm", confirm, false))
                    .child(warning_box("Without this password the backup can't be opened."))
                    .into_any_element(),
                if d.busy { "Encrypting…" } else { "Choose file & export" },
            ),
            DialogKind::Import { path, file, password, replace } => {
                let name = path.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
                let encrypted = matches!(file, ImportFile::Encrypted(_));
                let option = |id: &'static str, label: &'static str, desc: &'static str, on: bool, value: bool| {
                    h_flex()
                        .id(id)
                        .items_start()
                        .gap_3()
                        .p_3()
                        .cursor_pointer()
                        .bg(c(th::COLUMN))
                        .border_1()
                        .border_color(c(if on { th::ACCENT } else { th::COLUMN }))
                        .child(
                            div()
                                .mt(px(2.))
                                .size(px(14.))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .border(px(1.5))
                                .border_color(c(if on { th::ACCENT } else { th::TEXT_MUTED }))
                                .when(on, |d| d.child(div().size(px(6.)).bg(c(th::ACCENT)))),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .gap_0p5()
                                .child(div().text_size(px(13.)).font_weight(FontWeight::BOLD).child(label))
                                .child(div().text_size(px(11.)).text_color(c(th::TEXT_DIM)).child(desc)),
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if let Some(Dialog { kind: DialogKind::Import { replace, .. }, .. }) = &mut this.dialog {
                                *replace = value;
                                cx.notify();
                            }
                        }))
                };
                (
                    "Import backup",
                    v_flex()
                        .gap_4()
                        .child(
                            h_flex()
                                .h(px(52.))
                                .px(px(14.))
                                .gap_3()
                                .bg(c(th::COLUMN))
                                .child(
                                    Icon::new(if encrypted { IconName::FileLock } else { IconName::FileText })
                                        .size(px(18.))
                                        .text_color(c(th::ACCENT)),
                                )
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .gap_0p5()
                                        .child(div().text_size(px(13.)).truncate().child(name))
                                        .child(div().text_size(px(11.)).text_color(c(th::TEXT_MUTED)).child(
                                            if encrypted { "Encrypted backup" } else { "Older unencrypted backup" },
                                        )),
                                ),
                        )
                        .when(encrypted, |d| d.child(field("Backup password", "im-password", password, true)))
                        .child(
                            div()
                                .text_size(px(11.))
                                .font_weight(FontWeight::BOLD)
                                .text_color(c(th::TEXT_MUTED))
                                .child("HOW TO IMPORT"),
                        )
                        .child(option(
                            "im-merge",
                            "Merge",
                            "Keep your current data; add and update from the backup (newer edits win).",
                            !*replace,
                            false,
                        ))
                        .child(option(
                            "im-replace",
                            "Replace all",
                            "Wipe current data first. An encrypted copy of the database is saved before replacing.",
                            *replace,
                            true,
                        ))
                        .into_any_element(),
                    if d.busy { "Importing…" } else { "Import" },
                )
            }
        };
        let submit = if d.busy && matches!(d.kind, DialogKind::ChangePassword { .. }) { "Changing…" } else { submit };

        let modal = v_flex()
            .id("settings-dialog")
            .occlude()
            .w(px(420.))
            .p(px(24.))
            .gap_4()
            .bg(c(th::BG))
            .border_1()
            .border_color(c(th::BORDER))
            .shadow_lg()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" && !this.dialog.as_ref().is_some_and(|d| d.busy) {
                    this.close_dialog(cx);
                }
            }))
            .child(div().text_size(px(20.)).font_weight(FontWeight::BOLD).child(title))
            .child(body)
            .when_some(d.error.clone(), |m, e| m.child(div().text_xs().text_color(c(WARN)).child(e)))
            .child(
                h_flex()
                    .gap(px(10.))
                    .justify_end()
                    .child(button("dlg-cancel", None, "Cancel", Look::Dark).bg(c(th::WORKSPACE)).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| {
                            if !this.dialog.as_ref().is_some_and(|d| d.busy) {
                                this.close_dialog(cx);
                            }
                        },
                    )))
                    .child(
                        button("dlg-submit", None, submit, Look::Primary)
                            .when(d.busy, |b| b.opacity(0.7))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.submit_dialog(window, cx))),
                    ),
            );
        Some(overlay(window, modal).into_any_element())
    }

    fn render_security(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let auto = self.store.read(cx).settings.auto_lock_minutes;
        let mut choices = h_flex().gap(px(2.));
        for (minutes, label) in AUTO_LOCK_CHOICES {
            let on = minutes == auto;
            choices = choices.child(
                div()
                    .id(SharedString::from(format!("autolock-{minutes}")))
                    .w(px(64.))
                    .h(px(30.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .cursor_pointer()
                    .bg(c(if on { th::ACCENT } else { th::BG }))
                    .text_color(c(if on { th::TEXT } else { th::TEXT_DIM }))
                    .when(on, |d| d.font_weight(FontWeight::BOLD))
                    .when(!on, |d| d.hover(|d| d.text_color(c(th::TEXT))))
                    .child(label)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.store.update(cx, |s, cx| s.update_settings(cx, |st| st.auto_lock_minutes = minutes));
                    })),
            );
        }
        let row = |title: &'static str, hint: &'static str| {
            v_flex().child(div().text_sm().child(title)).child(div().text_xs().text_color(c(th::TEXT_DIM)).child(hint))
        };

        card(cx)
            .child(
                h_flex()
                    .justify_between()
                    .child(
                        h_flex().gap_2().child(div().font_weight(FontWeight::SEMIBOLD).child("Security")).child(
                            h_flex()
                                .gap_1()
                                .px(px(7.))
                                .py(px(2.))
                                .bg(gpui_kit::rgba(0x3FA34D26))
                                .text_size(px(11.))
                                .text_color(c(GOOD))
                                .child(Icon::new(IconName::Lock).size(px(11.)))
                                .child("Encrypted"),
                        ),
                    )
                    .child(button("lock-now", Some(IconName::Lock), "Lock now", Look::Ghost).h(px(30.)).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.store.update(cx, |s, cx| s.lock_now(cx));
                        }),
                    )),
            )
            .child(
                h_flex()
                    .justify_between()
                    .child(row(
                        "Password",
                        "Your data on this PC is encrypted with it. It can't be recovered if forgotten.",
                    ))
                    .child(button("change-password", None, "Change password…", Look::Dark).h(px(34.)).on_click(
                        cx.listener(|this, _: &ClickEvent, window, cx| this.start_change_password(window, cx)),
                    )),
            )
            .child(
                h_flex()
                    .justify_between()
                    .child(row(
                        "Auto-lock",
                        "Lock after this long without activity. Reminders and the timer keep running.",
                    ))
                    .child(choices),
            )
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
                "Launch quietly into the tray when you sign in  ·  unlock once to start reminders",
                st.start_with_windows,
                |s, v| s.start_with_windows = v,
                cx,
            ))
            .when(!has_tray, |d| d.child(muted("Tray icon unavailable: closing the window will quit the app.", cx)));

        let legacy = self.render_legacy_notice(cx);
        let data = card(cx)
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Your data"))
            .children(legacy)
            .child(muted(
                "Everything is stored only on this PC. Export an encrypted backup before uninstalling, and import \
                 it later to restore.",
                cx,
            ))
            .when_some(data_path.clone(), |d, p| {
                d.child(muted(format!("Database: {}  (encrypted)", p.display()), cx).text_xs())
            })
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        button("export", Some(IconName::Download), "Export backup…", Look::Primary)
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.start_export(window, cx))),
                    )
                    .child(
                        button("import", Some(IconName::Upload), "Import backup…", Look::Dark)
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.start_import(window, cx))),
                    )
                    .when_some(data_path.and_then(|p| p.parent().map(|p| p.to_path_buf())), |d, dir| {
                        d.child(
                            button("open-dir", Some(IconName::FolderOpen), "Open data folder", Look::Ghost).on_click(
                                move |_: &ClickEvent, _, _| {
                                    let _ = std::process::Command::new("explorer").arg(&dir).spawn();
                                },
                            ),
                        )
                    }),
            );

        let dialog = self.render_dialog(window, cx);
        v_flex()
            .id("settings-page")
            .size_full()
            .p_6()
            .gap_4()
            .overflow_y_scroll()
            .child(page_header("Settings", None, cx))
            .child(general)
            .child(self.render_security(cx))
            .child(data)
            .children(dialog)
    }
}

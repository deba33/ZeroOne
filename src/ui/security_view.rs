//! Full-window security gate: create a password (first launch) or unlock
//! (every app start, and after the idle lock / "Lock now").

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Icon, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use zeroize::Zeroizing;

use super::theme::{self as th, c};
use crate::crypto::{self, MIN_PASSWORD_LEN};
use crate::store::{Access, Store, store};
use crate::vault::{self, UnlockError};

const WARN: u32 = 0xD4A72C;
const GOOD: u32 = 0x3FA34D;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Setup,
    /// Data not loaded yet (app start).
    Locked,
    /// Data open, UI locked (idle / Lock now).
    Idle,
}

pub fn strength_color(score: u8) -> u32 {
    match score {
        0 => th::BORDER,
        1 => 0xE07A1F,
        2 => WARN,
        _ => GOOD,
    }
}

/// Four-bar strength meter with a label.
pub fn strength_meter(password: &str) -> Div {
    let score = crypto::strength(password);
    let color = strength_color(score);
    let mut row = h_flex().gap_1().pt_0p5();
    for i in 1..=4u8 {
        row = row.child(div().w(px(40.)).h(px(3.)).bg(c(if score >= i { color } else { th::WORKSPACE })));
    }
    let label = if password.is_empty() {
        format!("at least {MIN_PASSWORD_LEN} characters")
    } else {
        format!("{}  ·  at least {MIN_PASSWORD_LEN} characters", crypto::strength_label(score))
    };
    row.child(div().pl_2().text_size(px(11.)).text_color(c(th::TEXT_MUTED)).child(label))
}

/// Masked password input bound to `state`, with a show/hide eye.
pub fn password_input(
    id: &'static str,
    state: &Entity<InputState>,
    show: bool,
    on_toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Input {
    Input::new(state).id(id).h(px(40.)).bg(c(th::BG)).suffix(
        div()
            .id(SharedString::from(format!("{id}-eye")))
            .cursor_pointer()
            .text_color(c(th::TEXT_MUTED))
            .hover(|d| d.text_color(c(th::TEXT)))
            .child(Icon::new(if show { IconName::EyeOff } else { IconName::Eye }).size(px(16.)))
            .on_click(on_toggle),
    )
}

pub struct SecurityView {
    store: Entity<Store>,
    password: Entity<InputState>,
    confirm: Entity<InputState>,
    show: bool,
    ack: bool,
    busy: bool,
    error: Option<SharedString>,
    last_mode: Option<Mode>,
    _subs: Vec<Subscription>,
    _task: Option<Task<()>>,
}

impl SecurityView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let store = store(cx);
        let password = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder("Password"));
        let confirm = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder("Confirm password"));
        let on_input =
            |this: &mut Self, _: &Entity<InputState>, ev: &InputEvent, window: &mut Window, cx: &mut Context<Self>| {
                match ev {
                    InputEvent::PressEnter { .. } => this.submit(window, cx),
                    InputEvent::Change => {
                        this.error = None;
                        cx.notify();
                    }
                    _ => {}
                }
            };
        let subs = vec![
            cx.observe(&store, |_, _, cx| cx.notify()),
            cx.subscribe_in(&password, window, on_input),
            cx.subscribe_in(&confirm, window, on_input),
        ];
        Self {
            store,
            password,
            confirm,
            show: false,
            ack: false,
            busy: false,
            error: None,
            last_mode: None,
            _subs: subs,
            _task: None,
        }
    }

    fn mode(&self, cx: &App) -> Mode {
        match self.store.read(cx).access {
            Access::Setup { .. } => Mode::Setup,
            Access::Locked => Mode::Locked,
            Access::Unlocked => Mode::Idle,
        }
    }

    fn toggle_show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show = !self.show;
        let masked = !self.show;
        self.password.update(cx, |i, cx| i.set_masked(masked, window, cx));
        self.confirm.update(cx, |i, cx| i.set_masked(masked, window, cx));
        cx.notify();
    }

    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.password.update(cx, |i, cx| i.set_value("", window, cx));
        self.confirm.update(cx, |i, cx| i.set_value("", window, cx));
        self.error = None;
        self.busy = false;
        self.ack = false;
    }

    fn fail(&mut self, msg: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.error = Some(msg.into());
        self.busy = false;
        cx.notify();
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let pw = Zeroizing::new(self.password.read(cx).value().to_string());
        let mode = self.mode(cx);
        if pw.is_empty() {
            return self.fail("Enter your password.", cx);
        }
        if mode == Mode::Setup {
            if pw.chars().count() < MIN_PASSWORD_LEN {
                return self.fail(format!("Use at least {MIN_PASSWORD_LEN} characters."), cx);
            }
            if *pw != *self.confirm.read(cx).value() {
                return self.fail("The passwords don't match.", cx);
            }
            if !self.ack {
                return self.fail("Please confirm you understand the password can't be recovered.", cx);
            }
        }
        self.busy = true;
        self.error = None;
        cx.notify();

        let key = self.store.read(cx).vault_key();
        self._task = Some(cx.spawn_in(window, async move |this, cx| {
            // Argon2 is slow on purpose: keep it off the UI thread.
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    match mode {
                        Mode::Setup => vault::create(&pw).map(Some).map_err(|e| format!("{e:#}")),
                        Mode::Locked => vault::open(&pw).map(Some).map_err(|e| e.to_string()),
                        Mode::Idle => match key {
                            Some(k) if k.matches(&pw) => Ok(None),
                            Some(_) => Err(UnlockError::WrongPassword.to_string()),
                            None => Err("Nothing to unlock.".into()),
                        },
                    }
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| match outcome {
                Ok(db) => {
                    this.clear(window, cx);
                    let store = this.store.clone();
                    store.update(cx, |s, cx| match db {
                        Some(db) => s.attach_db(db, cx),
                        None => s.unlock_ui(cx),
                    });
                }
                Err(msg) => {
                    // After a wrong password, start the field fresh; keep setup input as typed.
                    if mode != Mode::Setup {
                        this.password.update(cx, |i, cx| i.set_value("", window, cx));
                    }
                    this.fail(msg, cx);
                }
            });
        }));
    }

    fn label(text: &'static str) -> Div {
        div().text_xs().text_color(c(th::TEXT_DIM)).child(text)
    }
}

impl Render for SecurityView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mode = self.mode(cx);
        if self.last_mode != Some(mode) {
            // Fresh screen: focus the password field.
            self.last_mode = Some(mode);
            self.password.update(cx, |i, cx| i.focus(window, cx));
        }
        let auto_lock = self.store.read(cx).settings.auto_lock_minutes;
        let password_text = self.password.read(cx).value().to_string();
        let confirm_ok = !password_text.is_empty() && *self.confirm.read(cx).value() == *password_text;
        let show = self.show;
        let entity = cx.entity().downgrade();
        let toggle = move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            let _ = entity.update(cx, |this, cx| this.toggle_show(window, cx));
        };

        let (title, body, button, busy_label) = match mode {
            Mode::Setup => (
                "Create a password",
                "ZeroOne encrypts its db on this PC with this password. You'll enter it each time ZeroOne starts.",
                "Encrypt & continue",
                "Encrypting…",
            ),
            Mode::Locked | Mode::Idle => {
                ("ZeroOne is locked", "Enter your password to unlock.", "Unlock", "Unlocking…")
            }
        };
        let hint = match mode {
            Mode::Setup => None,
            Mode::Locked => Some("Reminders start after you unlock.".to_string()),
            Mode::Idle if auto_lock > 0 => {
                Some(format!("Locked after {auto_lock} min of inactivity  ·  reminders and the timer keep running."))
            }
            Mode::Idle => Some("Reminders and the timer keep running while locked.".to_string()),
        };

        let mut card = v_flex()
            .w(px(440.))
            .p(px(32.))
            .gap_4()
            .bg(c(th::COLUMN))
            .border_1()
            .border_color(c(th::WORKSPACE))
            .child(
                div()
                    .size(px(44.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(gpui_kit::rgba(0x8A5CF526))
                    .text_color(c(th::ACCENT))
                    .child(Icon::new(IconName::Lock).size(px(20.))),
            )
            .child(div().text_size(px(22.)).font_weight(FontWeight::BOLD).child(title))
            .child(div().text_size(px(13.)).text_color(c(th::TEXT_DIM)).child(body))
            .child(
                v_flex()
                    .gap_1p5()
                    .child(Self::label("Password"))
                    .child(
                        password_input("sec-password", &self.password, show, toggle.clone())
                            .when(self.error.is_some(), |i| i.border_color(c(WARN))),
                    )
                    .when(mode == Mode::Setup, |d| d.child(strength_meter(&password_text)))
                    .when_some(self.error.clone(), |d, e| d.child(div().text_xs().text_color(c(WARN)).child(e))),
            );

        if mode == Mode::Setup {
            card = card
                .child(
                    v_flex().gap_1p5().child(Self::label("Confirm password")).child(
                        Input::new(&self.confirm).id("sec-confirm").h(px(40.)).bg(c(th::BG)).when(confirm_ok, |i| {
                            i.suffix(Icon::new(IconName::Check).size(px(16.)).text_color(c(GOOD)))
                        }),
                    ),
                )
                .child(
                    h_flex()
                        .items_start()
                        .gap(px(10.))
                        .p_3()
                        .bg(gpui_kit::rgba(0xD4A72C14))
                        .border_1()
                        .border_color(c(WARN))
                        .child(Icon::new(IconName::TriangleAlert).size(px(16.)).text_color(c(WARN)))
                        .child(div().flex_1().min_w_0().text_xs().text_color(c(th::TEXT_SOFT)).child(
                            "There is no way to recover a forgotten password. Without it your data can't be \
                             decrypted — not even by reinstalling. Keep it somewhere safe.",
                        )),
                )
                .child(
                    h_flex()
                        .id("sec-ack")
                        .gap(px(10.))
                        .cursor_pointer()
                        .child(
                            div()
                                .size(px(14.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(self.ack, |d| d.bg(c(th::ACCENT)).child(Icon::new(IconName::Check).size(px(11.))))
                                .when(!self.ack, |d| d.border_1().border_color(c(th::TEXT_MUTED))),
                        )
                        .child(div().text_xs().child("I understand a forgotten password can't be recovered"))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.ack = !this.ack;
                            this.error = None;
                            cx.notify();
                        })),
                );
        }

        card = card
            .child(
                h_flex()
                    .id("sec-submit")
                    .h(px(42.))
                    .justify_center()
                    .text_sm()
                    .font_weight(FontWeight::BOLD)
                    .bg(c(th::ACCENT))
                    .when(!self.busy, |d| d.cursor_pointer().hover(|d| d.bg(c(th::ACCENT_HOVER))))
                    .when(self.busy, |d| d.opacity(0.7))
                    .child(if self.busy { busy_label } else { button })
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.submit(window, cx))),
            )
            .when_some(hint, |d, h| {
                d.child(div().text_size(px(11.)).text_color(c(th::TEXT_MUTED)).text_center().child(h))
            });

        div().id("security-gate").size_full().flex().items_center().justify_center().bg(c(th::BG)).child(card)
    }
}

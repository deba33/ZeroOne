//! System tray icon and menu. Events are polled from the app's tick loop.

use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

pub enum TrayAction {
    Show,
    TogglePomodoro,
    Quit,
}

pub struct Tray {
    icon: TrayIcon,
    show: MenuId,
    pomodoro: MenuItem,
    quit: MenuId,
}

impl Tray {
    pub fn new() -> anyhow::Result<Self> {
        let show = MenuItem::new("Open ZeroOne", true, None);
        let pomodoro = MenuItem::new("Start Pomodoro", true, None);
        let quit = MenuItem::new("Quit", true, None);
        let menu = Menu::new();
        menu.append_items(&[&show, &pomodoro, &PredefinedMenuItem::separator(), &quit])?;

        let icon = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_tooltip("ZeroOne")
            .with_icon(app_icon())
            .build()?;
        Ok(Self { icon, show: show.id().clone(), quit: quit.id().clone(), pomodoro })
    }

    /// Drain pending tray events.
    pub fn poll(&self) -> Vec<TrayAction> {
        let mut out = vec![];
        while let Ok(ev) = MenuEvent::receiver().try_recv() {
            if ev.id == self.show {
                out.push(TrayAction::Show);
            } else if ev.id == *self.pomodoro.id() {
                out.push(TrayAction::TogglePomodoro);
            } else if ev.id == self.quit {
                out.push(TrayAction::Quit);
            }
        }
        while let Ok(ev) = TrayIconEvent::receiver().try_recv() {
            match ev {
                TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. }
                | TrayIconEvent::DoubleClick { button: MouseButton::Left, .. } => out.push(TrayAction::Show),
                _ => {}
            }
        }
        out
    }

    pub fn set_status(&self, tooltip: &str, pomodoro_label: &str) {
        let _ = self.icon.set_tooltip(Some(tooltip));
        self.pomodoro.set_text(pomodoro_label);
    }
}

/// A small tomato-red circle with a green leaf, drawn in code (no image files needed).
pub fn app_icon() -> Icon {
    let (rgba, size) = icon_rgba(32);
    Icon::from_rgba(rgba, size, size).expect("valid icon")
}

pub fn icon_rgba(size: u32) -> (Vec<u8>, u32) {
    let mut buf = vec![0u8; (size * size * 4) as usize];
    let s = size as f32;
    let (cx, cy, r) = (s / 2.0, s * 0.56, s * 0.42);
    for y in 0..size {
        for x in 0..size {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let d = ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt();
            let i = ((y * size + x) * 4) as usize;
            // leaf: small ellipse on top
            let leaf = ((fx - cx) / (s * 0.18)).powi(2) + ((fy - s * 0.16) / (s * 0.08)).powi(2);
            if leaf <= 1.0 {
                buf[i..i + 4].copy_from_slice(&[0x3f, 0xa3, 0x4d, 0xff]);
            } else if d <= r {
                let a = ((r - d).clamp(0.0, 1.0) * 255.0) as u8;
                buf[i..i + 4].copy_from_slice(&[0xe5, 0x48, 0x3c, a.max(1)]);
            }
        }
    }
    (buf, size)
}

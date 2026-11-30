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

/// The app logo, loaded from the icon resource that `build.rs` embeds in the exe.
pub fn app_icon() -> Icon {
    Icon::from_resource(1, Some((32, 32))).expect("icon resource 1 is embedded by build.rs")
}

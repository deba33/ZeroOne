// Hide the console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod db;
mod export;
mod model;
mod platform;
mod pomodoro;
mod store;
mod ui;

use gpui_kit::*;

use platform::single_instance::{self, Acquire};
use platform::{autostart, notify};
use store::{Store, StoreEvent, StoreHandle};
use ui::root::RootView;

/// Remembers the main window so the tray can re-activate it.
struct MainWindow(Option<AnyWindowHandle>);
impl Global for MainWindow {}

fn main() {
    let (_guard, show_rx) = match single_instance::acquire() {
        Acquire::Primary(guard, rx) => (guard, rx),
        Acquire::AlreadyRunning => return,
    };
    let start_minimized = std::env::args().any(|a| a == autostart::MINIMIZED_FLAG);

    let db = match db::Db::open_default() {
        Ok(db) => db,
        Err(e) => {
            eprintln!("Failed to open database: {e:#}");
            std::process::exit(1);
        }
    };
    notify::register_app_id();

    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            // Keep running in the tray after the window closes.
            cx.set_quit_mode(QuitMode::Explicit);

            let store = cx.new(|cx| Store::new(db, Some(show_rx), cx));
            store.update(cx, |s, _| s.sync_autostart_flag());
            let dark = store.read(cx).settings.dark_mode;
            ui::settings_view::apply_theme(dark, None, cx);
            cx.set_global(StoreHandle(store.clone()));
            cx.set_global(MainWindow(None));

            cx.subscribe(&store, |_, ev: &StoreEvent, cx| match ev {
                StoreEvent::ShowWindow => show_main_window(cx),
                StoreEvent::Quit => cx.quit(),
            })
            .detach();

            let has_tray = store.read(cx).has_tray();
            if !start_minimized || !has_tray {
                show_main_window(cx);
            }
        });
}

fn show_main_window(cx: &mut App) {
    if let Some(handle) = cx.global::<MainWindow>().0 {
        let alive = handle
            .update(cx, |_, window, _| window.activate_window())
            .is_ok();
        if alive {
            return;
        }
    }

    let size = size(px(980.), px(680.));
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size, cx))),
        window_min_size: Some(gpui_kit::size(px(720.), px(520.))),
        titlebar: Some(TitlebarOptions { title: Some("ZeroOne".into()), ..Default::default() }),
        focus: true,
        show: true,
        ..Default::default()
    };
    let result = gpui_kit::open_window(options, cx, |window, cx| {
        window.on_window_should_close(cx, |_, cx| {
            cx.global_mut::<MainWindow>().0 = None;
            // Without a tray icon there is no way back, so quit instead of hiding.
            if !store::store(cx).read(cx).has_tray() {
                cx.quit();
            }
            true
        });
        cx.new(|cx| RootView::new(window, cx))
    });
    match result {
        Ok((handle, _)) => cx.global_mut::<MainWindow>().0 = Some(handle),
        Err(e) => eprintln!("failed to open window: {e:#}"),
    }
}

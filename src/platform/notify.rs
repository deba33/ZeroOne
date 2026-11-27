//! Windows toast notifications.
//!
//! Unpackaged apps need an AppUserModelID registered under
//! `HKCU\Software\Classes\AppUserModelId\<id>` for toasts to show with the
//! app's own name. We register it on startup; if anything fails we fall back
//! to PowerShell's well-known id so the toast still appears.

use std::sync::atomic::{AtomicBool, Ordering};

use tauri_winrt_notification::{Duration, Sound, Toast};

pub const AUMID: &str = "ZeroOne.Desktop";
static REGISTERED: AtomicBool = AtomicBool::new(false);

pub fn register_app_id() {
    let ok = (|| -> std::io::Result<()> {
        let hkcu = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
        let (key, _) = hkcu.create_subkey(format!(r"Software\Classes\AppUserModelId\{AUMID}"))?;
        key.set_value("DisplayName", &"ZeroOne")?;
        Ok(())
    })()
    .is_ok();
    REGISTERED.store(ok, Ordering::Relaxed);
}

/// Show a toast without blocking the UI thread.
pub fn toast(title: impl Into<String>, body: impl Into<String>, sound: bool) {
    let title = title.into();
    let body = body.into();
    std::thread::spawn(move || {
        let app_id = if REGISTERED.load(Ordering::Relaxed) { AUMID } else { Toast::POWERSHELL_APP_ID };
        let result = Toast::new(app_id)
            .title(&title)
            .text1(&body)
            .sound(if sound { Some(Sound::Reminder) } else { None })
            .duration(Duration::Short)
            .show();
        if result.is_err() && app_id != Toast::POWERSHELL_APP_ID {
            let _ = Toast::new(Toast::POWERSHELL_APP_ID).title(&title).text1(&body).show();
        }
    });
}

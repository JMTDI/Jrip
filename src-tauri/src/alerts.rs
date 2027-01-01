//! Tells the user a job ended: a native notification while Jrip is in the background,
//! and a push through ntfy when one is set up.

use std::sync::Arc;

use jrip_core::notify::{self, Notification};
use tauri::{AppHandle, Manager};

use crate::state::App;

/// Sends without holding up the job that finished.
pub fn send(app: &Arc<App>, notification: Notification) {
    let settings = app.settings();
    if settings.desktop_notifications && !focused(&app.handle) {
        let app = app.clone();
        let notification = notification.clone();
        std::thread::spawn(move || {
            if let Err(e) = show(&notification) {
                app.notice(e);
            }
        });
    }
    if notify::ntfy_enabled(&settings) {
        let app = app.clone();
        std::thread::spawn(move || {
            if let Err(e) = notify::send_ntfy(&settings, &notification) {
                app.notice(e.to_string());
            }
        });
    }
}

fn focused(handle: &AppHandle) -> bool {
    handle
        .get_webview_window("main")
        .and_then(|w| w.is_focused().ok())
        .unwrap_or(false)
}

/// Shows a native notification.
pub fn show(notification: &Notification) -> Result<(), String> {
    let mut native = notify_rust::Notification::new();
    native
        .summary(&notification.title)
        .body(&notification.message);
    #[cfg(target_os = "linux")]
    native
        .appname("Jrip")
        .icon("jrip")
        .hint(notify_rust::Hint::DesktopEntry("com.jmtditech.jrip".into()));
    // The installer registers this ID on Jrip's shortcuts.
    #[cfg(windows)]
    native.app_id("com.jmtditech.jrip");
    native
        .show()
        .map(drop)
        .map_err(|e| format!("Could not show a notification: {e}"))
}

/// Call once at startup.
pub fn init() {
    // macOS attributes notifications to an installed app; development builds may not be one.
    #[cfg(target_os = "macos")]
    let _ = notify_rust::set_application("com.jmtditech.jrip");
}

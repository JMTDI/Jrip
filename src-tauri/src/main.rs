#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod alerts;
mod commands;
mod jobs;
mod monitor;
mod state;

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use tauri::Manager;
use tauri::webview::{PermissionKind, PermissionResponse};

use commands::{ai, books, drives, library, retag, system};

static STARTED: OnceLock<Instant> = OnceLock::new();

/// Where the bundled CD library and FFmpeg may be, for each package layout.
fn library_dirs(resources: Option<PathBuf>) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(dir) = resources {
        // Windows gives a \\?\ path, which would show up in Settings.
        let dir = dunce::simplified(&dir);
        dirs.push(dir.join("libs"));
        dirs.push(dir.to_path_buf());
    }
    if let Some(exe) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from))
    {
        dirs.push(exe.join("libs"));
        dirs.push(exe.join("../lib/Jrip/libs"));
        dirs.push(exe);
    }
    dirs
}

/// WebKitGTK leaves cameras off unless asked. `JRIP_MOCK_CAMERA` gives tests a fake one.
#[cfg(target_os = "linux")]
fn enable_camera(window: &tauri::WebviewWindow) {
    let mock = std::env::var_os("JRIP_MOCK_CAMERA").is_some();
    let result = window.with_webview(move |webview| {
        use webkit2gtk::{SettingsExt, WebViewExt};
        if let Some(settings) = webview.inner().settings() {
            settings.set_enable_media_stream(true);
            settings.set_enable_mock_capture_devices(mock);
        }
    });
    if let Err(e) = result {
        eprintln!("The camera could not be enabled: {e}");
    }
}

fn main() {
    STARTED.get_or_init(Instant::now);
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        // Only Jrip's own page is loaded, and only the photo dialog asks for the camera.
        .on_permission_request(|_, kind| match kind {
            PermissionKind::Camera => PermissionResponse::Allow,
            _ => PermissionResponse::Default,
        })
        .setup(|app| {
            alerts::init();
            #[cfg(target_os = "linux")]
            if let Some(window) = app.get_webview_window("main") {
                enable_camera(&window);
            }
            let data_dir = match std::env::var_os("JRIP_DATA_DIR") {
                Some(dir) => PathBuf::from(dir),
                None => app.path().app_data_dir()?,
            };
            std::fs::create_dir_all(&data_dir)?;
            // Library and audiobook covers are shown straight from disk.
            app.asset_protocol_scope()
                .allow_directory(&data_dir, true)?;
            let music_dir = app
                .path()
                .audio_dir()
                .or_else(|_| app.path().home_dir().map(|h| h.join("Music")))?;
            let libs = library_dirs(app.path().resource_dir().ok());
            let state = Arc::new(state::App::new(
                app.handle().clone(),
                data_dir,
                music_dir,
                libs,
            ));
            app.manage(state.clone());
            monitor::spawn(state);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            system::app_info,
            system::app_ready,
            system::licenses,
            system::get_settings,
            system::default_settings,
            system::save_settings,
            system::test_notification,
            ai::read_photos,
            ai::ai_models,
            drives::get_drives,
            drives::rescan,
            drives::select_match,
            drives::search_matches,
            drives::set_cover,
            drives::eject,
            drives::start_rip,
            drives::cancel_rip,
            drives::dismiss_result,
            drives::clean_metadata,
            library::get_library,
            library::remove_entry,
            library::dismiss_problem,
            library::retry_problem,
            library::library_files,
            retag::scan_files,
            retag::cleanup_tags,
            retag::duplicate_artists,
            retag::file_cover,
            retag::image_preview,
            retag::apply_tags,
            books::list_books,
            books::create_book,
            books::get_book,
            books::update_book,
            books::delete_book,
            books::set_book_cover,
            books::use_book,
            books::rip_book,
            books::remove_book_disc,
            books::retry_book_tracks,
            books::chapter_op,
            books::preview_chapter,
            books::export_book,
            books::cancel_export,
        ])
        .run(tauri::generate_context!())
        .expect("Jrip could not start");
}

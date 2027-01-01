use std::path::PathBuf;

use jrip_core::settings::Settings;
use serde::Serialize;

use super::{Shared, text};
use crate::state::Guard;

const LICENSES: &str = include_str!("../../../THIRD_PARTY_LICENSES.md");

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    version: &'static str,
    platform: String,
    ffmpeg_version: Option<String>,
    ffmpeg_path: Option<PathBuf>,
    ffmpeg_error: Option<String>,
    drive_error: Option<String>,
    data_dir: PathBuf,
    output_dir: PathBuf,
}

#[tauri::command(async)]
pub fn app_info(app: Shared) -> AppInfo {
    let (mut version, mut path, mut error) = (None, None, None);
    match app.ffmpeg().and_then(|f| Ok((f.version()?, f))) {
        Ok((v, ffmpeg)) => {
            version = Some(v);
            path = Some(ffmpeg.path().to_path_buf());
        }
        Err(e) => error = Some(e.to_string()),
    }
    AppInfo {
        version: env!("CARGO_PKG_VERSION"),
        platform: format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
        ffmpeg_version: version,
        ffmpeg_path: path,
        ffmpeg_error: error,
        drive_error: app.provider_error.clone(),
        data_dir: app.data_dir.clone(),
        output_dir: app.output_dir(&app.settings()),
    }
}

#[tauri::command]
pub fn licenses() -> &'static str {
    LICENSES
}

#[tauri::command]
pub fn get_settings(app: Shared) -> Settings {
    app.settings()
}

#[tauri::command]
pub fn default_settings() -> Settings {
    Settings::default()
}

#[tauri::command(async)]
pub fn save_settings(app: Shared, settings: Settings) -> Result<Settings, String> {
    settings.save(&app.settings_path()).map_err(text)?;
    *app.settings.guard() = settings.clone();
    Ok(settings)
}

/// Called once the first screen is drawn; records startup time for benchmarks.
#[tauri::command]
pub fn app_ready() {
    if let Some(path) = std::env::var_os("JRIP_BENCH_FILE") {
        let ms = crate::STARTED.get().map_or(0, |t| t.elapsed().as_millis());
        let _ = std::fs::write(path, format!("{{\"startupMs\":{ms}}}\n"));
    }
}

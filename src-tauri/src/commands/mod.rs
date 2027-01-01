//! Commands the UI calls. Slow ones run off the main thread.

pub mod ai;
pub mod books;
pub mod drives;
pub mod library;
pub mod retag;
pub mod system;

use std::path::Path;
use std::sync::Arc;

use jrip_core::tag::Cover;
use tauri::State;

use crate::state::App;

pub type Shared<'a> = State<'a, Arc<App>>;

pub fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Runs slow work on a thread that may block, such as a model reading photos.
pub async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(text)?
}

/// Loads a JPEG or PNG chosen or dropped by the user.
pub fn load_cover(path: &Path) -> Result<Cover, String> {
    let size = std::fs::metadata(path).map_err(text)?.len();
    if size > 20 * 1024 * 1024 {
        return Err("That image is larger than 20 MB".into());
    }
    Cover::from_bytes(std::fs::read(path).map_err(text)?)
        .ok_or_else(|| "Use a JPEG or PNG image".into())
}

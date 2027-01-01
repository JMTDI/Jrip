use std::path::PathBuf;

use jrip_core::retag::{self, Applied, Change, CleanupOptions, ScannedFile};
use jrip_core::tag::cleanup::{SpellingGroup, duplicate_spellings};
use jrip_core::tag::{self, Cover, Tags};

use super::{Shared, load_cover};
use crate::state::Guard;

#[tauri::command(async)]
pub fn scan_files(paths: Vec<PathBuf>) -> Vec<ScannedFile> {
    retag::scan(&paths)
}

#[tauri::command(async)]
pub fn cleanup_tags(app: Shared, mut tags: Vec<Tags>, options: CleanupOptions) -> Vec<Tags> {
    let known = app.library.guard().artists();
    retag::cleanup(&mut tags, &options, &known);
    tags
}

/// Names that are spelled more than one way, among these and the library.
#[tauri::command(async)]
pub fn duplicate_artists(app: Shared, names: Vec<String>) -> Vec<SpellingGroup> {
    let known = app.library.guard().artists();
    duplicate_spellings(names.iter().chain(&known).map(String::as_str))
}

#[tauri::command(async)]
pub fn file_cover(path: PathBuf) -> Option<String> {
    tag::read(&path).ok()?.cover.as_ref().map(Cover::data_url)
}

#[tauri::command(async)]
pub fn image_preview(path: PathBuf) -> Result<String, String> {
    load_cover(&path).map(|c| c.data_url())
}

#[tauri::command(async)]
pub fn apply_tags(
    app: Shared,
    changes: Vec<Change>,
    cover_path: Option<PathBuf>,
    refile: bool,
) -> Result<Vec<Applied>, String> {
    let cover = cover_path.as_deref().map(load_cover).transpose()?;
    let settings = app.settings();
    let root = refile.then(|| app.output_dir(&settings));
    let results = retag::apply(&changes, cover.as_ref(), &settings, root.as_deref());
    let mut library = app.library.guard();
    for (result, change) in results.iter().zip(&changes) {
        if result.error.is_none()
            && let Err(e) = library.retagged(&result.path, &result.new_path, &change.tags)
        {
            app.notice(format!("Library not saved: {e}"));
            break;
        }
    }
    Ok(results)
}

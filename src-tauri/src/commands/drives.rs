use std::path::PathBuf;

use jrip_core::model::AlbumMetadata;

use super::{Shared, load_cover, text};
use crate::jobs;
use crate::state::{DriveView, Guard};

#[tauri::command]
pub fn get_drives(app: Shared) -> Vec<DriveView> {
    app.views()
}

/// Forgets the current disc so it is read and looked up again.
#[tauri::command]
pub fn rescan(app: Shared, drive: Option<String>) {
    for (id, slot) in app.drives.guard().iter_mut() {
        if drive.as_ref().is_none_or(|d| d == id) && slot.job.is_none() {
            slot.disc = None;
            slot.failed = false;
            slot.error = None;
            slot.last = None;
        }
    }
    app.emit_drives();
}

#[tauri::command(async)]
pub fn select_match(app: Shared, drive: String, index: usize) -> Result<(), String> {
    let (generation, info, mut chosen) = {
        let mut drives = app.drives.guard();
        let disc = drives
            .get_mut(&drive)
            .and_then(|s| s.disc.as_mut())
            .ok_or("There is no disc in this drive")?;
        let chosen = disc.matches.get(index).cloned().ok_or("No such match")?;
        disc.identifying = true;
        (disc.generation, disc.info.clone(), chosen)
    };
    app.emit_drives();
    let settings = app.settings();
    let with_disc = |change: &mut dyn FnMut(&mut crate::state::Disc)| {
        if let Some(disc) = app
            .drives
            .guard()
            .get_mut(&drive)
            .and_then(|s| s.disc.as_mut())
            .filter(|d| d.generation == generation)
        {
            change(disc);
        }
    };
    let mut metadata = match app.metadata.select(&mut chosen, &info, &settings) {
        Ok(metadata) => metadata,
        Err(e) => {
            with_disc(&mut |d| d.identifying = false);
            app.emit_drives();
            return Err(text(e));
        }
    };
    if settings.unify_artists {
        metadata.use_known_spellings(&app.library.guard().artists());
    }
    let revision = app.next_number();
    with_disc(&mut |disc| {
        if let Some(slot) = disc.matches.get_mut(index) {
            slot.clone_from(&chosen);
        }
        disc.selected = Some(index);
        disc.metadata = metadata.clone();
        disc.revision = revision;
        disc.cover = None;
        disc.own_cover = false;
    });
    app.refresh_hints(&drive);
    app.emit_drives();
    let cover = app.metadata.cover(&chosen, &settings);
    with_disc(&mut |disc| {
        disc.identifying = false;
        match &cover {
            Ok(cover) => disc.cover.clone_from(cover),
            Err(e) => disc.errors.push(e.to_string()),
        }
    });
    app.emit_drives();
    Ok(())
}

/// Searches by name; the results replace the match list.
#[tauri::command(async)]
pub fn search_matches(
    app: Shared,
    drive: String,
    artist: String,
    title: String,
) -> Result<(), String> {
    let settings = app.settings();
    let result = app.metadata.search(artist.trim(), title.trim(), &settings);
    if result.matches.is_empty() {
        return Err(result
            .errors
            .first()
            .cloned()
            .unwrap_or_else(|| "Nothing found".into()));
    }
    let mut drives = app.drives.guard();
    let disc = drives
        .get_mut(&drive)
        .and_then(|s| s.disc.as_mut())
        .ok_or("There is no disc in this drive")?;
    disc.matches = result.matches;
    disc.selected = None;
    disc.errors = result.errors;
    drop(drives);
    app.emit_drives();
    Ok(())
}

/// Sets the cover from an image file, or removes it.
#[tauri::command(async)]
pub fn set_cover(app: Shared, drive: String, path: Option<PathBuf>) -> Result<(), String> {
    let cover = path.as_deref().map(load_cover).transpose()?;
    let mut drives = app.drives.guard();
    let disc = drives
        .get_mut(&drive)
        .and_then(|s| s.disc.as_mut())
        .ok_or("There is no disc in this drive")?;
    disc.own_cover = cover.is_some();
    disc.cover = cover;
    drop(drives);
    app.emit_drives();
    Ok(())
}

#[tauri::command(async)]
pub fn eject(app: Shared, drive: String) -> Result<(), String> {
    if app
        .drives
        .guard()
        .get(&drive)
        .is_some_and(|s| s.job.is_some())
    {
        return Err("Stop ripping before ejecting".into());
    }
    app.provider()?.eject(&drive).map_err(text)?;
    if let Some(slot) = app.drives.guard().get_mut(&drive) {
        slot.disc = None;
        slot.failed = false;
        slot.error = None;
    }
    app.emit_drives();
    Ok(())
}

#[tauri::command(async)]
pub fn start_rip(
    app: Shared,
    drive: String,
    metadata: AlbumMetadata,
    tracks: Vec<u8>,
) -> Result<(), String> {
    jobs::start_music(&app, &drive, metadata, tracks)
}

#[tauri::command]
pub fn cancel_rip(app: Shared, drive: String) {
    jobs::cancel(&app, &drive);
}

#[tauri::command]
pub fn dismiss_result(app: Shared, drive: String) {
    if let Some(slot) = app.drives.guard().get_mut(&drive) {
        slot.last = None;
    }
    app.emit_drives();
}

/// "Clean up tags" on the main screen.
#[tauri::command]
pub fn clean_metadata(app: Shared, mut metadata: AlbumMetadata) -> AlbumMetadata {
    let settings = app.settings();
    metadata.apply_cleanup(true, settings.feat_style);
    metadata.use_known_spellings(&app.library.guard().artists());
    metadata
}

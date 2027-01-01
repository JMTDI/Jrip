use std::path::PathBuf;

use jrip_core::job::AlbumJob;
use jrip_core::library::{Entry, Problem, Stats};
use jrip_core::rip::TrackStatus;
use jrip_core::tag::Cover;
use serde::Serialize;

use super::{Shared, text};
use crate::jobs;
use crate::state::Guard;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BookProblem {
    id: String,
    title: String,
    disc: u32,
    tracks: Vec<u8>,
    reasons: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryView {
    entries: Vec<Entry>,
    problems: Vec<Problem>,
    book_problems: Vec<BookProblem>,
    stats: Stats,
}

#[tauri::command(async)]
pub fn get_library(app: Shared) -> LibraryView {
    let book_problems = app
        .books
        .list()
        .into_iter()
        .flat_map(|project| {
            project
                .discs
                .iter()
                .filter_map(|disc| {
                    let bad: Vec<_> = disc
                        .tracks
                        .iter()
                        .filter(|t| t.status == Some(TrackStatus::Check))
                        .collect();
                    (!bad.is_empty()).then(|| BookProblem {
                        id: project.id.clone(),
                        title: project.info.title.clone(),
                        disc: disc.number,
                        tracks: bad.iter().map(|t| t.number).collect(),
                        reasons: bad.iter().map(|t| t.reason.clone()).collect(),
                    })
                })
                .collect::<Vec<_>>()
        })
        .collect();
    let library = app.library.guard();
    LibraryView {
        entries: library.entries().to_vec(),
        problems: library.problems().to_vec(),
        book_problems,
        stats: library.stats(),
    }
}

#[tauri::command(async)]
pub fn remove_entry(app: Shared, id: String) -> Result<(), String> {
    app.library.guard().remove_entry(&id).map_err(text)
}

#[tauri::command(async)]
pub fn dismiss_problem(app: Shared, id: String) -> Result<(), String> {
    app.library.guard().dismiss_problem(&id).map_err(text)
}

/// Re-reads the failed tracks, replacing their files. The disc must be in a drive.
#[tauri::command(async)]
pub fn retry_problem(app: Shared, id: String) -> Result<String, String> {
    let problem = app
        .library
        .guard()
        .problem(&id)
        .cloned()
        .ok_or("That problem is no longer listed")?;
    let (drive, disc_cover) = app
        .drives
        .guard()
        .iter()
        .find_map(|(id, slot)| {
            let disc = slot.disc.as_ref()?;
            (disc.disc_id == problem.disc_id).then(|| (id.clone(), disc.cover.clone()))
        })
        .ok_or_else(|| format!("Insert the disc “{}” to retry it", problem.metadata.album))?;
    let (tracks, replace) = problem.retry();
    let cover = problem
        .cover
        .as_ref()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(Cover::from_bytes)
        .or(disc_cover);
    let job = AlbumJob {
        metadata: problem.metadata.clone(),
        cover,
        tracks,
        replace,
    };
    let settings = jobs::settings_with_format(&app, problem.format);
    jobs::start_job(&app, &drive, job, settings)?;
    Ok(drive)
}

/// The files of the chosen library entries, for batch editing.
#[tauri::command(async)]
pub fn library_files(app: Shared, ids: Vec<String>) -> Vec<PathBuf> {
    let library = app.library.guard();
    let mut files: Vec<PathBuf> = Vec::new();
    for entry in ids.iter().filter_map(|id| library.entry(id)) {
        for track in &entry.tracks {
            if track.file.exists() && !files.contains(&track.file) {
                files.push(track.file.clone());
            }
        }
    }
    files
}

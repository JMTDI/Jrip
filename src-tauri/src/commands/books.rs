use std::path::PathBuf;

use jrip_core::audiobook::{self, BookInfo, BookProject, ChapterOp, DiscHints};
use jrip_core::tag::Cover;
use serde::Serialize;
use tauri::ipc::Response;

use super::{Shared, load_cover, text};
use crate::jobs;
use crate::state::{App, Guard};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BookSummary {
    id: String,
    title: String,
    author: String,
    series: String,
    disc_total: u32,
    discs_done: usize,
    next_disc: Option<u32>,
    exported: bool,
    updated: u64,
    cover: Option<PathBuf>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BookView {
    project: BookProject,
    cover: Option<String>,
    next_disc: Option<u32>,
    busy: bool,
    active: bool,
}

fn view(app: &App, project: BookProject) -> BookView {
    BookView {
        cover: app.books.cover(&project).map(|c| c.data_url()),
        next_disc: project.next_disc(),
        busy: app.busy_books.guard().contains(&project.id),
        active: app.active_book.guard().as_deref() == Some(project.id.as_str()),
        project,
    }
}

fn load(app: &App, id: &str) -> Result<BookProject, String> {
    app.books.load(id).map_err(text)
}

/// Loads a project for editing; ripping and exporting hold their own copy.
fn load_idle(app: &App, id: &str) -> Result<BookProject, String> {
    if app.busy_books.guard().contains(id) {
        return Err("Wait until ripping or exporting is finished".into());
    }
    load(app, id)
}

fn refresh_all(app: &App) {
    let drives: Vec<String> = app.drives.guard().keys().cloned().collect();
    for drive in drives {
        app.refresh_hints(&drive);
    }
    app.emit_drives();
}

#[tauri::command(async)]
pub fn list_books(app: Shared) -> Vec<BookSummary> {
    app.books
        .list()
        .into_iter()
        .map(|p| BookSummary {
            cover: p.cover.as_ref().map(|c| app.books.dir(&p.id).join(c)),
            disc_total: p.info.disc_total,
            discs_done: p.discs.iter().filter(|d| d.is_complete()).count(),
            next_disc: p.next_disc(),
            exported: !p.exported.is_empty(),
            updated: p.updated,
            title: p.info.title.clone(),
            author: p.info.author.clone(),
            series: p.info.series.clone(),
            id: p.id,
        })
        .collect()
}

/// Starts a book, taking the cover of the disc in `drive` if there is one.
#[tauri::command(async)]
pub fn create_book(app: Shared, info: BookInfo, drive: Option<String>) -> Result<BookView, String> {
    let mut project = app.books.create(info).map_err(text)?;
    let cover = drive.and_then(|d| {
        app.drives
            .guard()
            .get(&d)
            .and_then(|s| s.disc.as_ref())
            .and_then(|disc| disc.cover.clone())
    });
    if let Some(cover) = cover {
        app.books
            .set_cover(&mut project, Some(&cover))
            .map_err(text)?;
    }
    *app.active_book.guard() = Some(project.id.clone());
    refresh_all(&app);
    Ok(view(&app, project))
}

#[tauri::command(async)]
pub fn get_book(app: Shared, id: String) -> Result<BookView, String> {
    Ok(view(&app, load(&app, &id)?))
}

#[tauri::command(async)]
pub fn update_book(app: Shared, id: String, info: BookInfo) -> Result<BookView, String> {
    if info.title.trim().is_empty() {
        return Err("Give the book a title".into());
    }
    let mut project = load_idle(&app, &id)?;
    project.info = info;
    app.books.save(&mut project).map_err(text)?;
    refresh_all(&app);
    Ok(view(&app, project))
}

#[tauri::command(async)]
pub fn delete_book(app: Shared, id: String) -> Result<(), String> {
    load_idle(&app, &id)?;
    app.books.delete(&id).map_err(text)?;
    {
        let mut active = app.active_book.guard();
        if active.as_deref() == Some(id.as_str()) {
            *active = None;
        }
    }
    refresh_all(&app);
    Ok(())
}

#[tauri::command(async)]
pub fn set_book_cover(app: Shared, id: String, path: Option<PathBuf>) -> Result<BookView, String> {
    let cover: Option<Cover> = path.as_deref().map(load_cover).transpose()?;
    let mut project = load_idle(&app, &id)?;
    app.books
        .set_cover(&mut project, cover.as_ref())
        .map_err(text)?;
    Ok(view(&app, project))
}

/// Chooses which book newly inserted discs are added to.
#[tauri::command(async)]
pub fn use_book(app: Shared, id: Option<String>) {
    *app.active_book.guard() = id;
    refresh_all(&app);
}

#[tauri::command(async)]
pub fn rip_book(app: Shared, drive: String, id: String, number: Option<u32>) -> Result<(), String> {
    let number = match number {
        Some(n) => n,
        None => {
            let project = load(&app, &id)?;
            let info = app
                .drives
                .guard()
                .get(&drive)
                .and_then(|s| s.disc.as_ref())
                .map(|d| d.info.clone())
                .ok_or("There is no disc in this drive")?;
            audiobook::check_disc(&project, &info, &DiscHints::default()).disc_number
        }
    };
    jobs::start_book(&app, &drive, &id, number)
}

#[tauri::command(async)]
pub fn remove_book_disc(app: Shared, id: String, number: u32) -> Result<BookView, String> {
    let mut project = load_idle(&app, &id)?;
    app.books.remove_disc(&mut project, number).map_err(text)?;
    refresh_all(&app);
    Ok(view(&app, project))
}

#[tauri::command(async)]
pub fn retry_book_tracks(
    app: Shared,
    id: String,
    disc: u32,
    tracks: Vec<u8>,
) -> Result<BookView, String> {
    let mut project = load_idle(&app, &id)?;
    app.books
        .retry_tracks(&mut project, disc, &tracks)
        .map_err(text)?;
    *app.active_book.guard() = Some(id);
    refresh_all(&app);
    Ok(view(&app, project))
}

#[tauri::command(async)]
pub fn chapter_op(app: Shared, id: String, op: ChapterOp) -> Result<BookView, String> {
    let mut project = load_idle(&app, &id)?;
    let settings = app.settings();
    let ffmpeg = app.ffmpeg().map_err(text)?;
    audiobook::apply_chapter_op(&app.books, &mut project, &ffmpeg, &settings, op).map_err(text)?;
    app.books.save(&mut project).map_err(text)?;
    Ok(view(&app, project))
}

/// A short WAV clip around a point in a chapter.
#[tauri::command(async)]
pub fn preview_chapter(
    app: Shared,
    id: String,
    chapter: usize,
    offset: f64,
    radius: f64,
) -> Result<Response, String> {
    let mut project = load(&app, &id)?;
    let settings = app.settings();
    let ffmpeg = app.ffmpeg().map_err(text)?;
    let wav = audiobook::preview(
        &app.books,
        &mut project,
        &ffmpeg,
        &settings,
        chapter,
        offset,
        radius.clamp(0.5, 30.0),
    )
    .map_err(text)?;
    Ok(Response::new(wav))
}

#[tauri::command(async)]
pub fn export_book(app: Shared, id: String) -> Result<(), String> {
    jobs::start_export(&app, &id)
}

#[tauri::command]
pub fn cancel_export(app: Shared) {
    if let Some(cancel) = app.export.guard().as_ref() {
        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

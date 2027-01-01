//! Rips and exports run on their own threads and report back with events.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use jrip_core::audiobook::{self, BookRipContext, ExportContext};
use jrip_core::disc::DriveStatus;
use jrip_core::encode::AudioFormat;
use jrip_core::job::{self, AlbumJob, JobContext, JobResult};
use jrip_core::library::{Kind, Record};
use jrip_core::model::AlbumMetadata;
use jrip_core::notify::Notification;
use jrip_core::rip::verify::VerificationDb;
use jrip_core::rip::{RipEvent, RipStage, TrackReport};
use jrip_core::settings::Settings;
use jrip_core::tag::Cover;
use serde::Serialize;
use tauri::Emitter;

use crate::alerts;
use crate::state::{App, Guard, Job};

const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Outcome {
    Music {
        album: String,
        artist: String,
        cover: Option<String>,
        tracks: Vec<TrackReport>,
        directory: PathBuf,
        warnings: Vec<String>,
    },
    Book {
        book_id: String,
        title: String,
        disc_number: u32,
        next_disc: Option<u32>,
        problems: Vec<u8>,
        warnings: Vec<String>,
    },
    Failed {
        title: String,
        message: String,
        cancelled: bool,
    },
}

impl Outcome {
    fn failed(title: &str, error: &jrip_core::Error) -> Self {
        Outcome::Failed {
            title: title.to_string(),
            message: error.to_string(),
            cancelled: matches!(error, jrip_core::Error::Cancelled),
        }
    }

    /// Nothing to tell when the user cancelled.
    fn notification(&self) -> Option<Notification> {
        match self {
            Outcome::Music {
                album,
                artist,
                tracks,
                warnings,
                ..
            } => Some(Notification::music_done(album, artist, tracks, warnings)),
            Outcome::Book {
                title,
                disc_number,
                next_disc,
                problems,
                ..
            } => Some(Notification::book_disc_done(
                title,
                *disc_number,
                *next_disc,
                problems,
            )),
            Outcome::Failed {
                title,
                message,
                cancelled,
            } => (!cancelled).then(|| Notification::failed(title, message)),
        }
    }
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Progress<'a> {
    drive: &'a str,
    track: u8,
    stage: RipStage,
    fraction: f32,
    overall: f32,
}

#[derive(Serialize, Clone)]
struct Report<'a> {
    drive: &'a str,
    report: &'a TrackReport,
}

/// Overall progress. A whole music disc is read once before it is finished;
/// audiobook discs finish one track at a time.
fn overall(job: &Job, track: u8, stage: RipStage, fraction: f32) -> f32 {
    let count = job.tracks.len().max(1) as f32;
    let index = job.tracks.iter().position(|&t| t == track).unwrap_or(0) as f32;
    let value = match (job.kind, stage) {
        (Kind::Music, RipStage::Finishing) => 0.9 + 0.1 * (index + fraction) / count,
        (Kind::Music, _) => 0.9 * (index + fraction) / count,
        (Kind::Audiobook, RipStage::Finishing) => (index + 0.9 + 0.1 * fraction) / count,
        (Kind::Audiobook, _) => (index + 0.9 * fraction) / count,
    };
    value.clamp(job.overall, 1.0)
}

fn on_event(app: &App, drive: &str, event: RipEvent) {
    let mut drives = app.drives.guard();
    let Some(job) = drives.get_mut(drive).and_then(|s| s.job.as_mut()) else {
        return;
    };
    match event {
        RipEvent::Progress {
            track,
            stage,
            fraction,
        } => {
            let changed = job.track != track || job.stage != stage;
            job.overall = overall(job, track, stage, fraction);
            job.track = track;
            job.stage = stage;
            job.fraction = fraction;
            if changed || job.last_emit.elapsed() >= PROGRESS_INTERVAL {
                job.last_emit = Instant::now();
                let _ = app.handle.emit(
                    "progress",
                    Progress {
                        drive,
                        track,
                        stage,
                        fraction,
                        overall: job.overall,
                    },
                );
            }
        }
        RipEvent::Track { report } => {
            let _ = app.handle.emit(
                "track",
                Report {
                    drive,
                    report: &report,
                },
            );
            job.reports.insert(report.track, report);
        }
    }
}

/// Marks `drive` busy; the returned flag cancels the job.
fn claim(
    app: &App,
    drive: &str,
    kind: Kind,
    title: &str,
    cover: Option<String>,
    tracks: Vec<u8>,
) -> Result<Arc<AtomicBool>, String> {
    let mut drives = app.drives.guard();
    let slot = drives.get_mut(drive).ok_or("That drive is gone")?;
    if slot.job.is_some() {
        return Err("This drive is already busy".into());
    }
    let disc = slot.disc.as_ref().ok_or("There is no disc in this drive")?;
    let audio = disc.info.toc.audio_track_numbers();
    let tracks = if tracks.is_empty() {
        audio
    } else {
        audio.into_iter().filter(|n| tracks.contains(n)).collect()
    };
    let cancel = Arc::new(AtomicBool::new(false));
    slot.last = None;
    slot.job = Some(Job {
        cancel: cancel.clone(),
        kind,
        title: title.to_string(),
        cover,
        track: tracks.first().copied().unwrap_or(1),
        tracks,
        stage: RipStage::Reading,
        fraction: 0.0,
        overall: 0.0,
        reports: BTreeMap::new(),
        last_emit: Instant::now(),
    });
    Ok(cancel)
}

/// `ejected` drops the disc right away, so a swapped disc is always read again.
fn finish(app: &Arc<App>, drive: &str, outcome: Outcome, ejected: bool) {
    let notification = outcome.notification();
    if let Some(slot) = app.drives.guard().get_mut(drive) {
        slot.job = None;
        slot.last = Some(outcome);
        if ejected {
            slot.status = DriveStatus::NoDisc;
            slot.disc = None;
            slot.failed = false;
            slot.error = None;
        }
    }
    app.refresh_hints(drive);
    app.emit_drives();
    if let Some(notification) = notification {
        alerts::send(app, notification);
    }
}

pub fn cancel(app: &App, drive: &str) {
    if let Some(job) = app.drives.guard().get(drive).and_then(|s| s.job.as_ref()) {
        job.cancel.store(true, Ordering::Relaxed);
    }
}

pub fn start_music(
    app: &Arc<App>,
    drive: &str,
    metadata: AlbumMetadata,
    tracks: Vec<u8>,
) -> Result<(), String> {
    let cover = disc_cover(app, drive);
    let job = AlbumJob {
        metadata,
        cover,
        tracks,
        replace: BTreeMap::new(),
    };
    start_job(app, drive, job, app.settings())
}

fn disc_cover(app: &App, drive: &str) -> Option<Cover> {
    app.drives
        .guard()
        .get(drive)
        .and_then(|s| s.disc.as_ref())
        .and_then(|d| d.cover.clone())
}

/// Runs a music rip, including retries that replace files.
pub fn start_job(
    app: &Arc<App>,
    drive: &str,
    job: AlbumJob,
    settings: Settings,
) -> Result<(), String> {
    let provider = app.provider()?;
    let cover = job.cover.as_ref().map(Cover::data_url);
    let cancel = claim(
        app,
        drive,
        Kind::Music,
        &job.metadata.album,
        cover.clone(),
        job.tracks.clone(),
    )?;
    app.emit_drives();
    let app = app.clone();
    let drive = drive.to_string();
    std::thread::spawn(move || {
        let run = || -> jrip_core::Result<JobResult> {
            let ffmpeg = app.ffmpeg()?;
            let output_dir = app.output_dir(&settings);
            let database = settings
                .ctdb_enabled
                .then(|| app.metadata.verification_db());
            let ctx = JobContext {
                settings: &settings,
                output_dir: &output_dir,
                ffmpeg: &ffmpeg,
                database: database.as_ref().map(|d| d as &dyn VerificationDb),
            };
            job::rip_disc(provider.as_ref(), &drive, &job, &ctx, &cancel, &mut |e| {
                on_event(&app, &drive, e)
            })
        };
        let mut ejected = false;
        let outcome = match run() {
            Ok(mut result) => {
                ejected = result.ejected;
                let recorded = app.library.guard().record(Record {
                    kind: Kind::Music,
                    result: &result,
                    metadata: &job.metadata,
                    cover: job.cover.as_ref(),
                    format: settings.format,
                });
                if let Err(e) = recorded {
                    result.warnings.push(format!("Library not saved: {e}"));
                }
                if let Some(e) = &result.report.database_error {
                    result.warnings.push(format!("Verification database: {e}"));
                }
                Outcome::Music {
                    album: job.metadata.album.clone(),
                    artist: job.metadata.album_artist.clone(),
                    cover,
                    tracks: result.report.tracks,
                    directory: result.directory,
                    warnings: result.warnings,
                }
            }
            Err(e) => Outcome::failed(&job.metadata.album, &e),
        };
        finish(&app, &drive, outcome, ejected);
    });
    Ok(())
}

/// The settings a retry needs: the same format as the original rip.
pub fn settings_with_format(app: &App, format: AudioFormat) -> Settings {
    Settings {
        format,
        ..app.settings()
    }
}

pub fn start_book(app: &Arc<App>, drive: &str, book: &str, number: u32) -> Result<(), String> {
    let provider = app.provider()?;
    let mut project = app.books.load(book).map_err(|e| e.to_string())?;
    let missing = project
        .disc(number)
        .map(|d| d.missing_tracks())
        .unwrap_or_default();
    if !app.busy_books.guard().insert(book.to_string()) {
        return Err("This audiobook is already being ripped in another drive".into());
    }
    let title = format!("{} · disc {number}", project.info.title);
    let cover = app.books.cover(&project).map(|c| c.data_url());
    let claimed = claim(app, drive, Kind::Audiobook, &title, cover, missing);
    let cancel = match claimed {
        Ok(cancel) => cancel,
        Err(e) => {
            app.busy_books.guard().remove(book);
            return Err(e);
        }
    };
    *app.active_book.guard() = Some(book.to_string());
    app.emit_drives();
    let _ = app.handle.emit("books", ());
    let app = app.clone();
    let drive = drive.to_string();
    let settings = app.settings();
    std::thread::spawn(move || {
        let mut run = || {
            let ffmpeg = app.ffmpeg()?;
            let database = settings
                .ctdb_enabled
                .then(|| app.metadata.verification_db());
            let ctx = BookRipContext {
                settings: &settings,
                books: &app.books,
                ffmpeg: &ffmpeg,
                database: database.as_ref().map(|d| d as &dyn VerificationDb),
            };
            audiobook::rip_disc(
                provider.as_ref(),
                &drive,
                &mut project,
                number,
                &ctx,
                &cancel,
                &mut |e| on_event(&app, &drive, e),
            )
        };
        let result = run();
        app.busy_books.guard().remove(&project.id);
        let ejected = result.as_ref().is_ok_and(|r| r.ejected);
        let outcome = match result {
            Ok(result) => {
                if result.next_disc.is_none() {
                    let mut active = app.active_book.guard();
                    if active.as_deref() == Some(project.id.as_str()) {
                        *active = None;
                    }
                }
                Outcome::Book {
                    book_id: project.id.clone(),
                    title: project.info.title.clone(),
                    disc_number: result.disc_number,
                    next_disc: result.next_disc,
                    problems: result.problems,
                    warnings: result.warnings,
                }
            }
            Err(e) => Outcome::failed(&title, &e),
        };
        let _ = app.handle.emit("books", ());
        finish(&app, &drive, outcome, ejected);
    });
    Ok(())
}

#[derive(Serialize, Clone)]
#[serde(tag = "type", rename_all = "camelCase")]
enum ExportEvent {
    Progress {
        id: String,
        fraction: f32,
    },
    Done {
        id: String,
        directory: PathBuf,
        warnings: Vec<String>,
    },
    Failed {
        id: String,
        message: String,
        cancelled: bool,
    },
}

pub fn start_export(app: &Arc<App>, book: &str) -> Result<(), String> {
    let mut project = app.books.load(book).map_err(|e| e.to_string())?;
    let mut export = app.export.guard();
    if export.is_some() {
        return Err("Another audiobook is being exported".into());
    }
    if !app.busy_books.guard().insert(book.to_string()) {
        return Err("Wait until the disc is ripped".into());
    }
    let cancel = Arc::new(AtomicBool::new(false));
    *export = Some(cancel.clone());
    drop(export);
    // Locks the chapter editor now rather than at the first progress report.
    let _ = app.handle.emit(
        "export",
        ExportEvent::Progress {
            id: project.id.clone(),
            fraction: 0.0,
        },
    );
    let app = app.clone();
    std::thread::spawn(move || {
        let id = project.id.clone();
        let settings = app.settings();
        let mut last = Instant::now();
        let mut run = || -> jrip_core::Result<_> {
            let ffmpeg = app.ffmpeg()?;
            let output_dir = app.output_dir(&settings);
            let ctx = ExportContext {
                settings: &settings,
                output_dir: &output_dir,
                ffmpeg: &ffmpeg,
            };
            audiobook::export(&app.books, &mut project, &ctx, &cancel, &mut |fraction| {
                if last.elapsed() >= PROGRESS_INTERVAL {
                    last = Instant::now();
                    let _ = app.handle.emit(
                        "export",
                        ExportEvent::Progress {
                            id: id.clone(),
                            fraction,
                        },
                    );
                }
            })
        };
        let result = run();
        let event = match result {
            Ok(mut result) => {
                let cover = app.books.cover(&project);
                if let Err(e) =
                    app.library
                        .guard()
                        .record_book(&project, &result.files, cover.as_ref())
                {
                    result.warnings.push(format!("Library not saved: {e}"));
                }
                ExportEvent::Done {
                    id: id.clone(),
                    directory: result.directory,
                    warnings: result.warnings,
                }
            }
            Err(e) => ExportEvent::Failed {
                id: id.clone(),
                cancelled: matches!(e, jrip_core::Error::Cancelled),
                message: e.to_string(),
            },
        };
        app.busy_books.guard().remove(&id);
        *app.export.guard() = None;
        let notification = match &event {
            ExportEvent::Done { warnings, .. } => {
                Some(Notification::export_done(&project.info.title, warnings))
            }
            ExportEvent::Failed {
                message,
                cancelled: false,
                ..
            } => Some(Notification::export_failed(&project.info.title, message)),
            _ => None,
        };
        let _ = app.handle.emit("export", event);
        if let Some(notification) = notification {
            alerts::send(&app, notification);
        }
    });
    Ok(())
}

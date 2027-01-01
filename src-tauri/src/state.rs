//! Shared application state and the drive snapshot shown by the UI.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use jrip_core::audiobook::{self, BookProject, BookStore, DiscHints, DiscState};
use jrip_core::disc::cdio::CdioDriveProvider;
use jrip_core::disc::mock::MockDriveProvider;
use jrip_core::disc::{DiscInfo, DriveInfo, DriveProvider, DriveStatus};
use jrip_core::encode::Ffmpeg;
use jrip_core::library::{Kind, Library};
use jrip_core::metadata::{Metadata, ReleaseMatch, rejoice};
use jrip_core::model::AlbumMetadata;
use jrip_core::rip::{RipStage, TrackReport};
use jrip_core::settings::Settings;
use jrip_core::tag::Cover;
use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::jobs::Outcome;

pub trait Guard<T> {
    /// Locks, ignoring poisoning so one failed thread cannot freeze the app.
    fn guard(&self) -> MutexGuard<'_, T>;
}

impl<T> Guard<T> for Mutex<T> {
    fn guard(&self) -> MutexGuard<'_, T> {
        self.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub struct App {
    pub handle: AppHandle,
    pub data_dir: PathBuf,
    pub music_dir: PathBuf,
    pub settings: Mutex<Settings>,
    pub provider: Option<Arc<dyn DriveProvider>>,
    pub provider_error: Option<String>,
    pub metadata: Metadata,
    pub library: Mutex<Library>,
    pub books: BookStore,
    pub drives: Mutex<BTreeMap<String, Slot>>,
    /// The audiobook newly inserted discs belong to.
    pub active_book: Mutex<Option<String>>,
    pub busy_books: Mutex<HashSet<String>>,
    pub export: Mutex<Option<Arc<AtomicBool>>>,
    library_dirs: Vec<PathBuf>,
    ffmpeg: Mutex<Option<(String, Ffmpeg)>>,
    counter: AtomicU64,
}

pub struct Slot {
    pub info: DriveInfo,
    pub status: DriveStatus,
    pub disc: Option<Disc>,
    /// The disc could not be read; wait for it to change before retrying.
    pub failed: bool,
    pub error: Option<String>,
    pub job: Option<Job>,
    pub last: Option<Outcome>,
}

impl Slot {
    pub fn new(info: DriveInfo) -> Self {
        Slot {
            info,
            status: DriveStatus::Unknown,
            disc: None,
            failed: false,
            error: None,
            job: None,
            last: None,
        }
    }
}

pub struct Disc {
    pub info: DiscInfo,
    pub disc_id: String,
    /// Changes with every disc read, so late lookups can be dropped.
    pub generation: u64,
    /// Changes when the metadata is replaced, so the UI discards its draft.
    pub revision: u64,
    pub identifying: bool,
    pub matches: Vec<ReleaseMatch>,
    pub selected: Option<usize>,
    pub metadata: AlbumMetadata,
    pub cover: Option<Cover>,
    /// The user chose the cover, so a photo of another album keeps it.
    pub own_cover: bool,
    pub errors: Vec<String>,
    pub duplicates: Vec<Duplicate>,
    pub book: Option<BookHint>,
}

impl Disc {
    /// Shows a problem once, even if two lookups ran into it.
    pub fn report(&mut self, error: impl ToString) {
        let error = error.to_string();
        if !self.errors.contains(&error) {
            self.errors.push(error);
        }
    }
}

pub struct Job {
    pub cancel: Arc<AtomicBool>,
    pub kind: Kind,
    pub title: String,
    pub cover: Option<String>,
    pub tracks: Vec<u8>,
    pub track: u8,
    pub stage: RipStage,
    pub fraction: f32,
    pub overall: f32,
    pub reports: BTreeMap<u8, TrackReport>,
    pub last_emit: Instant,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Duplicate {
    pub album: String,
    pub ripped_at: u64,
    pub directory: PathBuf,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BookHint {
    pub id: String,
    pub title: String,
    pub author: String,
    pub disc_number: u32,
    pub disc_total: u32,
    pub state: DiscState,
    pub warnings: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveView {
    id: String,
    name: String,
    status: DriveStatus,
    error: Option<String>,
    disc: Option<DiscView>,
    job: Option<JobView>,
    last: Option<Outcome>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DiscView {
    disc_id: String,
    revision: u64,
    tracks: Vec<TocView>,
    identifying: bool,
    matches: Vec<MatchView>,
    selected: Option<usize>,
    metadata: AlbumMetadata,
    /// Tracks the Rejoice Music filters leave unticked.
    skipped: Vec<rejoice::Skipped>,
    cover: Option<String>,
    cd_text: bool,
    errors: Vec<String>,
    duplicates: Vec<Duplicate>,
    book: Option<BookHint>,
}

#[derive(Serialize)]
struct TocView {
    number: u8,
    seconds: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MatchView {
    source: jrip_core::metadata::MatchSource,
    id: String,
    title: String,
    artist: String,
    date: String,
    country: String,
    label: String,
    catalog: String,
    barcode: String,
    format: String,
    disambiguation: String,
    exact: bool,
    track_count: Option<u32>,
}

impl From<&ReleaseMatch> for MatchView {
    fn from(m: &ReleaseMatch) -> Self {
        MatchView {
            source: m.source,
            id: m.id.clone(),
            title: m.title.clone(),
            artist: m.artist.clone(),
            date: m.date.clone(),
            country: m.country.clone(),
            label: m.label.clone(),
            catalog: m.catalog.clone(),
            barcode: m.barcode.clone(),
            format: m.format.clone(),
            disambiguation: m.disambiguation.clone(),
            exact: m.exact,
            track_count: m.track_count,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct JobView {
    kind: Kind,
    title: String,
    cover: Option<String>,
    tracks: Vec<u8>,
    track: u8,
    stage: RipStage,
    fraction: f32,
    overall: f32,
    reports: Vec<TrackReport>,
}

impl App {
    pub fn new(
        handle: AppHandle,
        data_dir: PathBuf,
        music_dir: PathBuf,
        libs: Vec<PathBuf>,
    ) -> Self {
        let (provider, provider_error): (Option<Arc<dyn DriveProvider>>, _) =
            match std::env::var("JRIP_MOCK_DRIVE") {
                Ok(preset) => (Some(Arc::new(MockDriveProvider::demo(&preset))), None),
                Err(_) => match CdioDriveProvider::new(&libs) {
                    Ok(provider) => (Some(Arc::new(provider)), None),
                    Err(e) => (None, Some(e.to_string())),
                },
            };
        App {
            handle,
            settings: Mutex::new(Settings::load(&data_dir.join("settings.json"))),
            library: Mutex::new(Library::open(&data_dir)),
            books: BookStore::new(data_dir.join("books")),
            metadata: Metadata::default(),
            provider,
            provider_error,
            drives: Mutex::default(),
            active_book: Mutex::default(),
            busy_books: Mutex::default(),
            export: Mutex::default(),
            library_dirs: libs,
            ffmpeg: Mutex::default(),
            counter: AtomicU64::new(1),
            data_dir,
            music_dir,
        }
    }

    pub fn next_number(&self) -> u64 {
        self.counter.fetch_add(1, Ordering::Relaxed)
    }

    pub fn settings(&self) -> Settings {
        self.settings.guard().clone()
    }

    pub fn settings_path(&self) -> PathBuf {
        self.data_dir.join("settings.json")
    }

    pub fn output_dir(&self, settings: &Settings) -> PathBuf {
        settings.output_directory(&self.music_dir)
    }

    pub fn ffmpeg(&self) -> jrip_core::Result<Ffmpeg> {
        let configured = self.settings.guard().ffmpeg_path.trim().to_string();
        let mut cache = self.ffmpeg.guard();
        if let Some((path, ffmpeg)) = cache.as_ref()
            && *path == configured
        {
            return Ok(ffmpeg.clone());
        }
        let path = (!configured.is_empty()).then(|| Path::new(&configured));
        let ffmpeg = Ffmpeg::locate(path, &self.library_dirs)?;
        *cache = Some((configured, ffmpeg.clone()));
        Ok(ffmpeg)
    }

    pub fn provider(&self) -> Result<Arc<dyn DriveProvider>, String> {
        self.provider.clone().ok_or_else(|| {
            self.provider_error
                .clone()
                .unwrap_or_else(|| "CD drives are not available".into())
        })
    }

    pub fn views(&self) -> Vec<DriveView> {
        let settings = self.settings();
        self.drives
            .guard()
            .values()
            .map(|slot| view(slot, &settings))
            .collect()
    }

    pub fn emit_drives(&self) {
        let _ = self.handle.emit("drives", &self.views());
    }

    pub fn notice(&self, message: impl Into<String>) {
        let _ = self.handle.emit("notice", message.into());
    }

    /// Recomputes duplicate and audiobook hints for the disc in `drive`.
    pub fn refresh_hints(&self, drive: &str) {
        let Some((generation, info, metadata)) = self.drives.guard().get(drive).and_then(|s| {
            s.disc
                .as_ref()
                .map(|d| (d.generation, d.info.clone(), d.metadata.clone()))
        }) else {
            return;
        };
        let disc_id = info.disc_id();
        let duplicates: Vec<Duplicate> = self
            .library
            .guard()
            .duplicates(&disc_id)
            .into_iter()
            .filter(|e| e.kind == Kind::Music)
            .map(|e| Duplicate {
                album: e.album.clone(),
                ripped_at: e.ripped_at,
                directory: e.directory.clone(),
            })
            .collect();
        let book = self.book_hint(&info, &metadata, !duplicates.is_empty());
        if let Some(disc) = self
            .drives
            .guard()
            .get_mut(drive)
            .and_then(|s| s.disc.as_mut())
            .filter(|d| d.generation == generation)
        {
            disc.duplicates = duplicates;
            disc.book = book;
        }
    }

    fn book_hint(
        &self,
        info: &DiscInfo,
        metadata: &AlbumMetadata,
        in_library: bool,
    ) -> Option<BookHint> {
        let hints = DiscHints {
            musicbrainz_release: Some(metadata.musicbrainz_release.clone())
                .filter(|r| !r.is_empty()),
            disc_number: (metadata.disc_total > 1).then_some(metadata.disc_number),
            title: Some(metadata.album.clone()).filter(|t| !t.is_empty()),
            in_music_library: in_library,
        };
        let check = |project: &BookProject| {
            let result = audiobook::check_disc(project, info, &hints);
            BookHint {
                id: project.id.clone(),
                title: project.info.title.clone(),
                author: project.info.author.clone(),
                disc_number: result.disc_number,
                disc_total: project.info.disc_total,
                state: result.state,
                warnings: result.warnings,
            }
        };
        let projects = self.books.list();
        if let Some(hint) = projects
            .iter()
            .map(check)
            .find(|h| h.state != DiscState::New)
        {
            return Some(hint);
        }
        let active = self.active_book.guard().clone()?;
        let project = projects.iter().find(|p| p.id == active)?;
        project.next_disc().map(|_| check(project))
    }
}

fn view(slot: &Slot, settings: &Settings) -> DriveView {
    DriveView {
        id: slot.info.id.clone(),
        name: slot.info.name.clone(),
        status: slot.status,
        error: slot.error.clone(),
        disc: slot.disc.as_ref().map(|d| DiscView {
            disc_id: d.disc_id.clone(),
            revision: d.revision,
            tracks: d
                .info
                .toc
                .audio_track_numbers()
                .into_iter()
                .map(|n| TocView {
                    number: n,
                    seconds: d.info.toc.track_seconds(n),
                })
                .collect(),
            identifying: d.identifying,
            matches: d.matches.iter().map(MatchView::from).collect(),
            selected: d.selected,
            metadata: d.metadata.clone(),
            skipped: rejoice::skipped(&d.metadata, settings),
            cover: d.cover.as_ref().map(Cover::data_url),
            cd_text: d.info.cdtext.is_some(),
            errors: d.errors.clone(),
            duplicates: d.duplicates.clone(),
            book: d.book.clone(),
        }),
        job: slot.job.as_ref().map(|j| JobView {
            kind: j.kind,
            title: j.title.clone(),
            cover: j.cover.clone(),
            tracks: j.tracks.clone(),
            track: j.track,
            stage: j.stage,
            fraction: j.fraction,
            overall: j.overall,
            reports: j.reports.values().cloned().collect(),
        }),
        last: slot.last.clone(),
    }
}

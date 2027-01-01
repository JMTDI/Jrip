//! Audiobook projects: one book across many discs, ripped to lossless staging
//! files, arranged into chapters, then exported as M4B or MP3.

pub mod analyze;
pub mod chapters;
mod export;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

use serde::{Deserialize, Serialize};

pub use chapters::{Chapter, Segment};
pub use export::{ChapterOp, ExportContext, ExportResult, apply_chapter_op, export, preview};

use crate::disc::{DiscInfo, DriveProvider, SAMPLES_PER_SECTOR, Toc};
use crate::encode::{AudioFormat, Ffmpeg, Quality};
use crate::error::{Error, Result};
use crate::library::now;
use crate::rip::verify::{DbEntry, VerificationDb};
use crate::rip::{RipEvent, RipOptions, RipOutput, TrackOutput, TrackStatus, rip};
use crate::settings::Settings;
use crate::store;
use crate::tag::{Cover, cleanup};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BookOutput {
    #[default]
    M4b,
    Mp3,
}

/// The details entered once for the whole book.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BookInfo {
    pub title: String,
    pub author: String,
    pub narrator: String,
    pub series: String,
    pub series_number: String,
    pub year: Option<u32>,
    pub genre: String,
    /// 0 when unknown.
    pub disc_total: u32,
    pub output: BookOutput,
    /// Join chapters that run across a disc change.
    pub auto_join: bool,
    pub musicbrainz_release: String,
}

impl Default for BookInfo {
    fn default() -> Self {
        BookInfo {
            title: String::new(),
            author: String::new(),
            narrator: String::new(),
            series: String::new(),
            series_number: String::new(),
            year: None,
            genre: "Audiobook".into(),
            disc_total: 0,
            output: BookOutput::M4b,
            auto_join: true,
            musicbrainz_release: String::new(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BookTrack {
    pub number: u8,
    pub samples: u64,
    /// `None` until ripped.
    pub status: Option<TrackStatus>,
    pub reason: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BookDisc {
    pub number: u32,
    pub disc_id: String,
    pub tracks: Vec<BookTrack>,
    /// Measured for volume leveling.
    pub loudness: Option<f64>,
}

impl BookDisc {
    pub fn missing_tracks(&self) -> Vec<u8> {
        self.tracks
            .iter()
            .filter(|t| t.status.is_none())
            .map(|t| t.number)
            .collect()
    }

    pub fn is_complete(&self) -> bool {
        self.missing_tracks().is_empty()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BookProject {
    pub id: String,
    pub info: BookInfo,
    /// File name inside the project folder.
    pub cover: Option<String>,
    pub discs: Vec<BookDisc>,
    pub chapters: Vec<Chapter>,
    pub exported: Vec<PathBuf>,
    pub created: u64,
    pub updated: u64,
}

impl BookProject {
    pub fn disc(&self, number: u32) -> Option<&BookDisc> {
        self.discs.iter().find(|d| d.number == number)
    }

    /// The disc to ask for next, or `None` when every disc is in.
    pub fn next_disc(&self) -> Option<u32> {
        if let Some(partial) = self.discs.iter().find(|d| !d.is_complete()) {
            return Some(partial.number);
        }
        let next = (1..)
            .find(|n| self.disc(*n).is_none())
            .expect("finite disc list");
        (self.info.disc_total == 0 || next <= self.info.disc_total).then_some(next)
    }
}

/// Projects stored one folder each.
pub struct BookStore {
    root: PathBuf,
}

impl BookStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        BookStore { root: root.into() }
    }

    pub fn dir(&self, id: &str) -> PathBuf {
        self.root.join(id)
    }

    pub fn track_path(&self, id: &str, disc: u32, track: u8) -> PathBuf {
        self.dir(id)
            .join("discs")
            .join(disc.to_string())
            .join(format!("{track:02}.flac"))
    }

    fn file(&self, id: &str) -> PathBuf {
        self.dir(id).join("project.json")
    }

    pub fn list(&self) -> Vec<BookProject> {
        let Ok(entries) = std::fs::read_dir(&self.root) else {
            return Vec::new();
        };
        let mut books: Vec<BookProject> = entries
            .flatten()
            .filter_map(|e| self.load(&e.file_name().to_string_lossy()).ok())
            .collect();
        books.sort_by(|a, b| b.updated.cmp(&a.updated).then_with(|| a.id.cmp(&b.id)));
        books
    }

    pub fn load(&self, id: &str) -> Result<BookProject> {
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Err(Error::other("Unknown audiobook"));
        }
        let path = self.file(id);
        let text = std::fs::read_to_string(&path).map_err(Error::file(&path))?;
        serde_json::from_str(&text).map_err(|e| Error::other(format!("{}: {e}", path.display())))
    }

    pub fn save(&self, project: &mut BookProject) -> Result<()> {
        project.updated = now();
        store::save(&self.file(&project.id), project)
    }

    pub fn create(&self, info: BookInfo) -> Result<BookProject> {
        if info.title.trim().is_empty() {
            return Err(Error::other("Give the book a title"));
        }
        let mut n = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        while self.dir(&format!("{n:x}")).exists() {
            n += 1;
        }
        let mut project = BookProject {
            id: format!("{n:x}"),
            info,
            created: now(),
            ..BookProject::default()
        };
        self.save(&mut project)?;
        Ok(project)
    }

    pub fn delete(&self, id: &str) -> Result<()> {
        self.load(id)?;
        let dir = self.dir(id);
        std::fs::remove_dir_all(&dir).map_err(Error::file(&dir))
    }

    /// Forgets a wrongly ripped disc and its audio.
    pub fn remove_disc(&self, project: &mut BookProject, number: u32) -> Result<()> {
        project.discs.retain(|d| d.number != number);
        chapters::remove_disc(&mut project.chapters, number);
        let dir = self.dir(&project.id).join("discs").join(number.to_string());
        if dir.is_dir() {
            std::fs::remove_dir_all(&dir).map_err(Error::file(&dir))?;
        }
        self.save(project)
    }

    /// Marks tracks to be ripped again the next time the disc is inserted.
    pub fn retry_tracks(
        &self,
        project: &mut BookProject,
        number: u32,
        tracks: &[u8],
    ) -> Result<()> {
        for disc in project.discs.iter_mut().filter(|d| d.number == number) {
            disc.loudness = None;
            for track in disc
                .tracks
                .iter_mut()
                .filter(|t| tracks.contains(&t.number))
            {
                track.status = None;
                track.reason.clear();
            }
        }
        self.save(project)
    }

    pub fn set_cover(&self, project: &mut BookProject, cover: Option<&Cover>) -> Result<()> {
        if let Some(old) = project.cover.take() {
            let _ = std::fs::remove_file(self.dir(&project.id).join(old));
        }
        if let Some(cover) = cover {
            let name = format!("cover.{}", cover.extension());
            let path = self.dir(&project.id).join(&name);
            std::fs::write(&path, &cover.data).map_err(Error::file(&path))?;
            project.cover = Some(name);
        }
        self.save(project)
    }

    pub fn cover(&self, project: &BookProject) -> Option<Cover> {
        let name = project.cover.as_ref()?;
        let data = std::fs::read(self.dir(&project.id).join(name)).ok()?;
        Cover::from_bytes(data)
    }
}

/// What is known about an inserted disc besides its table of contents.
#[derive(Debug, Clone, Default)]
pub struct DiscHints {
    pub musicbrainz_release: Option<String>,
    pub disc_number: Option<u32>,
    /// Album title from metadata or CD-TEXT.
    pub title: Option<String>,
    /// The disc was already ripped as music.
    pub in_music_library: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DiscState {
    New,
    /// Partly ripped; ripping continues with the missing tracks.
    Resume,
    /// Already fully ripped.
    Repeated,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscCheck {
    pub disc_number: u32,
    pub state: DiscState,
    pub warnings: Vec<String>,
}

/// "Treasure Island (Disc 2)" and "Treasure Island CD 1" are the same book.
fn book_name(title: &str) -> String {
    let mut text = cleanup::fold(title);
    let words: Vec<&str> = text.split(' ').collect();
    let cut = words.iter().position(|w| {
        let w = w.trim_start_matches('(').trim_start_matches('[');
        matches!(w, "disc" | "disk" | "cd" | "part")
    });
    if let Some(i) = cut.filter(|&i| i > 0) {
        text = words[..i].join(" ");
    }
    text.chars().filter(|c| c.is_alphanumeric()).collect()
}

/// Says where an inserted disc fits and warns about wrong or repeated discs.
pub fn check_disc(project: &BookProject, info: &DiscInfo, hints: &DiscHints) -> DiscCheck {
    let disc_id = info.disc_id();
    if let Some(disc) = project.discs.iter().find(|d| d.disc_id == disc_id) {
        let (state, warnings) = if disc.is_complete() {
            let next = match project.next_disc() {
                Some(n) => format!(" Insert disc {n}."),
                None => " Every disc is already in.".into(),
            };
            (
                DiscState::Repeated,
                vec![format!("This is disc {} again.{next}", disc.number)],
            )
        } else {
            (DiscState::Resume, Vec::new())
        };
        return DiscCheck {
            disc_number: disc.number,
            state,
            warnings,
        };
    }

    let expected = project
        .next_disc()
        .unwrap_or_else(|| project.discs.iter().map(|d| d.number).max().unwrap_or(0) + 1);
    let mut number = expected;
    let mut warnings = Vec::new();
    if let Some(hint) = hints.disc_number.filter(|&n| n > 0 && n != expected) {
        warnings.push(format!(
            "This looks like disc {hint}, but disc {expected} is next."
        ));
        if project.disc(hint).is_none() {
            number = hint;
        }
    }
    let release = &project.info.musicbrainz_release;
    if let Some(other) = &hints.musicbrainz_release
        && !release.is_empty()
        && other != release
    {
        warnings.push("This disc belongs to a different release than the earlier discs.".into());
    }
    if let Some(title) = &hints.title {
        let (disc_name, ours) = (book_name(title), book_name(&project.info.title));
        if !disc_name.is_empty() && !ours.contains(&disc_name) && !disc_name.contains(&ours) {
            warnings.push(format!(
                "The disc says “{title}”, not “{}”.",
                project.info.title
            ));
        }
    }
    if hints.in_music_library {
        warnings.push("This disc was already ripped as music.".into());
    }
    let total = project.info.disc_total;
    if total > 0 && number > total {
        warnings.push(format!("The book has only {total} discs."));
    }
    DiscCheck {
        disc_number: number,
        state: DiscState::New,
        warnings,
    }
}

/// Asks the database once per disc, however often the engine runs.
struct CachedDb<'a> {
    inner: &'a dyn VerificationDb,
    cache: Mutex<Option<std::result::Result<Vec<DbEntry>, String>>>,
}

impl VerificationDb for CachedDb<'_> {
    fn name(&self) -> &str {
        self.inner.name()
    }

    fn lookup(&self, toc: &Toc) -> Result<Vec<DbEntry>> {
        let mut cache = self.cache.lock().unwrap();
        cache
            .get_or_insert_with(|| self.inner.lookup(toc).map_err(|e| e.to_string()))
            .clone()
            .map_err(Error::Network)
    }
}

/// Writes tracks into the project's staging folder.
struct Staging<'a> {
    ffmpeg: &'a Ffmpeg,
    codec: Vec<String>,
    paths: BTreeMap<u8, PathBuf>,
}

impl RipOutput for Staging<'_> {
    fn create(&mut self, track: u8) -> Result<Box<dyn TrackOutput>> {
        let path = self.paths.get(&track).ok_or(Error::NoAudio)?;
        Ok(Box::new(self.ffmpeg.encoder(path, &self.codec, None)?))
    }
}

pub struct BookRipContext<'a> {
    pub settings: &'a Settings,
    pub books: &'a BookStore,
    pub ffmpeg: &'a Ffmpeg,
    pub database: Option<&'a dyn VerificationDb>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscResult {
    pub disc_number: u32,
    pub warnings: Vec<String>,
    /// Tracks labelled "Check this".
    pub problems: Vec<u8>,
    pub next_disc: Option<u32>,
}

/// Rips the missing tracks of disc `number`, saving progress after each one.
pub fn rip_disc(
    provider: &dyn DriveProvider,
    drive: &str,
    project: &mut BookProject,
    number: u32,
    ctx: &BookRipContext<'_>,
    cancel: &AtomicBool,
    events: &mut dyn FnMut(RipEvent),
) -> Result<DiscResult> {
    let books = ctx.books;
    let mut reader = provider.open(drive)?;
    let info = reader.info().clone();
    let disc_id = info.disc_id();
    if let Some(other) = project.discs.iter().find(|d| d.number == number)
        && other.disc_id != disc_id
    {
        return Err(Error::other(format!(
            "Disc {number} was started with a different CD"
        )));
    }
    let tracks: Vec<BookTrack> = info
        .toc
        .audio_track_numbers()
        .into_iter()
        .map(|n| BookTrack {
            number: n,
            samples: info
                .toc
                .track_range(n)
                .map_or(0, |r| u64::from(r.end - r.start) * SAMPLES_PER_SECTOR),
            status: None,
            reason: String::new(),
        })
        .collect();
    if tracks.is_empty() {
        return Err(Error::NoAudio);
    }
    if project.disc(number).is_none() {
        project.discs.push(BookDisc {
            number,
            disc_id,
            tracks,
            loudness: None,
        });
        project.discs.sort_by_key(|d| d.number);
        books.save(project)?;
    }
    let missing = project
        .disc(number)
        .map(BookDisc::missing_tracks)
        .unwrap_or_default();

    let database = ctx.database.map(|inner| CachedDb {
        inner,
        cache: Mutex::new(None),
    });
    let mut output = Staging {
        ffmpeg: ctx.ffmpeg,
        codec: AudioFormat::Flac.args(&Quality::default()),
        paths: missing
            .iter()
            .map(|&n| (n, books.track_path(&project.id, number, n)))
            .collect(),
    };
    let mut warnings = Vec::new();
    let mut problems = Vec::new();
    for track in missing {
        let verified = project.disc(number).is_some_and(|d| {
            d.tracks
                .iter()
                .any(|t| t.status == Some(TrackStatus::Verified))
        });
        let options = RipOptions {
            mode: ctx.settings.rip_mode,
            read_offset: ctx.settings.read_offset,
            tracks: vec![track],
            expect_match: verified,
        };
        let report = rip(
            reader.as_mut(),
            &options,
            database.as_ref().map(|d| d as &dyn VerificationDb),
            &mut output,
            cancel,
            events,
        )?;
        if let Some(e) = report.database_error
            && warnings.is_empty()
        {
            warnings.push(format!("Verification database: {e}"));
        }
        let Some(result) = report.tracks.first() else {
            continue;
        };
        if result.status == TrackStatus::Check {
            problems.push(track);
        }
        let position = project
            .discs
            .iter()
            .position(|d| d.number == number)
            .expect("added above");
        let disc = &mut project.discs[position];
        disc.loudness = None;
        let mut samples = 0;
        if let Some(t) = disc.tracks.iter_mut().find(|t| t.number == track) {
            t.status = Some(result.status);
            t.reason.clone_from(&result.reason);
            t.samples = result.samples;
            samples = result.samples;
        }
        chapters::insert_track(&mut project.chapters, number, track, samples);
        books.save(project)?;
    }
    drop(reader);

    if project.info.auto_join {
        for boundary in [number.saturating_sub(1), number] {
            if let Err(e) = export::join_across(books, project, ctx.ffmpeg, ctx.settings, boundary)
            {
                warnings.push(e.to_string());
            }
        }
        books.save(project)?;
    }
    if ctx.settings.eject_after
        && let Err(e) = provider.eject(drive)
    {
        warnings.push(format!("Could not eject: {e}"));
    }
    Ok(DiscResult {
        disc_number: number,
        warnings,
        problems,
        next_disc: project.next_disc(),
    })
}

/// Samples of each staged track.
pub(crate) fn track_lengths(project: &BookProject) -> BTreeMap<(u32, u8), u64> {
    project
        .discs
        .iter()
        .flat_map(|d| {
            d.tracks
                .iter()
                .map(move |t| ((d.number, t.number), t.samples))
        })
        .collect()
}

/// Stops early if the file that a chapter needs is gone.
pub(crate) fn require_file(path: &Path) -> Result<()> {
    if path.is_file() {
        Ok(())
    } else {
        Err(Error::other(format!(
            "Missing audio file {}; rip that disc again",
            path.display()
        )))
    }
}

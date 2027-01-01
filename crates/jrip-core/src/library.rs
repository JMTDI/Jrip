//! Ripped discs, problem discs and statistics, kept in one JSON file.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::audiobook::{BookOutput, BookProject, Segment};
use crate::encode::AudioFormat;
use crate::error::Result;
use crate::job::JobResult;
use crate::model::AlbumMetadata;
use crate::rip::TrackStatus;
use crate::store;
use crate::tag::{Cover, Tags};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Music,
    Audiobook,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LibraryTrack {
    pub number: u8,
    pub title: String,
    pub artist: String,
    pub file: PathBuf,
    pub status: Option<TrackStatus>,
    pub reason: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Entry {
    pub id: String,
    pub kind: Kind,
    pub disc_id: String,
    pub album: String,
    pub artist: String,
    pub year: Option<u32>,
    pub genre: String,
    pub disc_number: u32,
    pub disc_total: u32,
    pub format: AudioFormat,
    pub directory: PathBuf,
    pub cover: Option<PathBuf>,
    /// Seconds since 1970.
    pub ripped_at: u64,
    pub audio_seconds: f64,
    pub rip_seconds: f64,
    pub tracks: Vec<LibraryTrack>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Problem {
    pub id: String,
    pub disc_id: String,
    pub date: u64,
    pub format: AudioFormat,
    pub kind: Kind,
    pub metadata: AlbumMetadata,
    pub cover: Option<PathBuf>,
    pub directory: PathBuf,
    /// Every file of the rip, so a retry can replace the bad ones.
    pub files: BTreeMap<u8, PathBuf>,
    pub tracks: Vec<u8>,
    pub reasons: BTreeMap<u8, String>,
}

impl Problem {
    /// The tracks a retry must read, and the files it should overwrite.
    pub fn retry(&self) -> (Vec<u8>, BTreeMap<u8, PathBuf>) {
        // An M4B is one file, so the whole disc has to be read again.
        let tracks: Vec<u8> = if self.format == AudioFormat::M4b {
            self.files.keys().copied().collect()
        } else {
            self.tracks.clone()
        };
        let files = self
            .files
            .iter()
            .filter(|(n, _)| tracks.contains(n))
            .map(|(n, p)| (*n, p.clone()))
            .collect();
        (tracks, files)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Data {
    entries: Vec<Entry>,
    problems: Vec<Problem>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    pub discs: usize,
    pub albums: usize,
    pub audiobooks: usize,
    pub tracks: usize,
    pub audio_seconds: f64,
    pub rip_seconds: f64,
    pub verified: usize,
    pub consistent: usize,
    pub check: usize,
    pub problem_discs: usize,
    pub bytes: u64,
    pub formats: BTreeMap<String, usize>,
    pub genres: Vec<(String, usize)>,
    pub artists: Vec<(String, usize)>,
}

/// One finished rip to remember.
pub struct Record<'a> {
    pub kind: Kind,
    pub result: &'a JobResult,
    pub metadata: &'a AlbumMetadata,
    pub cover: Option<&'a Cover>,
    pub format: AudioFormat,
}

pub struct Library {
    file: PathBuf,
    covers: PathBuf,
    data: Data,
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn new_id(taken: impl Fn(&str) -> bool) -> String {
    let mut n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    loop {
        let id = format!("{n:x}");
        if !taken(&id) {
            return id;
        }
        n += 1;
    }
}

fn top(counts: BTreeMap<String, usize>) -> Vec<(String, usize)> {
    let mut list: Vec<_> = counts.into_iter().filter(|(k, _)| !k.is_empty()).collect();
    list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    list.truncate(10);
    list
}

impl Library {
    pub fn open(directory: &Path) -> Self {
        let file = directory.join("library.json");
        Library {
            data: store::load_or_default(&file),
            covers: directory.join("covers"),
            file,
        }
    }

    pub fn entries(&self) -> &[Entry] {
        &self.data.entries
    }

    pub fn problems(&self) -> &[Problem] {
        &self.data.problems
    }

    pub fn entry(&self, id: &str) -> Option<&Entry> {
        self.data.entries.iter().find(|e| e.id == id)
    }

    pub fn problem(&self, id: &str) -> Option<&Problem> {
        self.data.problems.iter().find(|p| p.id == id)
    }

    /// Earlier rips of this disc whose files still exist.
    pub fn duplicates(&self, disc_id: &str) -> Vec<&Entry> {
        self.data
            .entries
            .iter()
            .filter(|e| e.disc_id == disc_id && e.tracks.iter().any(|t| t.file.exists()))
            .collect()
    }

    fn save(&self) -> Result<()> {
        store::save(&self.file, &self.data)
    }

    fn save_cover(&self, id: &str, cover: &Cover) -> Option<PathBuf> {
        let path = self.covers.join(format!("{id}.{}", cover.extension()));
        std::fs::create_dir_all(&self.covers).ok()?;
        std::fs::write(&path, &cover.data).ok()?;
        Some(path)
    }

    /// Adds or updates the entry for a rip, and its problem-disc record.
    /// A partial rip (a retry) updates only the tracks it read.
    pub fn record(&mut self, record: Record<'_>) -> Result<String> {
        let Record {
            kind,
            result,
            metadata,
            cover,
            format,
        } = record;
        let tracks: Vec<LibraryTrack> = result
            .report
            .tracks
            .iter()
            .filter_map(|report| {
                let file = result.files.get(&report.track)?.clone();
                let meta = metadata.track(report.track);
                Some(LibraryTrack {
                    number: report.track,
                    title: meta.map(|t| t.title.clone()).unwrap_or_default(),
                    artist: meta.map(|t| t.artist.clone()).unwrap_or_default(),
                    file,
                    status: Some(report.status),
                    reason: report.reason.clone(),
                })
            })
            .collect();
        let existing = self
            .data
            .entries
            .iter()
            .position(|e| e.disc_id == result.disc_id && e.directory == result.directory);
        let id = match existing {
            Some(i) => self.data.entries[i].id.clone(),
            None => new_id(|id| self.data.entries.iter().any(|e| e.id == id)),
        };
        let cover_path = cover.and_then(|c| self.save_cover(&id, c));
        let seconds: f64 = result
            .report
            .tracks
            .iter()
            .map(|t| t.samples as f64 / f64::from(crate::disc::SAMPLE_RATE))
            .sum();
        match existing {
            Some(i) => {
                let entry = &mut self.data.entries[i];
                for track in &tracks {
                    match entry.tracks.iter_mut().find(|t| t.number == track.number) {
                        Some(old) => old.clone_from(track),
                        None => entry.tracks.push(track.clone()),
                    }
                }
                entry.tracks.sort_by_key(|t| t.number);
                entry.ripped_at = now();
                entry.format = format;
                if cover_path.is_some() {
                    entry.cover = cover_path.clone();
                }
            }
            None => self.data.entries.push(Entry {
                id: id.clone(),
                kind,
                disc_id: result.disc_id.clone(),
                album: metadata.album.clone(),
                artist: metadata.album_artist.clone(),
                year: metadata.year,
                genre: metadata.genre.clone(),
                disc_number: metadata.disc_number,
                disc_total: metadata.disc_total,
                format,
                directory: result.directory.clone(),
                cover: cover_path.clone(),
                ripped_at: now(),
                audio_seconds: seconds,
                rip_seconds: result.seconds,
                tracks: tracks.clone(),
            }),
        }

        let bad: BTreeMap<u8, String> = tracks
            .iter()
            .filter(|t| t.status == Some(TrackStatus::Check))
            .map(|t| (t.number, t.reason.clone()))
            .collect();
        let read: HashSet<u8> = tracks.iter().map(|t| t.number).collect();
        let open = self
            .data
            .problems
            .iter()
            .position(|p| p.disc_id == result.disc_id && p.directory == result.directory);
        match open {
            Some(i) => {
                let problem = &mut self.data.problems[i];
                problem.reasons.retain(|n, _| !read.contains(n));
                problem.reasons.extend(bad);
                problem.tracks = problem.reasons.keys().copied().collect();
                problem.date = now();
                for (n, file) in &result.files {
                    problem.files.insert(*n, file.clone());
                }
                if problem.tracks.is_empty() {
                    self.data.problems.remove(i);
                }
            }
            None if !bad.is_empty() => {
                let problem = Problem {
                    id: new_id(|id| self.data.problems.iter().any(|p| p.id == id)),
                    disc_id: result.disc_id.clone(),
                    date: now(),
                    format,
                    kind,
                    metadata: metadata.clone(),
                    cover: cover_path,
                    directory: result.directory.clone(),
                    files: result.files.clone(),
                    tracks: bad.keys().copied().collect(),
                    reasons: bad,
                };
                self.data.problems.push(problem);
            }
            None => {}
        }
        self.save()?;
        Ok(id)
    }

    /// Adds or updates the entry for an exported audiobook.
    pub fn record_book(
        &mut self,
        book: &BookProject,
        files: &[PathBuf],
        cover: Option<&Cover>,
    ) -> Result<String> {
        let disc_id = format!("book:{}", book.id);
        let existing = self.data.entries.iter().position(|e| e.disc_id == disc_id);
        let id = match existing {
            Some(i) => self.data.entries[i].id.clone(),
            None => new_id(|id| self.data.entries.iter().any(|e| e.id == id)),
        };
        let format = match book.info.output {
            BookOutput::M4b => AudioFormat::M4b,
            BookOutput::Mp3 => AudioFormat::Mp3,
        };
        // The weakest status among the disc tracks a file was made from.
        let status_of = |segments: &mut dyn Iterator<Item = &Segment>| {
            segments
                .filter_map(|s| {
                    book.disc(s.disc)?
                        .tracks
                        .iter()
                        .find(|t| t.number == s.track)?
                        .status
                })
                .max_by_key(|status| match status {
                    TrackStatus::Verified => 0,
                    TrackStatus::Consistent => 1,
                    TrackStatus::Check => 2,
                })
        };
        let tracks: Vec<LibraryTrack> = files
            .iter()
            .enumerate()
            .map(|(i, file)| {
                let chapter = (format == AudioFormat::Mp3)
                    .then(|| book.chapters.get(i))
                    .flatten();
                let status = match chapter {
                    Some(c) => status_of(&mut c.segments.iter()),
                    None => status_of(&mut book.chapters.iter().flat_map(|c| &c.segments)),
                };
                LibraryTrack {
                    number: i as u8 + 1,
                    title: chapter.map_or_else(|| book.info.title.clone(), |c| c.title.clone()),
                    artist: book.info.author.clone(),
                    file: file.clone(),
                    status,
                    reason: String::new(),
                }
            })
            .collect();
        let entry = Entry {
            id: id.clone(),
            kind: Kind::Audiobook,
            disc_id,
            album: book.info.title.clone(),
            artist: book.info.author.clone(),
            year: book.info.year,
            genre: book.info.genre.clone(),
            disc_number: 1,
            disc_total: 1,
            format,
            directory: files
                .first()
                .and_then(|f| f.parent())
                .map(Path::to_path_buf)
                .unwrap_or_default(),
            cover: cover.and_then(|c| self.save_cover(&id, c)),
            ripped_at: now(),
            audio_seconds: book
                .chapters
                .iter()
                .map(|c| c.len() as f64 / f64::from(crate::disc::SAMPLE_RATE))
                .sum(),
            rip_seconds: 0.0,
            tracks,
        };
        match existing {
            Some(i) => self.data.entries[i] = entry,
            None => self.data.entries.push(entry),
        }
        self.save()?;
        Ok(id)
    }

    pub fn remove_entry(&mut self, id: &str) -> Result<()> {
        self.data.entries.retain(|e| e.id != id);
        self.save()
    }

    pub fn dismiss_problem(&mut self, id: &str) -> Result<()> {
        self.data.problems.retain(|p| p.id != id);
        self.save()
    }

    /// Keeps the library in step after files are re-tagged or moved.
    pub fn retagged(&mut self, old: &Path, new: &Path, tags: &Tags) -> Result<()> {
        let mut changed = false;
        for entry in &mut self.data.entries {
            let mut hit = false;
            for track in &mut entry.tracks {
                if track.file == old {
                    track.file = new.to_path_buf();
                    // An M4B has one title for the whole book.
                    if entry.format != AudioFormat::M4b {
                        track.title.clone_from(&tags.title);
                        track.artist.clone_from(&tags.artist);
                    }
                    hit = true;
                }
            }
            if hit {
                entry.album.clone_from(&tags.album);
                entry.artist = if tags.album_artist.is_empty() {
                    tags.artist.clone()
                } else {
                    tags.album_artist.clone()
                };
                entry.year = tags.year;
                entry.genre.clone_from(&tags.genre);
                entry.disc_number = tags.disc.unwrap_or(entry.disc_number);
                entry.disc_total = tags.disc_total.unwrap_or(entry.disc_total);
                if let Some(parent) = new.parent() {
                    entry.directory = parent.to_path_buf();
                }
                changed = true;
            }
        }
        for problem in &mut self.data.problems {
            for file in problem.files.values_mut().filter(|f| *f == old) {
                *file = new.to_path_buf();
                changed = true;
            }
        }
        if changed { self.save() } else { Ok(()) }
    }

    pub fn stats(&self) -> Stats {
        let mut stats = Stats {
            discs: self.data.entries.len(),
            problem_discs: self.data.problems.len(),
            ..Stats::default()
        };
        let mut albums = HashSet::new();
        let mut files = HashSet::new();
        let mut genres = BTreeMap::new();
        let mut artists = BTreeMap::new();
        for entry in &self.data.entries {
            let key = (entry.artist.to_lowercase(), entry.album.to_lowercase());
            if albums.insert(key) {
                match entry.kind {
                    Kind::Music => stats.albums += 1,
                    Kind::Audiobook => stats.audiobooks += 1,
                }
                *genres.entry(entry.genre.clone()).or_insert(0) += 1;
                *artists.entry(entry.artist.clone()).or_insert(0) += 1;
            }
            stats.audio_seconds += entry.audio_seconds;
            stats.rip_seconds += entry.rip_seconds;
            *stats
                .formats
                .entry(entry.format.extension().to_uppercase())
                .or_insert(0) += 1;
            for track in &entry.tracks {
                stats.tracks += 1;
                match track.status {
                    Some(TrackStatus::Verified) => stats.verified += 1,
                    Some(TrackStatus::Consistent) => stats.consistent += 1,
                    Some(TrackStatus::Check) => stats.check += 1,
                    None => {}
                }
                files.insert(&track.file);
            }
        }
        stats.bytes = files
            .into_iter()
            .filter_map(|f| std::fs::metadata(f).ok())
            .map(|m| m.len())
            .sum();
        stats.genres = top(genres);
        stats.artists = top(artists);
        stats
    }

    pub fn artists(&self) -> Vec<String> {
        let mut names = Vec::new();
        for entry in &self.data.entries {
            names.push(entry.artist.clone());
            names.extend(entry.tracks.iter().map(|t| t.artist.clone()));
        }
        names.retain(|n| !n.is_empty());
        names
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::TrackMeta;
    use crate::rip::{RipReport, TrackReport};

    fn result(dir: &Path, statuses: &[(u8, TrackStatus)]) -> JobResult {
        JobResult {
            disc_id: "disc".into(),
            report: RipReport {
                tracks: statuses
                    .iter()
                    .map(|&(track, status)| TrackReport {
                        track,
                        status,
                        reason: "why".into(),
                        crc32: 0,
                        confidence: None,
                        skipped_sectors: 0,
                        samples: 44_100,
                    })
                    .collect(),
                database_error: None,
                database_found: false,
            },
            files: statuses
                .iter()
                .map(|&(n, _)| (n, dir.join(format!("{n}.flac"))))
                .collect(),
            directory: dir.to_path_buf(),
            seconds: 1.0,
            warnings: Vec::new(),
            ejected: true,
        }
    }

    #[test]
    fn problems_are_remembered_and_cleared_by_a_retry() {
        let dir = tempfile::tempdir().unwrap();
        let metadata = AlbumMetadata {
            album: "A".into(),
            album_artist: "B".into(),
            tracks: vec![TrackMeta {
                number: 1,
                title: "one".into(),
                ..TrackMeta::default()
            }],
            ..AlbumMetadata::default()
        };
        let mut library = Library::open(dir.path());
        let first = result(
            dir.path(),
            &[(1, TrackStatus::Verified), (2, TrackStatus::Check)],
        );
        for file in first.files.values() {
            std::fs::write(file, "audio").unwrap();
        }
        let record = |library: &mut Library, result: &JobResult| {
            library
                .record(Record {
                    kind: Kind::Music,
                    result,
                    metadata: &metadata,
                    cover: None,
                    format: AudioFormat::Flac,
                })
                .unwrap()
        };
        let id = record(&mut library, &first);
        assert_eq!(library.duplicates("disc").len(), 1);
        assert!(library.duplicates("other").is_empty());
        let (tracks, files) = library.problems()[0].retry();
        assert_eq!(tracks, [2]);
        assert_eq!(files.len(), 1);

        let retry = result(dir.path(), &[(2, TrackStatus::Consistent)]);
        assert_eq!(record(&mut library, &retry), id);
        assert!(library.problems().is_empty());

        let reopened = Library::open(dir.path());
        let stats = reopened.stats();
        assert_eq!((stats.discs, stats.tracks), (1, 2));
        assert_eq!((stats.verified, stats.consistent, stats.check), (1, 1, 0));
        assert_eq!(stats.bytes, 10);
    }
}

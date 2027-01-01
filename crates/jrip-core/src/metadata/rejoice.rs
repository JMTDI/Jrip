//! Rejoice Music's catalog, matched to a disc by its track lengths. Only disc
//! details are read, with Rejoice Music's permission; Jrip never downloads
//! their audio.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Display;
use std::io::Read;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use flate2::read::GzDecoder;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::value::RawValue;

use super::http::{Client, Service};
use super::{MatchSource, ReleaseMatch, year_of};
use crate::disc::DiscInfo;
use crate::error::{Error, Result};
use crate::model::{AlbumMetadata, RejoiceInfo, RejoiceSong};
use crate::settings::{InstrumentFilter, Settings};
use crate::tag::cleanup::fold;

const SERVICE: Service = Service {
    name: "Rejoice Music",
    spacing: Duration::from_secs(1),
};
/// One download of the catalog serves a day.
const REFRESH: Duration = Duration::from_secs(24 * 60 * 60);
const MAX_CATALOG: u64 = 64 * 1024 * 1024;
/// Seconds a CD track may differ from the catalog's length.
const TOLERANCE: f64 = 4.0;
/// One track of a disc with ten or more may differ this much.
const OUTLIER: f64 = 15.0;
/// Albums longer than this span several discs.
const DISC_SECONDS: f64 = 82.0 * 60.0;

#[derive(Deserialize)]
struct RawCatalog {
    #[serde(deserialize_with = "rows")]
    album: Vec<RawAlbum>,
    #[serde(default, deserialize_with = "rows")]
    artist: Vec<RawArtist>,
    #[serde(rename = "albumSong", deserialize_with = "rows")]
    songs: Vec<RawSong>,
    #[serde(default, rename = "albumStyle", deserialize_with = "rows")]
    styles: Vec<RawStyle>,
}

/// One malformed row is left out instead of failing the whole catalog.
fn rows<'de, D, T>(deserializer: D) -> std::result::Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    Ok(<Vec<&RawValue>>::deserialize(deserializer)?
        .into_iter()
        .filter_map(|row| serde_json::from_str(row.get()).ok())
        .collect())
}

#[derive(Deserialize)]
struct RawAlbum {
    #[serde(rename = "albumID")]
    id: String,
    #[serde(rename = "albumName")]
    name: String,
    #[serde(rename = "artistID")]
    artist: Option<String>,
    #[serde(rename = "albumReleaseDate")]
    released: Option<String>,
}

#[derive(Deserialize)]
struct RawArtist {
    #[serde(rename = "artistID")]
    id: String,
    #[serde(rename = "artistName")]
    name: String,
}

#[derive(Deserialize)]
struct RawSong {
    #[serde(rename = "albumID")]
    album: String,
    order: u16,
    #[serde(rename = "albumSongName")]
    name: Option<String>,
    #[serde(rename = "medleyName")]
    medley: Option<String>,
    duration: Option<String>,
    #[serde(rename = "includesInstruments")]
    instruments: Option<bool>,
    #[serde(rename = "includesDrums")]
    drums: Option<bool>,
}

#[derive(Deserialize)]
struct RawStyle {
    #[serde(rename = "albumStyleName")]
    name: String,
    #[serde(default, rename = "albumList")]
    albums: Vec<String>,
}

#[derive(Debug, Clone)]
struct Track {
    title: String,
    seconds: Option<f64>,
    instruments: bool,
    drums: bool,
}

#[derive(Debug, Clone)]
struct Album {
    id: String,
    title: String,
    artist: String,
    date: String,
    genre: String,
    /// Indexed by track number minus one; `None` where the catalog has a gap.
    tracks: Vec<Option<Track>>,
}

#[derive(Debug, Clone, Default)]
pub struct Catalog {
    albums: Vec<Album>,
}

/// A track the filters leave unticked.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Skipped {
    pub number: u8,
    pub reason: &'static str,
}

/// The tracks of a matched disc that the user's filters leave out.
pub fn skipped(metadata: &AlbumMetadata, settings: &Settings) -> Vec<Skipped> {
    let Some(rejoice) = &metadata.rejoice else {
        return Vec::new();
    };
    rejoice
        .songs
        .iter()
        .filter_map(|song| {
            let reason = match settings.rejoice_instruments {
                InstrumentFilter::Skip if song.instruments => "Has instruments",
                InstrumentFilter::Only if !song.instruments => "No instruments",
                _ if settings.rejoice_skip_drums && song.drums => "Has drums",
                _ => return None,
            };
            Some(Skipped {
                number: song.number,
                reason,
            })
        })
        .collect()
}

/// Whether two services are naming the same album.
pub(super) fn same_album(a: &ReleaseMatch, b: &ReleaseMatch) -> bool {
    fold(&a.title) == fold(&b.title) && fold(&a.artist) == fold(&b.artist)
}

/// The catalog, kept in memory only and shared by all drives.
#[derive(Default)]
pub(super) struct Cache(Mutex<Option<(Instant, Arc<Catalog>)>>);

impl Cache {
    pub fn get(&self, client: &Client, base: &str) -> Result<Arc<Catalog>> {
        let mut cached = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((at, catalog)) = cached.as_ref()
            && at.elapsed() < REFRESH
        {
            return Ok(catalog.clone());
        }
        match download(client, base) {
            Ok(catalog) => {
                let catalog = Arc::new(catalog);
                *cached = Some((Instant::now(), catalog.clone()));
                Ok(catalog)
            }
            // An old copy is better than none while offline.
            Err(e) => cached.as_ref().map(|(_, c)| c.clone()).ok_or(e),
        }
    }
}

fn download(client: &Client, base: &str) -> Result<Catalog> {
    let url = format!("{base}/meta/latest/core.json.gz");
    let body = client
        .get(SERVICE, &url, &[])?
        .ok_or_else(|| Error::Network("Rejoice Music's catalog was not found".into()))?;
    let unreadable =
        |e: &dyn Display| Error::Network(format!("Rejoice Music sent an unreadable catalog: {e}"));
    // The file itself is gzip, sent without a Content-Encoding header.
    let json = if body.starts_with(&[0x1f, 0x8b]) {
        let mut json = Vec::new();
        GzDecoder::new(body.as_slice())
            .take(MAX_CATALOG)
            .read_to_end(&mut json)
            .map_err(|e| unreadable(&e))?;
        json
    } else {
        body
    };
    let raw: RawCatalog = serde_json::from_slice(&json).map_err(|e| unreadable(&e))?;
    Ok(Catalog::new(raw))
}

/// Reads "HH:MM:SS"; zero when missing or unreadable.
fn seconds(duration: &str) -> f64 {
    duration
        .split(':')
        .try_fold(0.0, |total, part| {
            part.trim().parse::<f64>().ok().map(|v| total * 60.0 + v)
        })
        .unwrap_or(0.0)
}

/// One CD track. A medley is several rows with one track number, only one of
/// which usually has the length.
fn track(rows: &[RawSong]) -> Track {
    let first = |name: fn(&RawSong) -> &Option<String>| {
        rows.iter()
            .filter_map(|r| name(r).as_deref())
            .map(str::trim)
            .find(|n| !n.is_empty())
    };
    let song = first(|r| &r.name);
    let medley = first(|r| &r.medley);
    let title = if rows.len() > 1 {
        medley.or(song)
    } else {
        song.or(medley)
    };
    let length: f64 = rows
        .iter()
        .filter_map(|r| r.duration.as_deref())
        .map(seconds)
        .sum();
    Track {
        title: title.unwrap_or_default().to_string(),
        seconds: (length > 0.0).then_some(length),
        instruments: rows.iter().any(|r| r.instruments == Some(true)),
        drums: rows.iter().any(|r| r.drums == Some(true)),
    }
}

/// How far a run of catalog tracks is from the disc's track lengths, or `None`
/// if they are not the same recording.
fn difference(tracks: &[Option<Track>], lengths: &[f64]) -> Option<f64> {
    let diffs: Vec<f64> = tracks
        .iter()
        .zip(lengths)
        .filter_map(|(t, &length)| Some((t.as_ref()?.seconds? - length).abs()))
        .collect();
    // Too few lengths could match by chance.
    if diffs.len() < 4 || diffs.len() * 5 < lengths.len() * 4 {
        return None;
    }
    let off = diffs.iter().filter(|&&d| d > TOLERANCE).count();
    let worst = diffs.iter().copied().fold(0.0, f64::max);
    let close = off == 0 || (off == 1 && lengths.len() >= 10 && worst <= OUTLIER);
    close.then(|| diffs.iter().sum::<f64>() / diffs.len() as f64)
}

fn lengths(info: &DiscInfo) -> Vec<f64> {
    info.toc
        .audio_track_numbers()
        .into_iter()
        .map(|n| info.toc.track_seconds(n))
        .collect()
}

impl Album {
    fn seconds(tracks: &[Option<Track>]) -> f64 {
        tracks.iter().flatten().filter_map(|t| t.seconds).sum()
    }

    /// The tracks as a CD of `count` tracks would number them: gaps in the
    /// catalog's numbering are closed if that gives exactly `count`.
    fn layout(&self, count: usize) -> Cow<'_, [Option<Track>]> {
        if self.tracks.len() != count && self.tracks.iter().flatten().count() == count {
            Cow::Owned(
                self.tracks
                    .iter()
                    .filter(|t| t.is_some())
                    .cloned()
                    .collect(),
            )
        } else {
            Cow::Borrowed(&self.tracks)
        }
    }

    /// Where the disc sits in the album: all of it, or one disc of a longer set.
    fn locate(&self, lengths: &[f64]) -> Option<(usize, f64)> {
        let tracks = self.layout(lengths.len());
        let (count, total) = (lengths.len(), tracks.len());
        if total == count {
            return difference(&tracks, lengths).map(|d| (0, d));
        }
        if total < count || count < 8 || Album::seconds(&tracks) <= DISC_SECONDS {
            return None;
        }
        (0..=total - count)
            .filter_map(|at| difference(&tracks[at..at + count], lengths).map(|d| (at, d)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// Disc number and count for a disc that starts at track `offset`.
    fn disc(&self, offset: usize, count: usize) -> (u32, u32) {
        let length = Album::seconds(&self.tracks);
        if self.tracks.len() <= count || length <= DISC_SECONDS {
            return (1, 1);
        }
        let discs = (length / DISC_SECONDS).ceil() as u32;
        let number = if offset + count >= self.tracks.len() {
            discs
        } else {
            let before = Album::seconds(&self.tracks[..offset]);
            ((before / length * f64::from(discs)).round() as u32 + 1).min(discs)
        };
        (number, discs)
    }

    fn summary(&self) -> ReleaseMatch {
        ReleaseMatch {
            source: MatchSource::Rejoice,
            id: self.id.clone(),
            title: self.title.clone(),
            artist: self.artist.clone(),
            date: self.date.clone(),
            country: String::new(),
            label: String::new(),
            catalog: String::new(),
            barcode: String::new(),
            format: String::new(),
            disambiguation: self.genre.clone(),
            exact: false,
            track_count: Some(self.tracks.iter().flatten().count() as u32),
            metadata: None,
            cover_url: None,
        }
    }

    fn metadata(&self, offset: usize, info: &DiscInfo) -> AlbumMetadata {
        let mut metadata = AlbumMetadata::from_disc(info);
        metadata.album.clone_from(&self.title);
        metadata.compilation = false;
        metadata.year = year_of(&self.date);
        if !self.artist.is_empty() {
            metadata.album_artist.clone_from(&self.artist);
        }
        if !self.genre.is_empty() {
            metadata.genre.clone_from(&self.genre);
        }
        (metadata.disc_number, metadata.disc_total) = self.disc(offset, metadata.tracks.len());
        let mut songs = Vec::new();
        let listed = self.layout(metadata.tracks.len());
        for (i, track) in metadata.tracks.iter_mut().enumerate() {
            track.artist.clone_from(&metadata.album_artist);
            if let Some(Some(song)) = listed.get(offset + i) {
                if !song.title.is_empty() {
                    track.title.clone_from(&song.title);
                }
                songs.push(RejoiceSong {
                    number: track.number,
                    instruments: song.instruments,
                    drums: song.drums,
                });
            }
        }
        metadata.rejoice = Some(RejoiceInfo {
            album_id: self.id.clone(),
            songs,
        });
        metadata
    }
}

impl Catalog {
    fn new(raw: RawCatalog) -> Self {
        let artists: HashMap<String, String> =
            raw.artist.into_iter().map(|a| (a.id, a.name)).collect();
        let mut genres = HashMap::new();
        for style in raw.styles {
            for album in style.albums {
                genres.entry(album).or_insert_with(|| style.name.clone());
            }
        }
        let mut songs: HashMap<String, BTreeMap<u16, Vec<RawSong>>> = HashMap::new();
        for song in raw.songs {
            // A CD holds 99 tracks; longer sets stay well under this.
            if (1..=999).contains(&song.order) {
                let album = songs.entry(song.album.clone()).or_default();
                album.entry(song.order).or_default().push(song);
            }
        }
        let albums = raw
            .album
            .into_iter()
            .filter_map(|a| {
                let rows = songs.remove(&a.id)?;
                let last = *rows.keys().next_back()?;
                let mut tracks = vec![None; usize::from(last)];
                for (order, rows) in rows {
                    tracks[usize::from(order) - 1] = Some(track(&rows));
                }
                Some(Album {
                    title: a.name.trim().to_string(),
                    artist: a
                        .artist
                        .and_then(|id| artists.get(&id))
                        .map(|name| name.trim().to_string())
                        .unwrap_or_default(),
                    date: a.released.unwrap_or_default(),
                    genre: genres.remove(&a.id).unwrap_or_default(),
                    id: a.id,
                    tracks,
                })
            })
            .collect();
        Catalog { albums }
    }

    /// The album whose track lengths match the disc, with its details.
    pub fn lookup(&self, info: &DiscInfo) -> Option<ReleaseMatch> {
        let lengths = lengths(info);
        let (album, offset, _) = self
            .albums
            .iter()
            .filter_map(|a| a.locate(&lengths).map(|(at, d)| (a, at, d)))
            .min_by(|a, b| a.2.total_cmp(&b.2))?;
        let mut found = album.summary();
        found.exact = true;
        found.metadata = Some(album.metadata(offset, info));
        Some(found)
    }

    /// Details for an album picked from a search.
    pub fn details(&self, id: &str, info: &DiscInfo) -> Option<AlbumMetadata> {
        let album = self.albums.iter().find(|a| a.id == id)?;
        let offset = album.locate(&lengths(info)).map_or(0, |(at, _)| at);
        Some(album.metadata(offset, info))
    }

    /// Albums whose artist and name contain what was typed, closest names first.
    pub fn search(&self, artist: &str, title: &str) -> Vec<ReleaseMatch> {
        let (artist, title) = (fold(artist), fold(title));
        if artist.is_empty() && title.is_empty() {
            return Vec::new();
        }
        let mut found: Vec<&Album> = self
            .albums
            .iter()
            .filter(|a| fold(&a.artist).contains(&artist) && fold(&a.title).contains(&title))
            .collect();
        found.sort_by_key(|a| (fold(&a.title) != title, a.title.clone()));
        found.into_iter().take(25).map(Album::summary).collect()
    }
}

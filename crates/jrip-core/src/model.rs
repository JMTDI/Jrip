//! Album metadata as shown, edited and written to files.

use serde::{Deserialize, Serialize};

use crate::disc::DiscInfo;
use crate::retag::known_spelling;
use crate::tag::Tags;
use crate::tag::cleanup::{FeatStyle, apply_feat, split_feat, title_case};
use crate::tag::template::Values;

pub const VARIOUS_ARTISTS: &str = "Various Artists";
pub const UNKNOWN_ARTIST: &str = "Unknown Artist";
pub const UNKNOWN_ALBUM: &str = "Unknown Album";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TrackMeta {
    /// Track number on the disc.
    pub number: u8,
    pub title: String,
    pub artist: String,
    pub isrc: String,
    pub musicbrainz_recording: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AlbumMetadata {
    pub album: String,
    pub album_artist: String,
    pub year: Option<u32>,
    pub genre: String,
    pub disc_number: u32,
    pub disc_total: u32,
    pub compilation: bool,
    pub tracks: Vec<TrackMeta>,
    pub musicbrainz_release: String,
    pub musicbrainz_release_group: String,
    pub discogs_release: Option<u64>,
    pub barcode: String,
    pub label: String,
    pub catalog: String,
    pub country: String,
    pub format: String,
    /// Set when the details come from Rejoice Music's catalog.
    pub rejoice: Option<RejoiceInfo>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RejoiceInfo {
    pub album_id: String,
    /// The tracks the catalog describes, for the skip filters.
    pub songs: Vec<RejoiceSong>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RejoiceSong {
    pub number: u8,
    pub instruments: bool,
    pub drums: bool,
}

impl AlbumMetadata {
    /// What the disc itself says (CD-TEXT), or placeholders.
    pub fn from_disc(info: &DiscInfo) -> Self {
        let cdtext = info.cdtext.clone().unwrap_or_default();
        let text = |s: &Option<String>| {
            s.as_deref()
                .map(|s| title_case(s.trim()))
                .unwrap_or_default()
        };
        let or = |s: String, fallback: &str| if s.is_empty() { fallback.into() } else { s };
        let performer = text(&cdtext.performer);
        let numbers = info.toc.audio_track_numbers();
        let tracks: Vec<TrackMeta> = numbers
            .iter()
            .map(|&number| {
                let t = cdtext.tracks.get(&number);
                let title = t.map(|t| text(&t.title)).unwrap_or_default();
                let artist = t.map(|t| text(&t.performer)).unwrap_or_default();
                TrackMeta {
                    number,
                    title: or(title, &format!("Track {number:02}")),
                    artist: or(artist, &or(performer.clone(), UNKNOWN_ARTIST)),
                    isrc: info.isrcs.get(&number).cloned().unwrap_or_default(),
                    musicbrainz_recording: String::new(),
                }
            })
            .collect();
        let various = performer.is_empty() || performer.to_lowercase().starts_with("various");
        let mut artists: Vec<&str> = tracks.iter().map(|t| t.artist.as_str()).collect();
        artists.sort_unstable();
        artists.dedup();
        let compilation = various && artists.len() > 1;
        let album_artist = if compilation {
            VARIOUS_ARTISTS.into()
        } else {
            or(performer, UNKNOWN_ARTIST)
        };
        AlbumMetadata {
            album: or(text(&cdtext.title), UNKNOWN_ALBUM),
            album_artist,
            genre: text(&cdtext.genre),
            disc_number: 1,
            disc_total: 1,
            compilation,
            tracks,
            barcode: info.mcn.clone().unwrap_or_default(),
            format: "CD".into(),
            ..AlbumMetadata::default()
        }
    }

    pub fn track(&self, number: u8) -> Option<&TrackMeta> {
        self.tracks.iter().find(|t| t.number == number)
    }

    /// Makes the track list match the disc, keeping what is known.
    pub fn align_tracks(&mut self, numbers: &[u8]) {
        let mut known = std::mem::take(&mut self.tracks);
        self.tracks = numbers
            .iter()
            .map(
                |&number| match known.iter().position(|t| t.number == number) {
                    Some(i) => known.swap_remove(i),
                    None => TrackMeta {
                        number,
                        title: format!("Track {number:02}"),
                        artist: self.album_artist.clone(),
                        ..TrackMeta::default()
                    },
                },
            )
            .collect();
    }

    /// Uses the spelling in `known` for artists already in the library.
    pub fn use_known_spellings(&mut self, known: &[String]) {
        let fix = |name: &mut String| {
            let (main, guests) = split_feat(name);
            if let Some(spelling) = known_spelling(&main, known) {
                *name = match guests {
                    Some(g) => format!("{spelling} feat. {g}"),
                    None => spelling,
                };
            }
        };
        fix(&mut self.album_artist);
        for t in &mut self.tracks {
            fix(&mut t.artist);
        }
    }

    pub fn apply_cleanup(&mut self, capitalization: bool, feat: FeatStyle) {
        if capitalization {
            self.album = title_case(&self.album);
            self.album_artist = title_case(&self.album_artist);
            for t in &mut self.tracks {
                t.title = title_case(&t.title);
                t.artist = title_case(&t.artist);
            }
        }
        for t in &mut self.tracks {
            (t.title, t.artist) = apply_feat(feat, &t.title, &t.artist);
        }
    }

    fn track_artist<'a>(&'a self, track: Option<&'a TrackMeta>) -> &'a str {
        track
            .map(|t| t.artist.as_str())
            .filter(|a| !a.is_empty())
            .unwrap_or(&self.album_artist)
    }

    fn track_total(&self) -> u32 {
        self.tracks
            .iter()
            .map(|t| u32::from(t.number))
            .max()
            .unwrap_or_default()
    }

    pub fn tags(&self, number: u8) -> Tags {
        let track = self.track(number);
        Tags {
            title: track.map(|t| t.title.clone()).unwrap_or_default(),
            artist: self.track_artist(track).to_string(),
            album: self.album.clone(),
            album_artist: self.album_artist.clone(),
            year: self.year,
            genre: self.genre.clone(),
            track: Some(u32::from(number)),
            track_total: Some(self.track_total()),
            disc: Some(self.disc_number.max(1)),
            disc_total: Some(self.disc_total.max(1)),
            composer: String::new(),
            comment: String::new(),
            compilation: self.compilation,
            isrc: track.map(|t| t.isrc.clone()).unwrap_or_default(),
            musicbrainz_release: self.musicbrainz_release.clone(),
            musicbrainz_recording: track
                .map(|t| t.musicbrainz_recording.clone())
                .unwrap_or_default(),
            audiobook: false,
        }
    }

    pub fn template_values(&self, number: u8) -> Values {
        let tags = self.tags(number);
        Values {
            album_artist: tags.album_artist,
            artist: tags.artist,
            album: tags.album,
            year: tags.year,
            genre: tags.genre,
            disc: tags.disc,
            disc_total: tags.disc_total,
            track: tags.track,
            title: tags.title,
            ..Values::default()
        }
    }
}

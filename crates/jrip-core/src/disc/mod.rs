//! Disc access: table of contents, drive discovery and audio reading.

pub mod cdio;
pub mod discid;
pub mod mock;
mod status;

use std::collections::BTreeMap;
use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::error::Result;

pub const SECTOR_BYTES: usize = 2352;
pub const SAMPLES_PER_SECTOR: u64 = 588;
pub const SAMPLE_RATE: u32 = 44_100;
pub const BYTES_PER_SAMPLE: usize = 4;
pub const SECTORS_PER_SECOND: u32 = 75;
/// Gap between the audio session and the data session on Enhanced CDs.
const SESSION_GAP: u32 = 11_400;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TocTrack {
    pub number: u8,
    /// First sector (LSN) of the track.
    pub start: u32,
    pub audio: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Toc {
    pub tracks: Vec<TocTrack>,
    pub leadout: u32,
}

impl Toc {
    pub fn new(tracks: Vec<TocTrack>, leadout: u32) -> Self {
        Toc { tracks, leadout }
    }

    /// Builds an all-audio TOC from track lengths in sectors, with track 1 at LSN 0.
    pub fn from_lengths(lengths: &[u32]) -> Self {
        let mut start = 0;
        let tracks = lengths
            .iter()
            .enumerate()
            .map(|(i, len)| {
                let t = TocTrack {
                    number: i as u8 + 1,
                    start,
                    audio: true,
                };
                start += len;
                t
            })
            .collect();
        Toc::new(tracks, start)
    }

    pub fn audio_tracks(&self) -> impl Iterator<Item = &TocTrack> {
        self.tracks.iter().filter(|t| t.audio)
    }

    pub fn audio_track_numbers(&self) -> Vec<u8> {
        self.audio_tracks().map(|t| t.number).collect()
    }

    /// Start of the data session that follows the last audio track (Enhanced CD).
    fn trailing_data_start(&self) -> Option<u32> {
        let last_audio = self.tracks.iter().rposition(|t| t.audio)?;
        self.tracks.get(last_audio + 1).map(|t| t.start)
    }

    /// End (exclusive) of the audio session.
    pub fn audio_leadout(&self) -> u32 {
        match self.trailing_data_start() {
            Some(data) => {
                let last_audio = self.audio_tracks().last().map_or(0, |t| t.start);
                if data > last_audio + SESSION_GAP {
                    data - SESSION_GAP
                } else {
                    data
                }
            }
            None => self.leadout,
        }
    }

    /// Sector range holding the audio of a track, including the next track's pregap.
    pub fn track_range(&self, number: u8) -> Option<Range<u32>> {
        let i = self.tracks.iter().position(|t| t.number == number)?;
        let track = self.tracks[i];
        if !track.audio {
            return None;
        }
        let is_last_audio = self
            .audio_tracks()
            .last()
            .is_some_and(|t| t.number == number);
        let end = if is_last_audio {
            self.audio_leadout()
        } else {
            self.tracks.get(i + 1).map_or(self.leadout, |n| n.start)
        };
        Some(track.start..end.max(track.start))
    }

    /// Sector range from the first audio track to the end of the last one.
    pub fn audio_range(&self) -> Range<u32> {
        let start = self.audio_tracks().next().map_or(0, |t| t.start);
        start..self.audio_leadout().max(start)
    }

    pub fn track_seconds(&self, number: u8) -> f64 {
        self.track_range(number)
            .map_or(0.0, |r| sectors_to_seconds(r.end - r.start))
    }

    pub fn audio_seconds(&self) -> f64 {
        let r = self.audio_range();
        sectors_to_seconds(r.end - r.start)
    }
}

pub fn sectors_to_seconds(sectors: u32) -> f64 {
    f64::from(sectors) / f64::from(SECTORS_PER_SECOND)
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CdTextTrack {
    pub title: Option<String>,
    pub performer: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CdText {
    pub title: Option<String>,
    pub performer: Option<String>,
    pub genre: Option<String>,
    pub tracks: BTreeMap<u8, CdTextTrack>,
}

impl CdText {
    pub fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.performer.is_none()
            && self
                .tracks
                .values()
                .all(|t| t.title.is_none() && t.performer.is_none())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscInfo {
    pub toc: Toc,
    pub cdtext: Option<CdText>,
    /// Media catalog number (barcode) stored on the disc.
    pub mcn: Option<String>,
    pub isrcs: BTreeMap<u8, String>,
}

impl DiscInfo {
    pub fn from_toc(toc: Toc) -> Self {
        DiscInfo {
            toc,
            cdtext: None,
            mcn: None,
            isrcs: BTreeMap::new(),
        }
    }

    pub fn disc_id(&self) -> String {
        discid::musicbrainz_id(&self.toc)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DriveInfo {
    /// Device path or drive letter used to open the drive.
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DriveStatus {
    NoDisc,
    TrayOpen,
    NotReady,
    Ready,
    /// The platform cannot tell; try reading the table of contents.
    Unknown,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SecureStats {
    /// Jitter and scratch corrections made.
    pub corrected: u32,
    /// Sectors that could not be read and were skipped.
    pub skipped: u32,
    pub read_errors: u32,
}

impl SecureStats {
    pub fn add(&mut self, other: SecureStats) {
        self.corrected += other.corrected;
        self.skipped += other.skipped;
        self.read_errors += other.read_errors;
    }
}

/// Receives sectors from a secure read, one 2352-byte block at a time.
pub type SectorSink<'a> = dyn FnMut(&[u8]) -> Result<()> + 'a;

/// An opened disc. Audio is interleaved signed 16-bit little-endian stereo.
pub trait DiscReader: Send {
    fn info(&self) -> &DiscInfo;

    /// Fast read of `buf.len() / 2352` sectors starting at `lsn`.
    fn read(&mut self, lsn: u32, buf: &mut [u8]) -> Result<()>;

    /// Slow error-correcting read of `sectors` sectors starting at `lsn`.
    fn read_secure(
        &mut self,
        lsn: u32,
        sectors: u32,
        sink: &mut SectorSink<'_>,
    ) -> Result<SecureStats>;
}

pub trait DriveProvider: Send + Sync {
    fn drives(&self) -> Result<Vec<DriveInfo>>;
    fn status(&self, drive: &str) -> DriveStatus;
    fn read_disc(&self, drive: &str) -> Result<DiscInfo> {
        Ok(self.open(drive)?.info().clone())
    }
    fn open(&self, drive: &str) -> Result<Box<dyn DiscReader>>;
    fn eject(&self, drive: &str) -> Result<()>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(number: u8, start: u32, audio: bool) -> TocTrack {
        TocTrack {
            number,
            start,
            audio,
        }
    }

    #[test]
    fn enhanced_cd_excludes_session_gap() {
        let toc = Toc::new(
            vec![
                track(1, 0, true),
                track(2, 15_000, true),
                track(3, 50_000, false),
            ],
            60_000,
        );
        assert_eq!(toc.track_range(1), Some(0..15_000));
        assert_eq!(toc.track_range(2), Some(15_000..38_600));
        assert_eq!(toc.track_range(3), None);
        assert_eq!(toc.audio_range(), 0..38_600);
    }

    #[test]
    fn mixed_mode_data_first_has_no_gap() {
        let toc = Toc::new(vec![track(1, 0, false), track(2, 1_000, true)], 2_000);
        assert_eq!(toc.track_range(2), Some(1_000..2_000));
        assert_eq!(toc.audio_range(), 1_000..2_000);
    }
}

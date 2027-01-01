//! Verification against CUETools DB (read-only: Jrip never submits).
//!
//! CTDB stores one zlib CRC32 per track over the raw audio. The first track skips
//! `STRIDE` samples and the last stops short by `STRIDE` (plus the remainder), so
//! that drives with different read offsets can be matched by shifting the window.

use serde::Serialize;

use super::crc::PrefixCrc;
use crate::disc::{SAMPLES_PER_SECTOR, Toc, TocTrack};
use crate::error::{Error, Result};

pub const STRIDE: u64 = 5880;
pub const MAX_OFFSET: i64 = 5879;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DbEntry {
    pub confidence: u32,
    pub stride: u32,
    /// TOC of the pressing this entry was made from.
    pub toc: Option<Toc>,
    pub track_crcs: Vec<u32>,
}

pub trait VerificationDb: Sync {
    fn name(&self) -> &str;
    fn lookup(&self, toc: &Toc) -> Result<Vec<DbEntry>>;
}

/// Parses `0:1234:-5678:9999` (track starts, then lead-out).
pub fn parse_ctdb_toc(text: &str) -> Option<Toc> {
    let parts: Vec<&str> = text.split(':').collect();
    let (leadout, starts) = parts.split_last()?;
    let tracks = starts
        .iter()
        .enumerate()
        .map(|(i, part)| {
            let audio = !part.starts_with('-');
            Some(TocTrack {
                number: u8::try_from(i + 1).ok()?,
                start: part.trim_start_matches('-').parse().ok()?,
                audio,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Toc::new(tracks, leadout.parse().ok()?))
}

pub fn parse_ctdb_response(xml: &str) -> Result<Vec<DbEntry>> {
    let doc = roxmltree::Document::parse(xml)
        .map_err(|e| Error::Network(format!("CUETools DB sent an invalid reply: {e}")))?;
    if doc.root_element().tag_name().name() != "ctdb" {
        return Err(Error::Network(
            "CUETools DB sent an unexpected reply".into(),
        ));
    }
    Ok(doc
        .root_element()
        .children()
        .filter(|n| n.tag_name().name() == "entry")
        .filter_map(|n| {
            let track_crcs = n
                .attribute("trackcrcs")?
                .split_whitespace()
                .map(|c| u32::from_str_radix(c, 16).ok())
                .collect::<Option<Vec<_>>>()?;
            Some(DbEntry {
                confidence: n.attribute("confidence")?.parse().ok()?,
                stride: n
                    .attribute("stride")
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(5880),
                toc: n.attribute("toc").and_then(parse_ctdb_toc),
                track_crcs,
            })
        })
        .collect())
}

/// Audio tracks on a timeline whose sample 0 is the start of the first audio track.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioLayout {
    pub tracks: Vec<(u8, u64, u64)>,
    pub total: u64,
}

impl AudioLayout {
    pub fn new(toc: &Toc) -> Self {
        let base = u64::from(toc.audio_range().start);
        let tracks: Vec<(u8, u64, u64)> = toc
            .audio_track_numbers()
            .into_iter()
            .filter_map(|n| {
                let r = toc.track_range(n)?;
                Some((
                    n,
                    (u64::from(r.start) - base) * SAMPLES_PER_SECTOR,
                    (u64::from(r.end) - base) * SAMPLES_PER_SECTOR,
                ))
            })
            .collect();
        let total = tracks.last().map_or(0, |t| t.2);
        AudioLayout { tracks, total }
    }

    pub fn index_of(&self, track: u8) -> Option<usize> {
        self.tracks.iter().position(|t| t.0 == track)
    }

    /// The range CTDB checksums for track `index`, before applying an offset.
    fn checked_range(&self, index: usize) -> (u64, u64) {
        let (_, mut start, mut end) = self.tracks[index];
        if index == 0 {
            start = STRIDE;
        }
        if index + 1 == self.tracks.len() {
            end = self.total.saturating_sub(STRIDE + self.total % STRIDE);
        }
        (start, end)
    }

    /// Positions whose prefix CRC is needed to verify track `index` at any offset.
    pub fn windows(&self, index: usize) -> [(u64, u64); 2] {
        let (start, end) = self.checked_range(index);
        let window = |p: u64| {
            (
                p.saturating_sub(MAX_OFFSET as u64),
                (p + MAX_OFFSET as u64).min(self.total),
            )
        };
        [window(start), window(end)]
    }
}

/// Keeps only entries made from a disc with the same audio layout.
pub fn matching_layout(entries: Vec<DbEntry>, layout: &AudioLayout) -> Vec<DbEntry> {
    entries
        .into_iter()
        .filter(|e| {
            u64::from(e.stride) == STRIDE
                && e.track_crcs.len() == layout.tracks.len()
                && e.toc
                    .as_ref()
                    .is_none_or(|toc| AudioLayout::new(toc).total == layout.total)
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct TrackMatch {
    /// Combined confidence of all entries that agree.
    pub confidence: u32,
    pub entries: Vec<usize>,
}

/// Searches every offset for entries whose CRC matches this track.
///
/// `segment` holds prefix CRCs of audio starting at timeline position `segment_start`.
pub fn match_track(
    layout: &AudioLayout,
    index: usize,
    entries: &[DbEntry],
    segment: &PrefixCrc,
    segment_start: u64,
) -> Option<TrackMatch> {
    let (start, end) = layout.checked_range(index);
    if end <= start || entries.is_empty() {
        return None;
    }
    let mut matched: Vec<usize> = Vec::new();
    for step in 0..=(2 * MAX_OFFSET) {
        // 0, 1, -1, 2, -2, …
        let offset = if step % 2 == 0 {
            -(step / 2)
        } else {
            step / 2 + 1
        };
        let (Some(a), Some(b)) = (
            start.checked_add_signed(offset),
            end.checked_add_signed(offset),
        ) else {
            continue;
        };
        if a < segment_start || b > layout.total {
            continue;
        }
        let Some(crc) = segment.range(a - segment_start, b - segment_start) else {
            continue;
        };
        for (i, entry) in entries.iter().enumerate() {
            if entry.track_crcs[index] == crc && !matched.contains(&i) {
                matched.push(i);
            }
        }
        if matched.len() == entries.len() {
            break;
        }
    }
    (!matched.is_empty()).then(|| TrackMatch {
        confidence: matched.iter().map(|&i| entries[i].confidence).sum(),
        entries: matched,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lookup_reply() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<ctdb xmlns="http://db.cuetools.net/ns/mmd-1.0#" xmlns:ext="http://db.cuetools.net/ns/ext-1.0#">
 <entry confidence="12" crc32="0a1b2c3d" id="1" npar="16" stride="5880" hasparity="/p.php?id=1"
   syndrome="" trackcrcs="deadbeef 00000001" toc="0:15000:-30000:40000"/>
</ctdb>"#;
        let entries = parse_ctdb_response(xml).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].confidence, 12);
        assert_eq!(entries[0].track_crcs, [0xdead_beef, 1]);
        let toc = entries[0].toc.as_ref().unwrap();
        assert_eq!(toc.audio_track_numbers(), [1, 2]);
        assert_eq!(toc.audio_leadout(), 18_600);
    }

    #[test]
    fn rejects_block_pages() {
        assert!(parse_ctdb_response("<html><body>Blocked</body></html>").is_err());
    }
}

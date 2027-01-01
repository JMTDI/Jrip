//! Disc identifiers used by metadata and verification services.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use sha1::{Digest, Sha1};

use super::Toc;

const PREGAP: u32 = 150;

/// Track numbers, offsets and lead-out as MusicBrainz counts them (trailing data excluded).
fn musicbrainz_toc(toc: &Toc) -> Option<(u8, u8, u32, Vec<u32>)> {
    let last_audio = toc.tracks.iter().rposition(|t| t.audio)?;
    let tracks = &toc.tracks[..=last_audio];
    let first = tracks.first()?.number;
    let last = tracks.last()?.number;
    let offsets = tracks.iter().map(|t| t.start + PREGAP).collect();
    Some((first, last, toc.audio_leadout() + PREGAP, offsets))
}

/// MusicBrainz disc ID (same algorithm as libdiscid).
pub fn musicbrainz_id(toc: &Toc) -> String {
    let Some((first, last, leadout, offsets)) = musicbrainz_toc(toc) else {
        return String::new();
    };
    let mut table = [0u32; 100];
    table[0] = leadout;
    for (i, offset) in offsets.iter().enumerate() {
        let number = usize::from(first) + i;
        if number < 100 {
            table[number] = *offset;
        }
    }
    let mut hex = format!("{first:02X}{last:02X}");
    for value in table {
        hex.push_str(&format!("{value:08X}"));
    }
    STANDARD
        .encode(Sha1::digest(hex.as_bytes()))
        .replace('+', ".")
        .replace('/', "_")
        .replace('=', "-")
}

/// `first+last+leadout+offset…` for a MusicBrainz fuzzy TOC lookup.
pub fn musicbrainz_toc_param(toc: &Toc) -> String {
    let Some((first, last, leadout, offsets)) = musicbrainz_toc(toc) else {
        return String::new();
    };
    let mut parts = vec![first.to_string(), last.to_string(), leadout.to_string()];
    parts.extend(offsets.iter().map(u32::to_string));
    parts.join("+")
}

/// TOC string used by CUETools DB: LSN of each track (data tracks prefixed `-`) and the lead-out.
pub fn ctdb_toc(toc: &Toc) -> String {
    let mut parts: Vec<String> = toc
        .tracks
        .iter()
        .map(|t| format!("{}{}", if t.audio { "" } else { "-" }, t.start))
        .collect();
    parts.push(toc.leadout.to_string());
    parts.join(":")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disc::TocTrack;

    /// The test vector from libdiscid's test/test_put.c.
    fn libdiscid_toc() -> Toc {
        let offsets = [
            150, 9700, 25887, 39297, 53795, 63735, 77517, 94877, 107270, 123552, 135522, 148422,
            161197, 174790, 192022, 205545, 218010, 228700, 239590, 255470, 266932, 288750,
        ];
        let tracks = offsets
            .iter()
            .enumerate()
            .map(|(i, o)| TocTrack {
                number: i as u8 + 1,
                start: o - PREGAP,
                audio: true,
            })
            .collect();
        Toc::new(tracks, 303_602 - PREGAP)
    }

    #[test]
    fn matches_libdiscid() {
        assert_eq!(
            musicbrainz_id(&libdiscid_toc()),
            "xUp1F2NkfP8s8jaeFn_Av3jNEI4-"
        );
    }

    #[test]
    fn toc_strings() {
        let toc = Toc::new(
            vec![
                TocTrack {
                    number: 1,
                    start: 0,
                    audio: true,
                },
                TocTrack {
                    number: 2,
                    start: 30_000,
                    audio: false,
                },
            ],
            40_000,
        );
        assert_eq!(ctdb_toc(&toc), "0:-30000:40000");
        assert_eq!(musicbrainz_toc_param(&toc), "1+1+18750+150");
    }
}

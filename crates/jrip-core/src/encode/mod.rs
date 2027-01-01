//! Audio formats and their FFmpeg settings.

mod ffmpeg;

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

pub use ffmpeg::{Decoder, Encoder, Ffmpeg};

use crate::disc::SAMPLE_RATE;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AudioFormat {
    #[default]
    Flac,
    Alac,
    Wav,
    Aiff,
    Wavpack,
    Mp3,
    Aac,
    Opus,
    Vorbis,
    Wma,
    M4b,
}

impl AudioFormat {
    pub const ALL: [AudioFormat; 11] = [
        AudioFormat::Flac,
        AudioFormat::Alac,
        AudioFormat::Wav,
        AudioFormat::Aiff,
        AudioFormat::Wavpack,
        AudioFormat::Mp3,
        AudioFormat::Aac,
        AudioFormat::Opus,
        AudioFormat::Vorbis,
        AudioFormat::Wma,
        AudioFormat::M4b,
    ];

    pub fn extension(self) -> &'static str {
        match self {
            AudioFormat::Flac => "flac",
            AudioFormat::Alac | AudioFormat::Aac => "m4a",
            AudioFormat::Wav => "wav",
            AudioFormat::Aiff => "aiff",
            AudioFormat::Wavpack => "wv",
            AudioFormat::Mp3 => "mp3",
            AudioFormat::Opus => "opus",
            AudioFormat::Vorbis => "ogg",
            AudioFormat::Wma => "wma",
            AudioFormat::M4b => "m4b",
        }
    }

    /// FFmpeg codec and container arguments.
    pub fn args(self, quality: &Quality) -> Vec<String> {
        let s = |v: &[&str]| v.iter().map(|a| a.to_string()).collect::<Vec<_>>();
        let kbps = |codec: &str, rate: u32, muxer: &str| {
            s(&["-c:a", codec, "-b:a", &format!("{rate}k"), "-f", muxer])
        };
        match self {
            AudioFormat::Flac => s(&[
                "-c:a",
                "flac",
                "-compression_level",
                &quality.flac_level.min(8).to_string(),
                "-f",
                "flac",
            ]),
            AudioFormat::Alac => s(&["-c:a", "alac", "-f", "ipod"]),
            AudioFormat::Wav => s(&["-c:a", "pcm_s16le", "-f", "wav"]),
            AudioFormat::Aiff => s(&["-c:a", "pcm_s16be", "-f", "aiff"]),
            AudioFormat::Wavpack => s(&["-c:a", "wavpack", "-f", "wv"]),
            AudioFormat::Mp3 => {
                let (flag, value) = match quality.mp3 {
                    Mp3Quality::V0 => ("-q:a", "0"),
                    Mp3Quality::V2 => ("-q:a", "2"),
                    Mp3Quality::Cbr320 => ("-b:a", "320k"),
                    Mp3Quality::Cbr192 => ("-b:a", "192k"),
                };
                s(&["-c:a", "libmp3lame", flag, value, "-f", "mp3"])
            }
            AudioFormat::Aac => kbps("aac", quality.aac_kbps, "ipod"),
            AudioFormat::Opus => kbps("libopus", quality.opus_kbps, "opus"),
            AudioFormat::Vorbis => s(&[
                "-c:a",
                "libvorbis",
                "-q:a",
                &quality.vorbis_quality.min(10).to_string(),
                "-f",
                "ogg",
            ]),
            AudioFormat::Wma => kbps("wmav2", quality.wma_kbps, "asf"),
            AudioFormat::M4b => kbps("aac", quality.m4b_kbps, "ipod"),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mp3Quality {
    #[default]
    V0,
    V2,
    Cbr320,
    Cbr192,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Quality {
    pub flac_level: u8,
    pub mp3: Mp3Quality,
    pub aac_kbps: u32,
    pub opus_kbps: u32,
    pub vorbis_quality: u8,
    pub wma_kbps: u32,
    pub m4b_kbps: u32,
}

impl Default for Quality {
    fn default() -> Self {
        Quality {
            flac_level: 5,
            mp3: Mp3Quality::V0,
            aac_kbps: 256,
            opus_kbps: 160,
            vorbis_quality: 6,
            wma_kbps: 192,
            m4b_kbps: 96,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChapterMark {
    pub title: String,
    /// Positions in samples.
    pub start: u64,
    pub end: u64,
}

/// An FFMETADATA file describing chapters (used for M4B).
pub fn ffmetadata(chapters: &[ChapterMark]) -> String {
    let escape = |s: &str| {
        s.chars()
            .flat_map(|c| match c {
                '=' | ';' | '#' | '\\' => vec!['\\', c],
                '\n' | '\r' => vec![' '],
                c => vec![c],
            })
            .collect::<String>()
    };
    let mut out = String::from(";FFMETADATA1\n");
    for c in chapters {
        let _ = write!(
            out,
            "[CHAPTER]\nTIMEBASE=1/{SAMPLE_RATE}\nSTART={}\nEND={}\ntitle={}\n",
            c.start,
            c.end,
            escape(&c.title)
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_escapes_special_characters() {
        let text = ffmetadata(&[ChapterMark {
            title: "A=B; #1".into(),
            start: 0,
            end: 44_100,
        }]);
        assert!(text.contains("title=A\\=B\\; \\#1\n"), "{text}");
    }
}

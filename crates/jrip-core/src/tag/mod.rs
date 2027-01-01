//! Reading and writing tags in every output format.

mod asf;
pub mod cleanup;
pub mod template;

use std::path::Path;

use lofty::ape::ApeTag;
use lofty::config::{ParseOptions, WriteOptions};
use lofty::mp4::{Atom, AtomData, AtomIdent, DataType, Ilst};
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::prelude::*;
use lofty::tag::items::Timestamp;
use lofty::tag::{ItemValue, Tag, TagType};
use lofty::wavpack::WavPackFile;
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// Extensions the re-tagger understands.
pub const AUDIO_EXTENSIONS: [&str; 12] = [
    "flac", "m4a", "m4b", "mp3", "wav", "aiff", "aif", "wv", "opus", "ogg", "oga", "wma",
];

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Tags {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub year: Option<u32>,
    pub genre: String,
    pub track: Option<u32>,
    pub track_total: Option<u32>,
    pub disc: Option<u32>,
    pub disc_total: Option<u32>,
    pub composer: String,
    pub comment: String,
    pub compilation: bool,
    pub isrc: String,
    pub musicbrainz_release: String,
    pub musicbrainz_recording: String,
    /// Marks the file as an audiobook (MP4 media type).
    pub audiobook: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Cover {
    pub mime: &'static str,
    pub data: Vec<u8>,
}

impl Cover {
    /// Accepts JPEG or PNG data.
    pub fn from_bytes(data: Vec<u8>) -> Option<Cover> {
        let mime = if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
            "image/jpeg"
        } else if data.starts_with(b"\x89PNG\r\n\x1a\n") {
            "image/png"
        } else {
            return None;
        };
        Some(Cover { mime, data })
    }

    pub fn extension(&self) -> &'static str {
        if self.mime == "image/png" {
            "png"
        } else {
            "jpg"
        }
    }

    pub fn data_url(&self) -> String {
        use base64::Engine;
        format!(
            "data:{};base64,{}",
            self.mime,
            base64::engine::general_purpose::STANDARD.encode(&self.data)
        )
    }
}

#[derive(Debug, Clone, Default)]
pub struct FileInfo {
    pub tags: Tags,
    pub cover: Option<Cover>,
    pub duration_seconds: f64,
}

fn extension(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

pub fn is_audio_file(path: &Path) -> bool {
    AUDIO_EXTENSIONS.contains(&extension(path).as_str())
}

fn tag_error(path: &Path) -> impl Fn(String) -> Error + '_ {
    move |message| Error::Tag {
        path: path.to_path_buf(),
        message,
    }
}

/// Writes tags and (if given) the front cover, replacing previous values.
///
/// With `cover` set to `None`, existing pictures are kept.
pub fn write(path: &Path, tags: &Tags, cover: Option<&Cover>) -> Result<()> {
    match extension(path).as_str() {
        "wma" => asf::write(path, tags, cover).map_err(tag_error(path)),
        ext => write_lofty(path, ext, tags, cover).map_err(tag_error(path)),
    }
}

pub fn read(path: &Path) -> Result<FileInfo> {
    match extension(path).as_str() {
        "wma" => asf::read(path).map_err(tag_error(path)),
        _ => read_lofty(path).map_err(tag_error(path)),
    }
}

fn set_text(tag: &mut Tag, key: ItemKey, value: &str) {
    tag.remove_key(key);
    if !value.is_empty() {
        tag.insert_text(key, value.to_string());
    }
}

fn set_number(tag: &mut Tag, key: ItemKey, value: Option<u32>) {
    let text = value.map(|v| v.to_string()).unwrap_or_default();
    set_text(tag, key, &text);
}

fn apply(tag: &mut Tag, tags: &Tags, cover: Option<&Cover>) {
    set_text(tag, ItemKey::TrackTitle, &tags.title);
    set_text(tag, ItemKey::TrackArtist, &tags.artist);
    set_text(tag, ItemKey::AlbumTitle, &tags.album);
    set_text(tag, ItemKey::AlbumArtist, &tags.album_artist);
    set_text(tag, ItemKey::Genre, &tags.genre);
    set_text(tag, ItemKey::Composer, &tags.composer);
    set_text(tag, ItemKey::Comment, &tags.comment);
    set_text(tag, ItemKey::Isrc, &tags.isrc);
    set_text(
        tag,
        ItemKey::MusicBrainzReleaseId,
        &tags.musicbrainz_release,
    );
    set_text(
        tag,
        ItemKey::MusicBrainzRecordingId,
        &tags.musicbrainz_recording,
    );
    set_text(
        tag,
        ItemKey::FlagCompilation,
        if tags.compilation { "1" } else { "" },
    );
    tag.remove_date();
    tag.remove_key(ItemKey::Year);
    if let Some(year) = tags.year.and_then(|y| u16::try_from(y).ok()) {
        tag.set_date(Timestamp {
            year,
            month: None,
            day: None,
            hour: None,
            minute: None,
            second: None,
        });
    }
    set_number(tag, ItemKey::TrackNumber, tags.track);
    set_number(tag, ItemKey::TrackTotal, tags.track_total);
    set_number(tag, ItemKey::DiscNumber, tags.disc);
    set_number(tag, ItemKey::DiscTotal, tags.disc_total);
    if let Some(cover) = cover {
        tag.remove_picture_type(PictureType::CoverFront);
        tag.remove_picture_type(PictureType::Other);
        let mime = if cover.mime == "image/png" {
            MimeType::Png
        } else {
            MimeType::Jpeg
        };
        tag.push_picture(
            Picture::unchecked(cover.data.clone())
                .pic_type(PictureType::CoverFront)
                .mime_type(mime)
                .build(),
        );
    }
}

fn write_options() -> WriteOptions {
    // ID3v2.3 is read by far more players than 2.4.
    WriteOptions::default().use_id3v23(true)
}

fn write_lofty(
    path: &Path,
    ext: &str,
    tags: &Tags,
    cover: Option<&Cover>,
) -> std::result::Result<(), String> {
    let e = |e: lofty::error::FileParseError| e.to_string();
    let w = |e: lofty::error::FileEncodingError| e.to_string();
    let mut file = lofty::read_from_path(path).map_err(e)?;
    let tag_type = file.primary_tag_type();
    if file.primary_tag().is_none() {
        file.insert_tag(Tag::new(tag_type));
    }
    let tag = file
        .primary_tag_mut()
        .ok_or_else(|| "this file type cannot hold tags".to_string())?;
    apply(tag, tags, cover);
    if tag_type == TagType::Mp4Ilst {
        // The generic tag cannot express the MP4 media type, so add it to the ilst.
        let mut ilst: Ilst = tag.clone().into();
        ilst.remove(&AtomIdent::Fourcc(*b"stik")).for_each(drop);
        if tags.audiobook {
            // Readers expect one byte; `SignedInteger` would write four.
            ilst.insert(Atom::new(
                AtomIdent::Fourcc(*b"stik"),
                AtomData::Unknown {
                    code: DataType::BeSignedInteger,
                    data: vec![2],
                },
            ));
        }
        return ilst.save_to_path(path, write_options()).map_err(w);
    }
    if tag_type == TagType::Ape {
        // Writing the generic tag would drop pictures.
        return ApeTag::from(tag.clone())
            .save_to_path(path, write_options())
            .map_err(w);
    }
    tag.save_to_path(path, write_options()).map_err(w)?;
    match ext {
        "mp3" => {
            // Stale ID3v1 or APE tags would contradict the new values.
            for old in [TagType::Id3v1, TagType::Ape] {
                let _ = old.remove_from_path(path, write_options());
            }
        }
        "wav" => {
            // Windows Explorer reads RIFF INFO rather than ID3.
            let mut info = Tag::new(TagType::RiffInfo);
            apply(&mut info, tags, None);
            info.save_to_path(path, write_options()).map_err(w)?;
        }
        _ => {}
    }
    Ok(())
}

fn read_lofty(path: &Path) -> std::result::Result<FileInfo, String> {
    let file = lofty::read_from_path(path).map_err(|e| e.to_string())?;
    let duration_seconds = file.properties().duration().as_secs_f64();
    let Some(tag) = file.primary_tag().or_else(|| file.first_tag()) else {
        return Ok(FileInfo {
            duration_seconds,
            ..FileInfo::default()
        });
    };
    let text = |key: ItemKey| tag.get_string(key).unwrap_or_default().to_string();
    let number = |key: ItemKey| tag.get_string(key).and_then(leading_number);
    let year = tag
        .date()
        .map(|d| u32::from(d.year))
        .or_else(|| number(ItemKey::Year))
        .or_else(|| number(ItemKey::RecordingDate));
    let tags = Tags {
        title: text(ItemKey::TrackTitle),
        artist: text(ItemKey::TrackArtist),
        album: text(ItemKey::AlbumTitle),
        album_artist: text(ItemKey::AlbumArtist),
        year,
        genre: text(ItemKey::Genre),
        track: tag.track().or_else(|| number(ItemKey::TrackNumber)),
        track_total: tag.track_total(),
        disc: tag.disk().or_else(|| number(ItemKey::DiscNumber)),
        disc_total: tag.disk_total(),
        composer: text(ItemKey::Composer),
        comment: text(ItemKey::Comment),
        compilation: tag.get_string(ItemKey::FlagCompilation) == Some("1"),
        isrc: text(ItemKey::Isrc),
        musicbrainz_release: text(ItemKey::MusicBrainzReleaseId),
        musicbrainz_recording: text(ItemKey::MusicBrainzRecordingId),
        audiobook: extension(path) == "m4b",
    };
    let cover = tag
        .pictures()
        .iter()
        .find(|p| p.pic_type() == PictureType::CoverFront)
        .or_else(|| tag.pictures().first())
        .and_then(|p| Cover::from_bytes(p.data().to_vec()))
        .or_else(|| ape_cover(path));
    Ok(FileInfo {
        tags,
        cover,
        duration_seconds,
    })
}

/// lofty's generic tag leaves APE pictures out, so read WavPack covers directly.
fn ape_cover(path: &Path) -> Option<Cover> {
    if extension(path) != "wv" {
        return None;
    }
    let mut file = std::fs::File::open(path).ok()?;
    let wavpack = WavPackFile::read_from(&mut file, ParseOptions::new()).ok()?;
    let ItemValue::Binary(data) = wavpack.ape()?.get("Cover Art (Front)")?.value() else {
        return None;
    };
    let start = data.iter().position(|&b| b == 0)? + 1;
    Cover::from_bytes(data[start..].to_vec())
}

/// Parses the leading digits of values such as "3/12" or "1999-04-01".
fn leading_number(value: &str) -> Option<u32> {
    let digits: String = value
        .trim()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

//! User settings. Every field has a default so nothing needs setting up.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::encode::{AudioFormat, Quality};
use crate::error::{Error, Result};
use crate::rip::RipMode;
use crate::tag::cleanup::FeatStyle;
use crate::tag::template;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    System,
    Dark,
    Light,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    /// Empty means "Jrip" inside the user's music folder.
    pub output_dir: String,
    pub format: AudioFormat,
    pub quality: Quality,
    pub rip_mode: RipMode,
    /// Drive read offset correction in samples.
    pub read_offset: i32,
    pub eject_after: bool,
    pub auto_rip: bool,
    pub theme: Theme,
    pub music_template: String,
    pub compilation_template: String,
    pub book_template: String,
    pub book_mp3_template: String,
    /// Apply capitalisation and "feat." cleanup to new matches.
    pub fix_capitalization: bool,
    pub feat_style: FeatStyle,
    /// Use the library's spelling for artists already in it.
    pub unify_artists: bool,
    pub embed_cover: bool,
    pub folder_image: bool,
    pub musicbrainz_enabled: bool,
    pub ctdb_enabled: bool,
    pub discogs_token: String,
    pub ffmpeg_path: String,
    pub silence_db: f64,
    pub silence_seconds: f64,
    pub level_volume: bool,
    pub target_lufs: f64,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            output_dir: String::new(),
            format: AudioFormat::Flac,
            quality: Quality::default(),
            rip_mode: RipMode::Auto,
            read_offset: 0,
            eject_after: true,
            auto_rip: false,
            theme: Theme::System,
            music_template: template::DEFAULT_MUSIC.into(),
            compilation_template: template::DEFAULT_COMPILATION.into(),
            book_template: template::DEFAULT_BOOK.into(),
            book_mp3_template: template::DEFAULT_BOOK_MP3.into(),
            fix_capitalization: false,
            feat_style: FeatStyle::Keep,
            unify_artists: true,
            embed_cover: true,
            folder_image: true,
            musicbrainz_enabled: true,
            ctdb_enabled: true,
            discogs_token: String::new(),
            ffmpeg_path: String::new(),
            silence_db: -35.0,
            silence_seconds: 2.0,
            level_volume: true,
            target_lufs: -18.0,
        }
    }
}

impl Settings {
    pub fn load(path: &Path) -> Self {
        crate::store::load_or_default(path)
    }

    pub fn validate(&self) -> Result<()> {
        for (name, value) in [
            ("Album template", &self.music_template),
            ("Compilation template", &self.compilation_template),
            ("Audiobook template", &self.book_template),
            ("Audiobook MP3 template", &self.book_mp3_template),
        ] {
            template::validate(value).map_err(|e| Error::other(format!("{name}: {e}")))?;
        }
        if !(-5879..=5879).contains(&self.read_offset) {
            return Err(Error::other("Read offset must be between -5879 and 5879"));
        }
        Ok(())
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        self.validate()?;
        crate::store::save(path, self)
    }

    pub fn output_directory(&self, music_dir: &Path) -> PathBuf {
        if self.output_dir.trim().is_empty() {
            music_dir.join("Jrip")
        } else {
            PathBuf::from(self.output_dir.trim())
        }
    }
}

//! User settings. Every field has a default so nothing needs setting up.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::encode::{AudioFormat, Quality};
use crate::error::{Error, Result};
use crate::metadata::vision;
use crate::notify;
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

/// Which songs of a Rejoice Music disc stay ticked, by whether they use instruments.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InstrumentFilter {
    #[default]
    Keep,
    Skip,
    Only,
}

/// The service that reads track lists from photos of a CD.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AiProvider {
    /// An OpenAI-compatible server on this computer or network (Ollama, LM Studio, llama.cpp).
    #[default]
    Local,
    Gemini,
    Puter,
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
    /// Rejoice Music's catalog is the first source for disc details.
    pub rejoice_enabled: bool,
    pub rejoice_instruments: InstrumentFilter,
    pub rejoice_skip_drums: bool,
    pub musicbrainz_enabled: bool,
    pub ctdb_enabled: bool,
    pub discogs_token: String,
    pub ffmpeg_path: String,
    pub silence_db: f64,
    pub silence_seconds: f64,
    pub level_volume: bool,
    pub target_lufs: f64,
    /// Native notifications when a job ends while Jrip is in the background.
    pub desktop_notifications: bool,
    /// Push notifications through ntfy; an empty topic turns them off.
    pub ntfy_topic: String,
    pub ntfy_server: String,
    pub ntfy_token: String,
    /// The service that reads track lists from photos of a CD.
    pub ai_provider: AiProvider,
    pub ai_local_url: String,
    pub ai_local_key: String,
    /// Empty means a model that can read images, picked from the server's list.
    pub ai_local_model: String,
    pub ai_gemini_key: String,
    pub ai_gemini_model: String,
    pub ai_puter_token: String,
    pub ai_puter_model: String,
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
            rejoice_enabled: true,
            rejoice_instruments: InstrumentFilter::Keep,
            rejoice_skip_drums: false,
            musicbrainz_enabled: true,
            ctdb_enabled: true,
            discogs_token: String::new(),
            ffmpeg_path: String::new(),
            silence_db: -35.0,
            silence_seconds: 2.0,
            level_volume: true,
            target_lufs: -18.0,
            desktop_notifications: true,
            ntfy_topic: String::new(),
            ntfy_server: notify::DEFAULT_SERVER.into(),
            ntfy_token: String::new(),
            ai_provider: AiProvider::Local,
            ai_local_url: vision::LOCAL_URL.into(),
            ai_local_key: String::new(),
            ai_local_model: String::new(),
            ai_gemini_key: String::new(),
            ai_gemini_model: String::new(),
            ai_puter_token: String::new(),
            ai_puter_model: String::new(),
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
        let topic = self.ntfy_topic.trim();
        if !topic.is_empty() && !notify::valid_topic(topic) {
            return Err(Error::other(
                "ntfy topic: use up to 64 letters, numbers, - or _",
            ));
        }
        for (name, url) in [
            ("ntfy server", &self.ntfy_server),
            ("Local AI server", &self.ai_local_url),
        ] {
            let url = url.trim();
            if !url.is_empty() && !url.starts_with("http://") && !url.starts_with("https://") {
                return Err(Error::other(format!(
                    "{name}: the address must start with http:// or https://"
                )));
            }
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

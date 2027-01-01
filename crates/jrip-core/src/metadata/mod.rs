//! Album details from Rejoice Music, MusicBrainz, Cover Art Archive and Discogs,
//! with CD-TEXT and placeholders when nothing is found. CUETools DB lookups and
//! reading track lists from photos live here too.

pub mod coverart;
pub mod ctdb;
pub mod discogs;
pub mod http;
pub mod musicbrainz;
pub mod rejoice;
pub mod vision;

use std::sync::Arc;

use serde::{Deserialize, Serialize};

pub use ctdb::Ctdb;

use crate::disc::DiscInfo;
use crate::error::{Error, Result};
use crate::model::AlbumMetadata;
use crate::settings::Settings;
use crate::tag::Cover;
use http::Client;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MatchSource {
    Rejoice,
    Musicbrainz,
    Discogs,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseMatch {
    pub source: MatchSource,
    pub id: String,
    pub title: String,
    pub artist: String,
    pub date: String,
    pub country: String,
    pub label: String,
    pub catalog: String,
    pub barcode: String,
    pub format: String,
    pub disambiguation: String,
    /// The disc ID is listed on this release.
    pub exact: bool,
    pub track_count: Option<u32>,
    /// Filled when the track list is already known.
    pub metadata: Option<AlbumMetadata>,
    pub cover_url: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Identification {
    pub matches: Vec<ReleaseMatch>,
    pub selected: Option<usize>,
    pub metadata: AlbumMetadata,
    /// Problems reaching services, shown to the user.
    pub errors: Vec<String>,
}

/// Service addresses; the `JRIP_*_BASE` variables point tests elsewhere.
#[derive(Debug, Clone)]
pub struct Endpoints {
    pub rejoice: String,
    pub musicbrainz: String,
    pub coverart: String,
    pub discogs: String,
    pub ctdb: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        let get =
            |var: &str, default: &str| std::env::var(var).unwrap_or_else(|_| default.to_string());
        Endpoints {
            rejoice: get("JRIP_REJOICE_BASE", "https://musicdata.rejoicemusic.org"),
            musicbrainz: get("JRIP_MB_BASE", "https://musicbrainz.org"),
            coverart: get("JRIP_CAA_BASE", "https://coverartarchive.org"),
            discogs: get("JRIP_DISCOGS_BASE", "https://api.discogs.com"),
            ctdb: get("JRIP_CTDB_BASE", "http://db.cuetools.net"),
        }
    }
}

pub(crate) fn year_of(date: &str) -> Option<u32> {
    date.get(..4)?.parse().ok().filter(|&y| y > 1000)
}

#[derive(Clone, Default)]
pub struct Metadata {
    client: Arc<Client>,
    endpoints: Endpoints,
    catalog: Arc<rejoice::Cache>,
}

impl Metadata {
    pub fn new(endpoints: Endpoints) -> Self {
        Metadata {
            client: Arc::new(Client::new()),
            endpoints,
            catalog: Arc::default(),
        }
    }

    pub fn verification_db(&self) -> Ctdb {
        Ctdb::new(self.client.clone(), self.endpoints.ctdb.clone())
    }

    fn catalog(&self) -> Result<Arc<rejoice::Catalog>> {
        self.catalog.get(&self.client, &self.endpoints.rejoice)
    }

    fn finish(mut metadata: AlbumMetadata, settings: &Settings) -> AlbumMetadata {
        metadata.apply_cleanup(settings.fix_capitalization, settings.feat_style);
        metadata
    }

    /// Looks the disc up and picks the best match.
    pub fn identify(&self, info: &DiscInfo, settings: &Settings) -> Identification {
        let mut matches = Vec::new();
        let mut errors = Vec::new();
        let mut preferred = None;
        if settings.rejoice_enabled {
            match self.catalog() {
                Ok(catalog) => preferred = catalog.lookup(info),
                Err(e) => errors.push(e.to_string()),
            }
        }
        if settings.musicbrainz_enabled {
            match musicbrainz::lookup_disc(&self.client, &self.endpoints.musicbrainz, info) {
                Ok(found) => matches = found,
                Err(e) => errors.push(e.to_string()),
            }
        }
        let token = settings.discogs_token.trim();
        if matches.is_empty() && preferred.is_none() && !token.is_empty() {
            let cdtext = info.cdtext.clone().unwrap_or_default();
            let found = discogs::search(
                &self.client,
                &self.endpoints.discogs,
                token,
                info.mcn.as_deref().unwrap_or_default(),
                cdtext.performer.as_deref().unwrap_or_default(),
                cdtext.title.as_deref().unwrap_or_default(),
            );
            match found {
                Ok(found) => matches = found,
                Err(e) => errors.push(e.to_string()),
            }
        }
        rank(&mut matches, info);
        if let Some(mut found) = preferred {
            // The catalog has no artwork; use the same disc's on MusicBrainz.
            found.cover_url = matches
                .iter()
                .find(|m| {
                    m.source == MatchSource::Musicbrainz
                        && (m.exact || rejoice::same_album(m, &found))
                })
                .map(|m| coverart::front_url(&self.endpoints.coverart, "release", &m.id));
            matches.insert(0, found);
        }

        let mut result = Identification {
            selected: None,
            metadata: Metadata::finish(AlbumMetadata::from_disc(info), settings),
            matches,
            errors,
        };
        if !result.matches.is_empty() {
            match self.select(&mut result.matches[0], info, settings) {
                Ok(metadata) => {
                    result.metadata = metadata;
                    result.selected = Some(0);
                }
                Err(e) => result.errors.push(e.to_string()),
            }
        }
        result
    }

    /// Track details for a match, fetching them if needed.
    pub fn select(
        &self,
        chosen: &mut ReleaseMatch,
        info: &DiscInfo,
        settings: &Settings,
    ) -> Result<AlbumMetadata> {
        if chosen.metadata.is_none() {
            let missing = || Error::Network("That release could not be loaded".into());
            let metadata = match chosen.source {
                MatchSource::Rejoice => self
                    .catalog()?
                    .details(&chosen.id, info)
                    .ok_or_else(missing)?,
                MatchSource::Musicbrainz => musicbrainz::release_details(
                    &self.client,
                    &self.endpoints.musicbrainz,
                    &chosen.id,
                    info,
                )?
                .ok_or_else(missing)?,
                MatchSource::Discogs => {
                    let (metadata, image) = discogs::release_details(
                        &self.client,
                        &self.endpoints.discogs,
                        &settings.discogs_token,
                        &chosen.id,
                        info,
                    )?
                    .ok_or_else(missing)?;
                    chosen.cover_url = image;
                    metadata
                }
            };
            chosen.metadata = Some(metadata);
        }
        let metadata = chosen.metadata.clone().expect("filled above");
        Ok(Metadata::finish(metadata, settings))
    }

    /// Manual search by artist and album name.
    pub fn search(&self, artist: &str, title: &str, settings: &Settings) -> Identification {
        let mut result = Identification::default();
        if settings.rejoice_enabled {
            match self.catalog() {
                Ok(catalog) => result.matches = catalog.search(artist, title),
                Err(e) => result.errors.push(e.to_string()),
            }
        }
        if settings.musicbrainz_enabled {
            match musicbrainz::search(&self.client, &self.endpoints.musicbrainz, artist, title) {
                Ok(found) => result.matches.extend(found),
                Err(e) => result.errors.push(e.to_string()),
            }
        }
        let token = settings.discogs_token.trim();
        if !token.is_empty() {
            match discogs::search(
                &self.client,
                &self.endpoints.discogs,
                token,
                "",
                artist,
                title,
            ) {
                Ok(found) => result.matches.extend(found),
                Err(e) => result.errors.push(e.to_string()),
            }
        }
        result
    }

    /// Cover art for a match: Cover Art Archive, or the Discogs image if the user chose it.
    pub fn cover(&self, chosen: &ReleaseMatch, settings: &Settings) -> Result<Option<Cover>> {
        match chosen.source {
            MatchSource::Rejoice => self.borrowed_cover(chosen, settings),
            MatchSource::Musicbrainz => {
                let group = chosen
                    .metadata
                    .as_ref()
                    .map(|m| m.musicbrainz_release_group.clone())
                    .unwrap_or_default();
                coverart::front(&self.client, &self.endpoints.coverart, &chosen.id, &group)
            }
            MatchSource::Discogs => match &chosen.cover_url {
                Some(url) => discogs::image(&self.client, &settings.discogs_token, url),
                None => Ok(None),
            },
        }
    }

    /// Rejoice Music has no artwork, so find the same album on MusicBrainz.
    fn borrowed_cover(&self, chosen: &ReleaseMatch, settings: &Settings) -> Result<Option<Cover>> {
        if !settings.musicbrainz_enabled {
            return Ok(None);
        }
        if let Some(url) = &chosen.cover_url
            && let Some(cover) = coverart::download(&self.client, url)?
        {
            return Ok(Some(cover));
        }
        let found = musicbrainz::search(
            &self.client,
            &self.endpoints.musicbrainz,
            &chosen.artist,
            &chosen.title,
        )?;
        let same = found.iter().filter(|m| rejoice::same_album(m, chosen));
        for release in same.take(3) {
            let cover = coverart::front(&self.client, &self.endpoints.coverart, &release.id, "")?;
            if cover.is_some() {
                return Ok(cover);
            }
        }
        Ok(None)
    }
}

/// Exact disc ID first, then matching barcodes, then the earliest release.
fn rank(matches: &mut [ReleaseMatch], info: &DiscInfo) {
    let barcode = info
        .mcn
        .as_deref()
        .unwrap_or_default()
        .trim_start_matches('0');
    matches.sort_by_key(|m| {
        (
            !m.exact,
            barcode.is_empty() || m.barcode.trim_start_matches('0') != barcode,
            year_of(&m.date).unwrap_or(u32::MAX),
        )
    });
}

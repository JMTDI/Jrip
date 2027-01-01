//! MusicBrainz web service (1 request per second, identifying User-Agent).

use std::time::Duration;

use serde::Deserialize;

use super::http::{Client, Service, encode};
use super::{MatchSource, ReleaseMatch, year_of};
use crate::disc::{DiscInfo, discid};
use crate::error::Result;
use crate::model::{AlbumMetadata, TrackMeta, VARIOUS_ARTISTS};
use crate::tag::cleanup::title_case;

const SERVICE: Service = Service {
    name: "MusicBrainz",
    spacing: Duration::from_millis(1100),
};
const VARIOUS_ARTISTS_ID: &str = "89ad4ac3-39f7-470e-963a-56509c546377";
const INCLUDES: &str = "artist-credits+recordings+release-groups+labels";

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
struct Release {
    id: String,
    title: String,
    date: Option<String>,
    country: Option<String>,
    barcode: Option<String>,
    disambiguation: Option<String>,
    artist_credit: Vec<Credit>,
    label_info: Vec<LabelInfo>,
    media: Vec<Medium>,
    release_group: Option<ReleaseGroup>,
    genres: Vec<Genre>,
    track_count: Option<u32>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Credit {
    name: String,
    joinphrase: String,
    artist: Option<ArtistRef>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct ArtistRef {
    id: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
struct LabelInfo {
    catalog_number: Option<String>,
    label: Option<Named>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Named {
    name: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
struct Medium {
    format: Option<String>,
    position: u32,
    discs: Vec<ArtistRef>,
    tracks: Vec<Track>,
    track_count: u32,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
struct Track {
    title: String,
    artist_credit: Vec<Credit>,
    recording: Option<Recording>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
struct Recording {
    id: String,
    artist_credit: Vec<Credit>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
struct ReleaseGroup {
    id: String,
    first_release_date: Option<String>,
    genres: Vec<Genre>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Genre {
    name: String,
    count: i64,
}

#[derive(Debug, Default, Deserialize)]
struct Releases {
    #[serde(default)]
    releases: Vec<Release>,
}

fn credit(credits: &[Credit]) -> String {
    credits
        .iter()
        .map(|c| format!("{}{}", c.name, c.joinphrase))
        .collect()
}

fn is_cd(medium: &Medium) -> bool {
    medium
        .format
        .as_deref()
        .is_none_or(|f| f.is_empty() || f.contains("CD"))
}

/// The medium of a release that is the inserted disc, and whether its disc ID matched.
fn pick_medium<'a>(release: &'a Release, id: &str, tracks: usize) -> Option<(&'a Medium, bool)> {
    let count_matches = |m: &&Medium| m.tracks.len() == tracks;
    release
        .media
        .iter()
        .find(|m| m.discs.iter().any(|d| d.id == id))
        .map(|m| (m, true))
        .or_else(|| {
            release
                .media
                .iter()
                .filter(|m| is_cd(m))
                .find(count_matches)
                .or_else(|| release.media.iter().find(count_matches))
                .map(|m| (m, false))
        })
}

fn top_genre(release: &Release) -> String {
    let group = release.release_group.iter().flat_map(|g| &g.genres);
    release
        .genres
        .iter()
        .chain(group)
        .max_by_key(|g| g.count)
        .map(|g| title_case(&g.name))
        .unwrap_or_default()
}

fn album(release: &Release, medium: &Medium, info: &DiscInfo) -> AlbumMetadata {
    let album_artist = credit(&release.artist_credit);
    let compilation = release.artist_credit.iter().any(|c| {
        c.artist
            .as_ref()
            .is_some_and(|a| a.id == VARIOUS_ARTISTS_ID)
    });
    let album_artist = if compilation {
        VARIOUS_ARTISTS.to_string()
    } else {
        album_artist
    };
    let numbers = info.toc.audio_track_numbers();
    let tracks = medium
        .tracks
        .iter()
        .zip(&numbers)
        .map(|(track, &number)| {
            let recording = track.recording.as_ref();
            let artist = [
                credit(&track.artist_credit),
                recording
                    .map(|r| credit(&r.artist_credit))
                    .unwrap_or_default(),
            ]
            .into_iter()
            .find(|a| !a.is_empty())
            .unwrap_or_else(|| album_artist.clone());
            TrackMeta {
                number,
                title: track.title.clone(),
                artist,
                isrc: info.isrcs.get(&number).cloned().unwrap_or_default(),
                musicbrainz_recording: recording.map(|r| r.id.clone()).unwrap_or_default(),
            }
        })
        .collect();
    let group = release.release_group.as_ref();
    let year = group
        .and_then(|g| g.first_release_date.as_deref())
        .and_then(year_of)
        .or_else(|| release.date.as_deref().and_then(year_of));
    let cd_media: Vec<&Medium> = release.media.iter().filter(|m| is_cd(m)).collect();
    let disc_number = cd_media
        .iter()
        .position(|m| m.position == medium.position)
        .map_or(medium.position.max(1), |i| i as u32 + 1);
    let label = release.label_info.first();
    let mut metadata = AlbumMetadata {
        album: release.title.clone(),
        album_artist,
        year,
        genre: top_genre(release),
        disc_number,
        disc_total: (cd_media.len() as u32).max(1),
        compilation,
        tracks,
        musicbrainz_release: release.id.clone(),
        musicbrainz_release_group: group.map(|g| g.id.clone()).unwrap_or_default(),
        discogs_release: None,
        barcode: release.barcode.clone().unwrap_or_default(),
        label: label
            .and_then(|l| l.label.as_ref())
            .map(|l| l.name.clone())
            .unwrap_or_default(),
        catalog: label
            .and_then(|l| l.catalog_number.clone())
            .unwrap_or_default(),
        country: release.country.clone().unwrap_or_default(),
        format: medium.format.clone().unwrap_or_default(),
        rejoice: None,
    };
    metadata.align_tracks(&numbers);
    metadata
}

fn summary(release: &Release) -> ReleaseMatch {
    let label = release.label_info.first();
    let track_count = release.track_count.or_else(|| {
        (!release.media.is_empty()).then(|| release.media.iter().map(|m| m.track_count).sum())
    });
    let mut formats: Vec<&str> = release
        .media
        .iter()
        .filter_map(|m| m.format.as_deref())
        .collect();
    formats.dedup();
    ReleaseMatch {
        source: MatchSource::Musicbrainz,
        id: release.id.clone(),
        title: release.title.clone(),
        artist: credit(&release.artist_credit),
        date: release.date.clone().unwrap_or_default(),
        country: release.country.clone().unwrap_or_default(),
        label: label
            .and_then(|l| l.label.as_ref())
            .map(|l| l.name.clone())
            .unwrap_or_default(),
        catalog: label
            .and_then(|l| l.catalog_number.clone())
            .unwrap_or_default(),
        barcode: release.barcode.clone().unwrap_or_default(),
        format: formats.join(" + "),
        disambiguation: release.disambiguation.clone().unwrap_or_default(),
        exact: false,
        track_count,
        metadata: None,
        cover_url: None,
    }
}

fn matches(releases: &[Release], info: &DiscInfo) -> Vec<ReleaseMatch> {
    let id = info.disc_id();
    let tracks = info.toc.audio_track_numbers().len();
    releases
        .iter()
        .filter_map(|release| {
            let (medium, exact) = pick_medium(release, &id, tracks)?;
            let mut m = summary(release);
            m.exact = exact;
            m.format = medium.format.clone().unwrap_or_default();
            m.track_count = Some(medium.tracks.len() as u32);
            m.metadata = Some(album(release, medium, info));
            Some(m)
        })
        .collect()
}

/// Releases with this disc ID, or with a similar track layout.
pub fn lookup_disc(client: &Client, base: &str, info: &DiscInfo) -> Result<Vec<ReleaseMatch>> {
    let url = format!(
        "{base}/ws/2/discid/{}?toc={}&cdstubs=no&fmt=json&inc={INCLUDES}",
        info.disc_id(),
        discid::musicbrainz_toc_param(&info.toc),
    );
    // Genres are a newer include; retry without them if the server rejects it.
    let found: Option<Releases> = match client.get_json(SERVICE, &format!("{url}+genres"), &[]) {
        Err(e) if e.to_string().contains("error 400") => client.get_json(SERVICE, &url, &[])?,
        other => other?,
    };
    Ok(found.map_or_else(Vec::new, |r| matches(&r.releases, info)))
}

/// Full track details for a release chosen from search results.
pub fn release_details(
    client: &Client,
    base: &str,
    id: &str,
    info: &DiscInfo,
) -> Result<Option<AlbumMetadata>> {
    let url = format!(
        "{base}/ws/2/release/{}?fmt=json&inc={INCLUDES}+discids+genres",
        encode(id)
    );
    let release: Option<Release> = client.get_json(SERVICE, &url, &[])?;
    Ok(release.and_then(|r| {
        let (medium, _) = pick_medium(&r, &info.disc_id(), info.toc.audio_track_numbers().len())
            .or_else(|| r.media.first().map(|m| (m, false)))?;
        Some(album(&r, medium, info))
    }))
}

fn quoted(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Text search for releases.
pub fn search(client: &Client, base: &str, artist: &str, title: &str) -> Result<Vec<ReleaseMatch>> {
    let mut query = Vec::new();
    if !title.trim().is_empty() {
        query.push(format!("release:{}", quoted(title.trim())));
    }
    if !artist.trim().is_empty() {
        query.push(format!("artist:{}", quoted(artist.trim())));
    }
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let url = format!(
        "{base}/ws/2/release?limit=25&fmt=json&query={}",
        encode(&query.join(" AND "))
    );
    let found: Option<Releases> = client.get_json(SERVICE, &url, &[])?;
    Ok(found.map_or_else(Vec::new, |r| r.releases.iter().map(summary).collect()))
}

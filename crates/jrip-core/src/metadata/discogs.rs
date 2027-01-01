//! Discogs, only when the user adds their own access token.
//!
//! This application uses Discogs' API but is not affiliated with, sponsored or
//! endorsed by Discogs. "Discogs" is a trademark of Zink Media, LLC.

use std::time::Duration;

use serde::Deserialize;

use super::http::{Client, Service, encode};
use super::{MatchSource, ReleaseMatch};
use crate::disc::DiscInfo;
use crate::error::Result;
use crate::model::{AlbumMetadata, TrackMeta, VARIOUS_ARTISTS};
use crate::tag::Cover;

const SERVICE: Service = Service {
    name: "Discogs",
    spacing: Duration::from_millis(1100),
};

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Search {
    results: Vec<SearchResult>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct SearchResult {
    id: u64,
    title: String,
    year: Option<String>,
    country: Option<String>,
    label: Vec<String>,
    catno: Option<String>,
    format: Vec<String>,
    barcode: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Release {
    id: u64,
    title: String,
    artists: Vec<Artist>,
    year: u32,
    genres: Vec<String>,
    styles: Vec<String>,
    labels: Vec<Label>,
    country: String,
    tracklist: Vec<Track>,
    images: Vec<Image>,
    identifiers: Vec<Identifier>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Artist {
    name: String,
    anv: String,
    join: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Label {
    name: String,
    catno: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Track {
    position: String,
    #[serde(rename = "type_")]
    kind: String,
    title: String,
    artists: Vec<Artist>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Image {
    #[serde(rename = "type")]
    kind: String,
    uri: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Identifier {
    #[serde(rename = "type")]
    kind: String,
    value: String,
}

/// "Name (2)" is Discogs' way of telling namesakes apart.
fn clean_name(name: &str) -> &str {
    match name.rsplit_once(" (") {
        Some((head, n))
            if n.strip_suffix(')')
                .is_some_and(|n| n.parse::<u32>().is_ok()) =>
        {
            head
        }
        _ => name,
    }
}

fn artist_credit(artists: &[Artist]) -> String {
    let mut out = String::new();
    for (i, a) in artists.iter().enumerate() {
        let name = if a.anv.is_empty() {
            clean_name(&a.name)
        } else {
            &a.anv
        };
        out.push_str(name);
        if i + 1 < artists.len() {
            match a.join.trim() {
                "" | "," => out.push_str(", "),
                join => out.push_str(&format!(" {join} ")),
            }
        }
    }
    if out == "Various" {
        out = VARIOUS_ARTISTS.into();
    }
    out
}

/// The tracks of the disc with `count` tracks (positions like "2-5" mean disc 2).
fn disc_tracks(tracks: &[Track], count: usize) -> (u32, u32, Vec<&Track>) {
    let mut discs: Vec<(String, Vec<&Track>)> = Vec::new();
    for track in tracks.iter().filter(|t| t.kind != "heading") {
        let disc = track
            .position
            .rsplit_once(['-', '.'])
            .map_or(String::new(), |(d, _)| d.to_string());
        match discs.iter_mut().find(|(d, _)| *d == disc) {
            Some((_, list)) => list.push(track),
            None => discs.push((disc, vec![track])),
        }
    }
    let total = discs.len().max(1) as u32;
    match discs.iter().position(|(_, list)| list.len() == count) {
        Some(i) => (i as u32 + 1, total, discs.swap_remove(i).1),
        None => (
            1,
            1,
            tracks.iter().filter(|t| t.kind != "heading").collect(),
        ),
    }
}

fn auth(token: &str) -> String {
    format!("Discogs token={}", token.trim())
}

pub fn search(
    client: &Client,
    base: &str,
    token: &str,
    barcode: &str,
    artist: &str,
    title: &str,
) -> Result<Vec<ReleaseMatch>> {
    let mut url = format!("{base}/database/search?type=release&per_page=15");
    if !barcode.is_empty() {
        url.push_str(&format!("&barcode={}", encode(barcode)));
    } else if !(artist.trim().is_empty() && title.trim().is_empty()) {
        url.push_str(&format!(
            "&format=CD&artist={}&release_title={}",
            encode(artist.trim()),
            encode(title.trim())
        ));
    } else {
        return Ok(Vec::new());
    }
    let found: Option<Search> =
        client.get_json(SERVICE, &url, &[("Authorization", &auth(token))])?;
    Ok(found
        .map_or_else(Vec::new, |s| s.results)
        .into_iter()
        .map(|r| {
            let (artist, title) = r
                .title
                .split_once(" - ")
                .map_or((String::new(), r.title.clone()), |(a, t)| {
                    (clean_name(a).to_string(), t.to_string())
                });
            ReleaseMatch {
                source: MatchSource::Discogs,
                id: r.id.to_string(),
                title,
                artist,
                date: r.year.unwrap_or_default(),
                country: r.country.unwrap_or_default(),
                label: r.label.first().cloned().unwrap_or_default(),
                catalog: r.catno.unwrap_or_default(),
                barcode: r.barcode.first().cloned().unwrap_or_default(),
                format: r.format.join(", "),
                disambiguation: String::new(),
                exact: false,
                track_count: None,
                metadata: None,
                cover_url: None,
            }
        })
        .collect())
}

/// Track details and the cover image address.
pub fn release_details(
    client: &Client,
    base: &str,
    token: &str,
    id: &str,
    info: &DiscInfo,
) -> Result<Option<(AlbumMetadata, Option<String>)>> {
    let url = format!("{base}/releases/{}", encode(id));
    let release: Option<Release> =
        client.get_json(SERVICE, &url, &[("Authorization", &auth(token))])?;
    let Some(r) = release else {
        return Ok(None);
    };
    let numbers = info.toc.audio_track_numbers();
    let album_artist = artist_credit(&r.artists);
    let (disc_number, disc_total, list) = disc_tracks(&r.tracklist, numbers.len());
    let tracks = list
        .iter()
        .zip(&numbers)
        .map(|(t, &number)| TrackMeta {
            number,
            title: t.title.clone(),
            artist: if t.artists.is_empty() {
                album_artist.clone()
            } else {
                artist_credit(&t.artists)
            },
            isrc: info.isrcs.get(&number).cloned().unwrap_or_default(),
            musicbrainz_recording: String::new(),
        })
        .collect();
    let mut metadata = AlbumMetadata {
        album: r.title,
        compilation: album_artist == VARIOUS_ARTISTS,
        album_artist,
        year: (r.year > 0).then_some(r.year),
        genre: r
            .styles
            .first()
            .or(r.genres.first())
            .cloned()
            .unwrap_or_default(),
        disc_number,
        disc_total,
        tracks,
        discogs_release: Some(r.id),
        barcode: r
            .identifiers
            .iter()
            .find(|i| i.kind == "Barcode")
            .map(|i| i.value.replace(' ', ""))
            .unwrap_or_default(),
        label: r
            .labels
            .first()
            .map(|l| clean_name(&l.name).to_string())
            .unwrap_or_default(),
        catalog: r
            .labels
            .first()
            .map(|l| l.catno.clone())
            .unwrap_or_default(),
        country: r.country,
        format: "CD".into(),
        ..AlbumMetadata::default()
    };
    metadata.align_tracks(&numbers);
    let image = r
        .images
        .iter()
        .find(|i| i.kind == "primary")
        .or(r.images.first())
        .map(|i| i.uri.clone())
        .filter(|u| !u.is_empty());
    Ok(Some((metadata, image)))
}

pub fn image(client: &Client, token: &str, url: &str) -> Result<Option<Cover>> {
    let data = client.get(SERVICE, url, &[("Authorization", &auth(token))])?;
    Ok(data.and_then(Cover::from_bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_disc_positions() {
        assert_eq!(clean_name("Nirvana (2)"), "Nirvana");
        assert_eq!(clean_name("Live (Remastered)"), "Live (Remastered)");
        let track = |position: &str| Track {
            position: position.into(),
            kind: "track".into(),
            ..Track::default()
        };
        let tracks: Vec<Track> = ["1-1", "1-2", "2-1", "2-2", "2-3"].map(track).into();
        let (disc, total, list) = disc_tracks(&tracks, 3);
        assert_eq!((disc, total, list.len()), (2, 2, 3));
    }
}

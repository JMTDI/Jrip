//! Reads a track list from photos of a CD or its case with a vision model, through any
//! OpenAI-compatible chat API: a local server, Google Gemini or Puter.

use std::time::Duration;

use serde::Serialize;
use serde_json::{Value, json};

use super::http;
use crate::error::{Error, Result};
use crate::model::{AlbumMetadata, UNKNOWN_ALBUM, UNKNOWN_ARTIST, VARIOUS_ARTISTS};
use crate::settings::{AiProvider, Settings};
use crate::tag::cleanup::{fold, title_case};

pub const LOCAL_URL: &str = "http://localhost:11434/v1";
pub const GEMINI_URL: &str = "https://generativelanguage.googleapis.com/v1beta/openai";
pub const PUTER_URL: &str = "https://api.puter.com/puterai/openai/v1";
/// Used when a cloud service's model list can't be read.
pub const FALLBACK_CLOUD_MODEL: &str = "gemini-3.8-flash";

const LIST_TIMEOUT: Duration = Duration::from_secs(20);
const CLOUD_READ_TIMEOUT: Duration = Duration::from_secs(600);
/// A local model without a graphics card can take many minutes per photo.
const LOCAL_READ_TIMEOUT: Duration = Duration::from_secs(1800);
const MAX_PHOTOS: usize = 8;
const MAX_PHOTO_BYTES: usize = 16 * 1024 * 1024;
const MAX_REPLY: u64 = 10 * 1024 * 1024;

/// Name fragments of models that can read images, best first.
const VISION_NAMES: [&str; 15] = [
    "vl",
    "vision",
    "llava",
    "gemma-4",
    "gemma4",
    "gemma-3",
    "gemma3",
    "pixtral",
    "minicpm-v",
    "moondream",
    "mistral-small3",
    "llama4",
    "llama-4",
    "qwen3.6",
    "qwen3.5",
];

#[derive(Debug, Clone)]
pub struct Endpoint {
    pub provider: AiProvider,
    pub url: String,
    pub key: String,
    /// Empty picks one from the server's model list.
    pub model: String,
}

impl Endpoint {
    pub fn from_settings(settings: &Settings) -> Result<Self> {
        let (url, key, model) = match settings.ai_provider {
            AiProvider::Local => (
                local_url(&settings.ai_local_url),
                &settings.ai_local_key,
                &settings.ai_local_model,
            ),
            AiProvider::Gemini => (
                GEMINI_URL.into(),
                &settings.ai_gemini_key,
                &settings.ai_gemini_model,
            ),
            AiProvider::Puter => (
                PUTER_URL.into(),
                &settings.ai_puter_token,
                &settings.ai_puter_model,
            ),
        };
        let key = key.trim().to_string();
        if key.is_empty() {
            match settings.ai_provider {
                AiProvider::Gemini => {
                    return Err(Error::other(
                        "Add your Gemini API key in Settings (get one at aistudio.google.com/apikey)",
                    ));
                }
                AiProvider::Puter => {
                    return Err(Error::other(
                        "Add your Puter auth token in Settings (puter.com/dashboard, Create token)",
                    ));
                }
                AiProvider::Local => {}
            }
        }
        Ok(Endpoint {
            provider: settings.ai_provider,
            url,
            key,
            model: model.trim().to_string(),
        })
    }

    fn name(&self) -> &'static str {
        match self.provider {
            AiProvider::Local => "The AI server",
            AiProvider::Gemini => "Gemini",
            AiProvider::Puter => "Puter",
        }
    }
}

/// Completes an address such as `http://192.168.1.5:8080` with `/v1`.
fn local_url(url: &str) -> String {
    let url = url.trim().trim_end_matches('/');
    let url = if url.is_empty() { LOCAL_URL } else { url };
    let after_scheme = url.split_once("://").map_or(url, |(_, rest)| rest);
    if after_scheme.contains('/') {
        url.to_string()
    } else {
        format!("{url}/v1")
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ListedTrack {
    pub number: Option<u32>,
    pub title: String,
    pub artist: String,
    /// The length printed on the case.
    pub seconds: Option<f64>,
}

/// What the model read from the photos.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Listing {
    pub album: String,
    pub album_artist: String,
    pub year: Option<u32>,
    pub genre: String,
    pub disc_number: Option<u32>,
    pub disc_total: Option<u32>,
    pub tracks: Vec<ListedTrack>,
}

struct Model {
    id: String,
    /// Whether the server says it accepts images.
    sees: Option<bool>,
}

pub fn list_models(endpoint: &Endpoint) -> Result<Vec<String>> {
    let mut ids: Vec<String> = fetch_models(endpoint)?.into_iter().map(|m| m.id).collect();
    ids.sort();
    ids.dedup();
    Ok(ids)
}

fn fetch_models(endpoint: &Endpoint) -> Result<Vec<Model>> {
    let reply = request(endpoint, "models", LIST_TIMEOUT, None)?;
    let entries = reply["data"]
        .as_array()
        .or_else(|| reply["models"].as_array())
        .or_else(|| reply.as_array());
    Ok(entries
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let id = m.as_str().or(m["id"].as_str()).or(m["name"].as_str())?;
            Some(Model {
                id: id.strip_prefix("models/").unwrap_or(id).to_string(),
                sees: accepts_images(m),
            })
        })
        .collect())
}

fn accepts_images(model: &Value) -> Option<bool> {
    let lists = [
        &model["input_modalities"],
        &model["architecture"]["input_modalities"],
    ];
    lists
        .into_iter()
        .find_map(Value::as_array)
        .map(|l| l.iter().any(|v| v.as_str() == Some("image")))
}

fn pick_local(models: &[Model]) -> Result<String> {
    if let [only] = models {
        return Ok(only.id.clone());
    }
    if let Some(model) = models.iter().find(|m| m.sees == Some(true)) {
        return Ok(model.id.clone());
    }
    let named = VISION_NAMES.iter().find_map(|hint| {
        models
            .iter()
            .filter(|m| m.sees != Some(false))
            .find(|m| m.id.to_lowercase().contains(hint))
    });
    match named {
        Some(model) => Ok(model.id.clone()),
        None if models.is_empty() => Err(Error::other(
            "The AI server has no models. Download one that reads images, e.g. `ollama pull qwen2.5vl`",
        )),
        None => Err(Error::other(
            "Choose a model that can read images in Settings; none on the server is recognised as one",
        )),
    }
}

/// The newest `gemini-N-flash` a cloud service offers.
fn newest_flash(models: &[Model]) -> Option<String> {
    models
        .iter()
        .filter_map(|m| {
            let version: f32 =
                m.id.strip_prefix("gemini-")?
                    .strip_suffix("-flash")?
                    .parse()
                    .ok()?;
            Some((version, &m.id))
        })
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, id)| id.clone())
}

fn resolve_model(endpoint: &Endpoint) -> Result<String> {
    if !endpoint.model.is_empty() {
        return Ok(endpoint.model.clone());
    }
    match endpoint.provider {
        AiProvider::Local => pick_local(&fetch_models(endpoint)?),
        AiProvider::Gemini | AiProvider::Puter => Ok(fetch_models(endpoint)
            .ok()
            .and_then(|m| newest_flash(&m))
            .unwrap_or_else(|| FALLBACK_CLOUD_MODEL.into())),
    }
}

fn clock(seconds: f64) -> String {
    let total = seconds.round() as u64;
    format!("{}:{:02}", total / 60, total % 60)
}

fn prompt(disc: &[(u8, f64)]) -> String {
    let lengths: Vec<String> = disc.iter().map(|&(_, s)| clock(s)).collect();
    format!(
        "These are photos of an audio CD, its case or its booklet. Read the track list printed on them.\n\
         The disc in the drive has {count} audio tracks, lasting {lengths} in order.\n\
         Reply with only a JSON object in this form:\n\
         {{\"album\": \"\", \"albumArtist\": \"\", \"year\": null, \"genre\": \"\", \
         \"discNumber\": null, \"discTotal\": null, \
         \"tracks\": [{{\"number\": 1, \"title\": \"\", \"artist\": \"\", \"length\": \"\"}}]}}\n\
         Rules:\n\
         - Copy titles and names as printed, with normal capitalisation where they are printed in all capitals.\n\
         - \"artist\" is only for tracks credited to someone other than the album artist (compilations, guests).\n\
         - For a compilation, albumArtist is \"Various Artists\".\n\
         - \"year\" is the release year, often in small print next to ℗ or ©.\n\
         - If the photos list several discs, include only the disc that matches the count and lengths above.\n\
         - Leave anything that is not visible as \"\" or null. Never guess or invent titles.",
        count = disc.len(),
        lengths = lengths.join(", "),
    )
}

/// Sends the photos (as `data:image/...;base64,` URLs) and returns the track list and the
/// model that read it. `disc` holds the audio track numbers and their lengths in seconds.
pub fn read_photos(
    endpoint: &Endpoint,
    images: &[String],
    disc: &[(u8, f64)],
) -> Result<(Listing, String)> {
    if images.is_empty() {
        return Err(Error::other("Add a photo first"));
    }
    if images.len() > MAX_PHOTOS {
        return Err(Error::other(format!("Use at most {MAX_PHOTOS} photos")));
    }
    if images
        .iter()
        .any(|i| !i.starts_with("data:image/") || !i.contains(";base64,"))
    {
        return Err(Error::other("Only image files can be sent"));
    }
    if images.iter().map(String::len).sum::<usize>() > MAX_PHOTO_BYTES {
        return Err(Error::other("These photos are too large"));
    }
    let model = resolve_model(endpoint)?;
    let mut content = vec![json!({"type": "text", "text": prompt(disc)})];
    content.extend(
        images
            .iter()
            .map(|url| json!({"type": "image_url", "image_url": {"url": url}})),
    );
    let mut body = json!({
        "model": model,
        "messages": [{"role": "user", "content": content}],
    });
    let mut timeout = CLOUD_READ_TIMEOUT;
    if endpoint.provider == AiProvider::Local {
        body["temperature"] = 0.into();
        timeout = LOCAL_READ_TIMEOUT;
    }
    let reply = request(
        endpoint,
        "chat/completions",
        timeout,
        Some(body.to_string().into_bytes()),
    )?;
    let choice = &reply["choices"][0];
    let text = match &choice["message"]["content"] {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect(),
        _ => String::new(),
    };
    match parse_listing(&text) {
        Some(listing) if !listing.tracks.is_empty() => Ok((listing, model)),
        _ if choice["finish_reason"] == "length" => Err(Error::other(
            "The answer was cut off. Use fewer photos or a server with a larger context",
        )),
        _ => Err(Error::other(
            "No track list was found in the photo. Try a sharp, straight photo of the back of the case",
        )),
    }
}

fn request(
    endpoint: &Endpoint,
    path: &str,
    timeout: Duration,
    body: Option<Vec<u8>>,
) -> Result<Value> {
    let name = endpoint.name();
    let url = format!("{}/{path}", endpoint.url);
    let agent = http::agent(&url, timeout);
    let bearer = format!("Bearer {}", endpoint.key);
    let sent = match &body {
        Some(body) => {
            let mut request = agent.post(&url).header("content-type", "application/json");
            if !endpoint.key.is_empty() {
                request = request.header("authorization", &bearer);
            }
            request.send(&body[..])
        }
        None => {
            let mut request = agent.get(&url);
            if !endpoint.key.is_empty() {
                request = request.header("authorization", &bearer);
            }
            request.call()
        }
    };
    let mut response = sent.map_err(|e| {
        Error::Network(match e {
            ureq::Error::Timeout(_) => {
                format!("{name} took too long to answer. Try a smaller model or fewer photos")
            }
            e if endpoint.provider == AiProvider::Local => format!(
                "No AI server answers at {}. Start Ollama, LM Studio or llama.cpp, \
                 or change the address in Settings ({e})",
                endpoint.url
            ),
            e => format!("Could not reach {name} (is the network connected?): {e}"),
        })
    })?;
    let status = response.status().as_u16();
    let data = response
        .body_mut()
        .with_config()
        .limit(MAX_REPLY)
        .read_to_vec()
        .map_err(|e| Error::Network(format!("{name}'s reply was lost: {e}")))?;
    let reply: Option<Value> = serde_json::from_slice(&data).ok();
    // Some services wrap errors in a list.
    let reply = reply.map(|v| match v {
        Value::Array(mut items) if items.len() == 1 && items[0]["error"].is_object() => {
            items.remove(0)
        }
        v => v,
    });
    let failed = reply
        .as_ref()
        .is_some_and(|r| !r["error"].is_null() && r["choices"].is_null() && r["data"].is_null());
    match reply {
        Some(reply) if (200..300).contains(&status) && !failed => Ok(reply),
        reply => Err(Error::Network(describe(
            name,
            status,
            reply.as_ref(),
            &data,
        ))),
    }
}

fn describe(name: &str, status: u16, reply: Option<&Value>, data: &[u8]) -> String {
    let detail = reply
        .and_then(|r| {
            r["error"]["message"]
                .as_str()
                .or(r["error"].as_str())
                .or(r["message"].as_str())
        })
        .map(str::to_string)
        .unwrap_or_else(|| {
            let text = String::from_utf8_lossy(data);
            if text.trim_start().starts_with('<') {
                "it sent a web page; check the address".into()
            } else {
                text.trim().chars().take(200).collect()
            }
        });
    let mut message = match status {
        401 | 403 => format!("{name} refused the key: {detail}"),
        404 => format!("{name} does not know this model or address: {detail}"),
        429 => format!("{name} is limiting requests, try again later: {detail}"),
        200..=299 => format!("{name}: {detail}"),
        _ => format!("{name} answered with error {status}: {detail}"),
    };
    let lower = detail.to_lowercase();
    if ["image", "vision", "multimodal", "mmproj"]
        .iter()
        .any(|w| lower.contains(w))
    {
        message.push_str(". Choose a model that can read images");
    }
    message
}

fn without_thinking(text: &str) -> String {
    let mut rest = text;
    let mut kept = String::new();
    while let Some(start) = rest.find("<think>") {
        kept.push_str(&rest[..start]);
        match rest[start..].find("</think>") {
            Some(end) => rest = &rest[start + end + "</think>".len()..],
            None => return kept,
        }
    }
    // Some chat templates open the thinking block before the reply starts.
    let rest = rest.rsplit("</think>").next().unwrap_or(rest);
    kept.push_str(rest);
    kept
}

/// Finds the JSON in a reply, which may come with prose or code fences around it.
pub fn parse_listing(reply: &str) -> Option<Listing> {
    let text = without_thinking(reply);
    let mut best: Option<Listing> = None;
    for (start, _) in text.match_indices(['{', '[']) {
        let Some(Ok(value)) = serde_json::Deserializer::from_str(&text[start..])
            .into_iter::<Value>()
            .next()
        else {
            continue;
        };
        let Some(listing) = to_listing(&value) else {
            continue;
        };
        if best
            .as_ref()
            .is_none_or(|b| listing.tracks.len() > b.tracks.len())
        {
            best = Some(listing);
        }
    }
    best
}

fn field<'a>(value: &'a Value, names: &[&str]) -> &'a Value {
    names
        .iter()
        .map(|n| &value[*n])
        .find(|v| !v.is_null())
        .unwrap_or(&Value::Null)
}

fn string(value: &Value) -> String {
    let text = match value {
        Value::String(s) => s.split_whitespace().collect::<Vec<_>>().join(" "),
        Value::Number(n) => n.to_string(),
        Value::Array(items) => items
            .iter()
            .map(string)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(", "),
        _ => String::new(),
    };
    let placeholder = ["null", "unknown", "n/a", "-"]
        .iter()
        .any(|p| text.eq_ignore_ascii_case(p));
    if placeholder { String::new() } else { text }
}

fn number(value: &Value) -> Option<u32> {
    string(value)
        .split(|c: char| !c.is_ascii_digit())
        .find(|p| !p.is_empty())?
        .parse()
        .ok()
        .filter(|&n| n > 0)
}

fn year(value: &Value) -> Option<u32> {
    string(value)
        .split(|c: char| !c.is_ascii_digit())
        .filter(|p| p.len() == 4)
        .find_map(|p| p.parse().ok())
        .filter(|y| (1000..3000).contains(y))
}

/// "3:45" or "1:02:03".
fn duration(value: &Value) -> Option<f64> {
    let text = string(value);
    let parts: Vec<&str> = text.split(':').collect();
    if !(2..=3).contains(&parts.len()) {
        return None;
    }
    parts.iter().try_fold(0.0, |total, p| {
        Some(total * 60.0 + p.trim().parse::<f64>().ok()?)
    })
}

fn to_track(value: &Value) -> Option<ListedTrack> {
    if !value.is_object() {
        return None;
    }
    let track = ListedTrack {
        number: number(field(value, &["number", "track", "no"])),
        title: string(field(value, &["title", "name"])),
        artist: string(field(value, &["artist", "artists", "performer"])),
        seconds: duration(field(value, &["length", "duration", "time"])),
    };
    (!track.title.is_empty() || track.number.is_some()).then_some(track)
}

fn to_listing(value: &Value) -> Option<Listing> {
    let tracks_of = |items: &[Value]| items.iter().filter_map(to_track).collect::<Vec<_>>();
    if let Value::Array(items) = value {
        let tracks = tracks_of(items);
        return (!tracks.is_empty() && tracks.iter().all(|t| !t.title.is_empty())).then(|| {
            Listing {
                tracks,
                ..Listing::default()
            }
        });
    }
    let tracks = field(value, &["tracks", "trackList", "tracklist"]).as_array();
    if tracks.is_none() && !value["album"].is_string() {
        return None;
    }
    Some(Listing {
        album: string(field(value, &["album", "title"])),
        album_artist: string(field(value, &["albumArtist", "album_artist", "artist"])),
        year: year(field(value, &["year", "date", "released"])),
        genre: string(&value["genre"]),
        disc_number: number(field(value, &["discNumber", "disc_number", "disc"])),
        disc_total: number(field(value, &["discTotal", "disc_total", "discs"])),
        tracks: tracks.map(|t| tracks_of(t)).unwrap_or_default(),
    })
}

/// Text printed in all capitals, made readable. Single-word names such as ABBA are kept.
fn tidy(text: &str, is_name: bool) -> String {
    let shouting = text.chars().any(char::is_alphabetic) && !text.chars().any(char::is_lowercase);
    if shouting && (!is_name || text.contains(' ')) {
        title_case(text)
    } else {
        text.to_string()
    }
}

/// Matches listed tracks to the disc's tracks: by number when the numbers fit, else in order.
fn assign<'a>(tracks: &'a [ListedTrack], disc: &[(u8, f64)]) -> Vec<Option<&'a ListedTrack>> {
    let by_number = |n: u8| tracks.iter().find(|t| t.number == Some(u32::from(n)));
    let hits = disc.iter().filter(|(n, _)| by_number(*n).is_some()).count();
    if hits == disc.len().min(tracks.len()) {
        disc.iter().map(|&(n, _)| by_number(n)).collect()
    } else {
        (0..disc.len()).map(|i| tracks.get(i)).collect()
    }
}

fn join_numbers(numbers: &[u8]) -> String {
    numbers
        .iter()
        .map(u8::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

fn album_artist(name: &str) -> String {
    let name = tidy(name, true);
    match fold(&name).as_str() {
        "variousartists" | "various" | "va" => VARIOUS_ARTISTS.into(),
        _ => name,
    }
}

/// An album title without edition notes such as "(Remastered)".
fn base_title(title: &str) -> String {
    let end = title.find(['(', '[']).unwrap_or(title.len());
    let base = fold(&title[..end]);
    if base.is_empty() { fold(title) } else { base }
}

/// Whether the photos show another release than the one the current details came from.
pub fn shows_other_release(listing: &Listing, current: &AlbumMetadata) -> bool {
    if current.album.is_empty() || current.album == UNKNOWN_ALBUM {
        return false;
    }
    let album = base_title(&listing.album);
    if !album.is_empty() && album != base_title(&current.album) {
        return true;
    }
    let read = fold(&album_artist(&listing.album_artist));
    let known = fold(&current.album_artist);
    current.album_artist != UNKNOWN_ARTIST
        && !read.is_empty()
        && !known.is_empty()
        && !read.contains(&known)
        && !known.contains(&read)
}

/// Merges what was read into the disc's details. Only found values replace existing ones,
/// unless the photos show another release. Returns notes the user should check.
pub fn apply(
    listing: &Listing,
    current: &AlbumMetadata,
    disc: &[(u8, f64)],
    settings: &Settings,
) -> (AlbumMetadata, Vec<String>) {
    let mut result = current.clone();
    let numbers: Vec<u8> = disc.iter().map(|&(n, _)| n).collect();
    result.align_tracks(&numbers);
    let mut notes = Vec::new();

    let album = tidy(&listing.album, false);
    let album_artist = album_artist(&listing.album_artist);
    let album_changed = !album.is_empty() && fold(&album) != fold(&current.album);
    let artist_changed =
        !album_artist.is_empty() && fold(&album_artist) != fold(&current.album_artist);
    let other_release = shows_other_release(listing, current);
    if !album.is_empty() {
        result.album = album;
    }
    if !album_artist.is_empty() {
        result.compilation = album_artist == VARIOUS_ARTISTS;
        result.album_artist = album_artist;
    }
    if album_changed || other_release {
        // The old release no longer describes this disc.
        result.musicbrainz_release.clear();
        result.musicbrainz_release_group.clear();
        result.discogs_release = None;
        result.rejoice = None;
        result.label.clear();
        result.catalog.clear();
        result.country.clear();
    }
    if other_release {
        result.year = None;
        result.genre.clear();
        result.barcode.clear();
        result.format.clear();
        result.disc_number = 1;
        result.disc_total = 1;
    }
    if listing.year.is_some() {
        result.year = listing.year;
    }
    if !listing.genre.is_empty() {
        result.genre = tidy(&listing.genre, false);
    }
    if let Some(n) = listing.disc_number {
        result.disc_number = n;
    }
    if let Some(total) = listing.disc_total {
        result.disc_total = total;
    }
    result.disc_total = result.disc_total.max(result.disc_number);

    let assigned = assign(&listing.tracks, disc);
    let mut untitled = Vec::new();
    let mut wrong_length = Vec::new();
    for ((track, found), &(number, seconds)) in result.tracks.iter_mut().zip(&assigned).zip(disc) {
        let title = found.map(|t| tidy(&t.title, false)).unwrap_or_default();
        if title.is_empty() {
            untitled.push(number);
        } else {
            if album_changed || fold(&title) != fold(&track.title) {
                track.musicbrainz_recording.clear();
            }
            track.title = title;
        }
        let artist = found.map(|t| tidy(&t.artist, true)).unwrap_or_default();
        if !artist.is_empty() {
            track.artist = artist;
        } else if (album_changed || artist_changed || track.artist == UNKNOWN_ARTIST)
            && !result.compilation
        {
            track.artist.clone_from(&result.album_artist);
        }
        if let Some(listed) = found.and_then(|t| t.seconds)
            && (listed - seconds).abs() > 10.0
        {
            wrong_length.push(number);
        }
    }

    if listing.tracks.len() != disc.len() {
        notes.push(format!(
            "The photo lists {} tracks; this disc has {}. Check that they line up.",
            listing.tracks.len(),
            disc.len()
        ));
    }
    if !untitled.is_empty() {
        notes.push(format!(
            "No title was read for track {}.",
            join_numbers(&untitled)
        ));
    }
    if wrong_length.len() > 1 {
        notes.push(format!(
            "The printed lengths don't match tracks {}. Check that the photo is of this disc.",
            join_numbers(&wrong_length)
        ));
    }
    result.apply_cleanup(settings.fix_capitalization, settings.feat_style);
    (result, notes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn models(ids: &[(&str, Option<bool>)]) -> Vec<Model> {
        ids.iter()
            .map(|&(id, sees)| Model {
                id: id.into(),
                sees,
            })
            .collect()
    }

    #[test]
    fn picks_a_model_that_can_read_images() {
        let named = models(&[
            ("qwen3-coder", None),
            ("qwen3.6-35b", None),
            ("llava", None),
        ]);
        assert_eq!(pick_local(&named).unwrap(), "llava");
        let flagged = models(&[("llava", None), ("custom", Some(true))]);
        assert_eq!(pick_local(&flagged).unwrap(), "custom");
        assert!(pick_local(&models(&[("glm", None), ("coder", None)])).is_err());
        let cloud = models(&[
            ("gemini-2.5-flash", None),
            ("gemini-3.8-flash", None),
            ("gemini-3.8-flash-lite", None),
        ]);
        assert_eq!(newest_flash(&cloud).as_deref(), Some("gemini-3.8-flash"));
    }

    #[test]
    fn matches_tracks_by_number_or_by_position() {
        let listed = |numbers: &[u32]| -> Vec<ListedTrack> {
            numbers
                .iter()
                .map(|&n| ListedTrack {
                    number: Some(n),
                    title: format!("T{n}"),
                    ..ListedTrack::default()
                })
                .collect()
        };
        let disc = [(1, 100.0), (2, 100.0)];
        let titles = |tracks: &[ListedTrack]| -> Vec<String> {
            assign(tracks, &disc)
                .iter()
                .map(|t| t.map_or_else(String::new, |t| t.title.clone()))
                .collect()
        };
        assert_eq!(titles(&listed(&[2, 1])), ["T1", "T2"]);
        // The second disc of a set, numbered on from the first.
        assert_eq!(titles(&listed(&[13, 14])), ["T13", "T14"]);
        assert_eq!(titles(&listed(&[1])), ["T1", ""]);
    }

    #[test]
    fn reads_replies_that_are_not_quite_as_asked() {
        let listing = parse_listing(
            r#"Sure! [{"track":"1.","name":"Intro","duration":"1:02"},{"track":2,"name":"Song"}]"#,
        )
        .unwrap();
        assert_eq!(listing.tracks[0].number, Some(1));
        assert_eq!(listing.tracks[0].seconds, Some(62.0));
        assert_eq!(listing.tracks[1].title, "Song");
        assert!(parse_listing("No JSON here").is_none());
        assert!(parse_listing(r#"{"error": "nothing"}"#).is_none());
    }
}

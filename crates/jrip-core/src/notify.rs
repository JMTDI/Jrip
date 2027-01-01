//! Push notifications through [ntfy](https://ntfy.sh), the public server or a self-hosted one.

use std::time::Duration;

use serde::Serialize;

use crate::error::{Error, Result};
use crate::metadata::http;
use crate::rip::{TrackReport, TrackStatus};
use crate::settings::Settings;

pub const DEFAULT_SERVER: &str = "https://ntfy.sh";
const TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, PartialEq)]
pub struct Notification {
    pub title: String,
    pub message: String,
    /// Something needs attention: a failed rip or tracks to check.
    pub urgent: bool,
    /// An ntfy emoji short code.
    tag: &'static str,
}

impl Notification {
    fn new(title: impl Into<String>, message: impl Into<String>, tag: &'static str) -> Self {
        Notification {
            title: title.into(),
            message: message.into(),
            urgent: false,
            tag,
        }
    }

    fn urgent(mut self, urgent: bool) -> Self {
        self.urgent = urgent;
        if urgent {
            self.tag = "warning";
        }
        self
    }

    pub fn music_done(
        album: &str,
        artist: &str,
        tracks: &[TrackReport],
        warnings: &[String],
    ) -> Self {
        let count = |status| tracks.iter().filter(|t| t.status == status).count();
        let check: Vec<u8> = tracks
            .iter()
            .filter(|t| t.status == TrackStatus::Check)
            .map(|t| t.track)
            .collect();
        let verified = count(TrackStatus::Verified);
        let mut message = format!("{artist} · {}", plural(tracks.len(), "track"));
        if check.is_empty() {
            if verified == tracks.len() {
                message.push_str(", all verified.");
            } else {
                let consistent = count(TrackStatus::Consistent);
                message.push_str(&format!(": {verified} verified, {consistent} consistent."));
            }
        } else {
            message.push_str(&format!(". Check {}.", track_list(&check)));
        }
        if let Some(first) = warnings.first() {
            message.push_str(&format!("\n{first}"));
        }
        Notification::new(format!("Ripped: {album}"), message, "cd").urgent(!check.is_empty())
    }

    pub fn failed(title: &str, message: &str) -> Self {
        Notification::new(format!("Rip failed: {title}"), message, "x").urgent(true)
    }

    pub fn book_disc_done(title: &str, disc: u32, next_disc: Option<u32>, problems: &[u8]) -> Self {
        let mut message = match next_disc {
            Some(next) => format!("Insert disc {next}."),
            None => "All discs are ripped. Export the book in Jrip.".into(),
        };
        if !problems.is_empty() {
            message.push_str(&format!(" Check {}.", track_list(problems)));
        }
        Notification::new(format!("{title}: disc {disc} done"), message, "books")
            .urgent(!problems.is_empty())
    }

    pub fn export_done(title: &str, warnings: &[String]) -> Self {
        let message = warnings
            .first()
            .cloned()
            .unwrap_or_else(|| "The audiobook has been exported.".into());
        Notification::new(
            format!("Audiobook ready: {title}"),
            message,
            "white_check_mark",
        )
    }

    pub fn export_failed(title: &str, message: &str) -> Self {
        Notification::new(format!("Export failed: {title}"), message, "x").urgent(true)
    }

    pub fn test() -> Self {
        Notification::new(
            "Jrip test",
            "Notifications work. Jrip will tell you when a disc is done.",
            "cd",
        )
    }
}

fn plural(count: usize, word: &str) -> String {
    format!("{count} {word}{}", if count == 1 { "" } else { "s" })
}

fn track_list(tracks: &[u8]) -> String {
    let names: Vec<String> = tracks.iter().map(u8::to_string).collect();
    match names.split_last() {
        Some((last, [])) => format!("track {last}"),
        Some((last, rest)) => format!("tracks {} and {last}", rest.join(", ")),
        None => String::new(),
    }
}

/// Whether a topic name is one ntfy accepts.
pub fn valid_topic(topic: &str) -> bool {
    (1..=64).contains(&topic.len())
        && topic
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

pub fn ntfy_enabled(settings: &Settings) -> bool {
    !settings.ntfy_topic.trim().is_empty()
}

#[derive(Serialize)]
struct Publish<'a> {
    topic: &'a str,
    title: &'a str,
    message: &'a str,
    priority: u8,
    tags: [&'a str; 1],
}

/// Publishes to the configured topic.
pub fn send_ntfy(settings: &Settings, notification: &Notification) -> Result<()> {
    let topic = settings.ntfy_topic.trim();
    if !valid_topic(topic) {
        return Err(Error::other(
            "Set an ntfy topic made of letters, numbers, - and _ first",
        ));
    }
    let server = match settings.ntfy_server.trim().trim_end_matches('/') {
        "" => DEFAULT_SERVER,
        server => server,
    };
    let body = serde_json::to_vec(&Publish {
        topic,
        title: &notification.title,
        message: &notification.message,
        priority: if notification.urgent { 4 } else { 3 },
        tags: [notification.tag],
    })
    .map_err(|e| Error::other(e.to_string()))?;
    let mut request = http::agent(server, TIMEOUT)
        .post(server)
        .header("content-type", "application/json");
    let token = settings.ntfy_token.trim();
    if !token.is_empty() {
        request = request.header("authorization", format!("Bearer {token}"));
    }
    let mut response = request
        .send(&body[..])
        .map_err(|e| Error::Network(format!("Could not reach the ntfy server {server}: {e}")))?;
    let status = response.status().as_u16();
    if (200..300).contains(&status) {
        return Ok(());
    }
    let reply = response
        .body_mut()
        .with_config()
        .limit(64 * 1024)
        .read_to_vec()
        .ok()
        .and_then(|body| serde_json::from_slice::<serde_json::Value>(&body).ok())
        .unwrap_or_default();
    let detail = reply["error"]
        .as_str()
        .map_or_else(|| format!("error {status}"), str::to_string);
    Err(Error::Network(format!(
        "ntfy refused the message: {detail}"
    )))
}

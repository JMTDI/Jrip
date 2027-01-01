//! Cover Art Archive.

use std::time::Duration;

use super::http::{Client, Service, encode};
use crate::error::Result;
use crate::tag::Cover;

const SERVICE: Service = Service {
    name: "Cover Art Archive",
    spacing: Duration::from_millis(250),
};

/// The front cover of a release, else of its release group.
pub fn front(client: &Client, base: &str, release: &str, group: &str) -> Result<Option<Cover>> {
    for (kind, id) in [("release", release), ("release-group", group)] {
        if id.is_empty() {
            continue;
        }
        if let Some(cover) = download(client, &front_url(base, kind, id))? {
            return Ok(Some(cover));
        }
    }
    Ok(None)
}

/// Where the front cover of a release or release group is.
pub fn front_url(base: &str, kind: &str, id: &str) -> String {
    format!("{base}/{kind}/{}/front-1200", encode(id))
}

pub fn download(client: &Client, url: &str) -> Result<Option<Cover>> {
    Ok(client.get(SERVICE, url, &[])?.and_then(Cover::from_bytes))
}

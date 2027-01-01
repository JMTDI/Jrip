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
        let url = format!("{base}/{kind}/{}/front-1200", encode(id));
        if let Some(data) = client.get(SERVICE, &url, &[])? {
            return Ok(Cover::from_bytes(data));
        }
    }
    Ok(None)
}

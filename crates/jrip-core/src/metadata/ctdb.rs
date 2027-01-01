//! CUETools DB lookups. Jrip only reads; it never uploads anything.

use std::sync::Arc;
use std::time::Duration;

use super::http::{Client, Service};
use crate::disc::{Toc, discid};
use crate::error::Result;
use crate::rip::verify::{DbEntry, VerificationDb, parse_ctdb_response};

const SERVICE: Service = Service {
    name: "CUETools DB",
    spacing: Duration::from_millis(1000),
};

pub struct Ctdb {
    client: Arc<Client>,
    base: String,
}

impl Ctdb {
    pub fn new(client: Arc<Client>, base: impl Into<String>) -> Self {
        Ctdb {
            client,
            base: base.into(),
        }
    }
}

impl VerificationDb for Ctdb {
    fn name(&self) -> &str {
        SERVICE.name
    }

    fn lookup(&self, toc: &Toc) -> Result<Vec<DbEntry>> {
        let url = format!(
            "{}/lookup2.php?version=3&ctdb=1&fuzzy=1&metadata=none&toc={}",
            self.base,
            discid::ctdb_toc(toc)
        );
        match self.client.get(SERVICE, &url, &[])? {
            Some(body) => parse_ctdb_response(&String::from_utf8_lossy(&body)),
            None => Ok(Vec::new()),
        }
    }
}

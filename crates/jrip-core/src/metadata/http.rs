//! HTTP with per-service spacing between requests and readable errors.

use std::collections::HashMap;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use serde::de::DeserializeOwned;
use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

use crate::error::{Error, Result};

pub const USER_AGENT: &str = concat!(
    "Jrip/",
    env!("CARGO_PKG_VERSION"),
    " ( https://github.com/JMTDI/Jrip )"
);
const MAX_BODY: u64 = 20 * 1024 * 1024;
const MAX_RETRY_WAIT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy)]
pub struct Service {
    pub name: &'static str,
    /// Minimum time between requests.
    pub spacing: Duration,
}

pub struct Client {
    agent: Agent,
    next: Mutex<HashMap<&'static str, Instant>>,
}

/// An agent using the system's certificates. Requests to this computer never go through a proxy.
pub(crate) fn agent(url: &str, timeout: Duration) -> Agent {
    let tls = TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    let mut config = Agent::config_builder()
        .tls_config(tls)
        .http_status_as_error(false)
        .user_agent(USER_AGENT)
        .timeout_global(Some(timeout));
    if is_loopback(url) {
        config = config.proxy(None);
    }
    config.build().into()
}

fn is_loopback(url: &str) -> bool {
    let host = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = host.split(['/', '?']).next().unwrap_or_default();
    let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
    let host = match host.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or_default(),
        None => host.split(':').next().unwrap_or_default(),
    };
    host.eq_ignore_ascii_case("localhost") || host == "::1" || host.starts_with("127.")
}

impl Default for Client {
    fn default() -> Self {
        Self::new()
    }
}

impl Client {
    pub fn new() -> Self {
        Client {
            agent: agent("https://", Duration::from_secs(25)),
            next: Mutex::new(HashMap::new()),
        }
    }

    /// Reserves the next request slot for a service and waits for it.
    fn wait_turn(&self, service: Service) {
        let at = {
            let mut next = self.next.lock().unwrap_or_else(|e| e.into_inner());
            let now = Instant::now();
            let at = next.get(service.name).copied().map_or(now, |t| t.max(now));
            next.insert(service.name, at + service.spacing);
            at
        };
        thread::sleep(at.saturating_duration_since(Instant::now()));
    }

    /// Fetches a URL; `None` means the item does not exist (404).
    pub fn get(
        &self,
        service: Service,
        url: &str,
        headers: &[(&str, &str)],
    ) -> Result<Option<Vec<u8>>> {
        let name = service.name;
        let mut retried = false;
        loop {
            self.wait_turn(service);
            let mut request = self.agent.get(url);
            for (key, value) in headers {
                request = request.header(*key, *value);
            }
            let mut response = request.call().map_err(|e| network(name, &e))?;
            let status = response.status().as_u16();
            let header = |key: &str| {
                response
                    .headers()
                    .get(key)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default()
                    .to_string()
            };
            let retry_after = header("retry-after");
            let html = header("content-type").starts_with("text/html");
            match status {
                200..=299 if html => {
                    return Err(Error::Network(format!(
                        "{name} sent a web page instead of data; a network filter may be blocking it"
                    )));
                }
                200..=299 => {
                    return response
                        .body_mut()
                        .with_config()
                        .limit(MAX_BODY)
                        .read_to_vec()
                        .map(Some)
                        .map_err(|e| network(name, &e));
                }
                404 => return Ok(None),
                429 | 503 if !retried => {
                    retried = true;
                    let wait = retry_after
                        .parse()
                        .map_or(Duration::from_secs(2), Duration::from_secs);
                    thread::sleep(wait.min(MAX_RETRY_WAIT));
                }
                401 | 403 => {
                    return Err(Error::Network(format!(
                        "{name} refused the request ({status}); a network filter may be blocking it"
                    )));
                }
                _ => {
                    return Err(Error::Network(format!(
                        "{name} answered with error {status}"
                    )));
                }
            }
        }
    }

    pub fn get_json<T: DeserializeOwned>(
        &self,
        service: Service,
        url: &str,
        headers: &[(&str, &str)],
    ) -> Result<Option<T>> {
        let Some(body) = self.get(service, url, headers)? else {
            return Ok(None);
        };
        serde_json::from_slice(&body)
            .map(Some)
            .map_err(|e| Error::Network(format!("{} sent an unreadable reply: {e}", service.name)))
    }
}

fn network(name: &str, error: &ureq::Error) -> Error {
    Error::Network(format!(
        "Could not reach {name} (is the network connected?): {error}"
    ))
}

/// Percent-encodes a query string value.
pub fn encode(value: &str) -> String {
    value
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

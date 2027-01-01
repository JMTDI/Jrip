//! Metadata services against a local HTTP server.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use jrip_core::disc::mock::MockDisc;
use jrip_core::disc::{DiscInfo, DiscReader, DriveProvider, Toc};
use jrip_core::metadata::{Endpoints, MatchSource, Metadata};
use jrip_core::rip::verify::VerificationDb;
use jrip_core::settings::Settings;

#[derive(Clone)]
struct Request {
    path: String,
    headers: Vec<String>,
    at: Instant,
}

struct Reply {
    status: u16,
    content_type: &'static str,
    extra: &'static str,
    body: Vec<u8>,
}

fn reply(status: u16, content_type: &'static str, body: impl Into<Vec<u8>>) -> Reply {
    Reply {
        status,
        content_type,
        extra: "",
        body: body.into(),
    }
}

fn json(body: impl Into<Vec<u8>>) -> Reply {
    reply(200, "application/json", body)
}

struct Server {
    url: String,
    requests: Arc<Mutex<Vec<Request>>>,
}

impl Server {
    fn start(handler: impl Fn(&Request) -> Reply + Send + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let seen = requests.clone();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut first = String::new();
                reader.read_line(&mut first).unwrap();
                let mut headers = Vec::new();
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line.trim().is_empty() {
                        break;
                    }
                    headers.push(line.trim().to_ascii_lowercase());
                }
                let request = Request {
                    path: first
                        .split_whitespace()
                        .nth(1)
                        .unwrap_or_default()
                        .to_string(),
                    headers,
                    at: Instant::now(),
                };
                let r = handler(&request);
                seen.lock().unwrap().push(request);
                let head = format!(
                    "HTTP/1.1 {} X\r\nContent-Type: {}\r\nContent-Length: {}\r\n{}Connection: close\r\n\r\n",
                    r.status,
                    r.content_type,
                    r.body.len(),
                    r.extra
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&r.body);
            }
        });
        Server { url, requests }
    }

    fn metadata(&self) -> Metadata {
        Metadata::new(Endpoints {
            musicbrainz: self.url.clone(),
            coverart: self.url.clone(),
            discogs: self.url.clone(),
            ctdb: self.url.clone(),
        })
    }

    fn paths(&self) -> Vec<String> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .map(|r| r.path.clone())
            .collect()
    }
}

fn disc() -> DiscInfo {
    let disc = MockDisc::new(&[3000, 4000, 2500], 7).with_cdtext(
        "the album",
        "some band",
        &["one", "two", "three"],
    );
    let provider = jrip_core::disc::mock::MockDriveProvider::new().with_drive("d", Some(disc));
    let reader: Box<dyn DiscReader> = provider.open("d").unwrap();
    reader.info().clone()
}

fn musicbrainz_reply(id: &str) -> String {
    let track = |title: &str, extra: &str| {
        format!(
            r#"{{"title":"{title}","artist-credit":[{extra}],"recording":{{"id":"rec-{title}"}}}}"#
        )
    };
    let credit = |name: &str, join: &str| {
        format!(r#"{{"name":"{name}","joinphrase":"{join}","artist":{{"id":"a-{name}"}}}}"#)
    };
    let tracks = [
        track("First Song", &credit("Alpha", "")),
        track(
            "Second Song",
            &format!("{},{}", credit("Alpha", " feat. "), credit("Beta", "")),
        ),
        track("third song", &credit("Gamma", "")),
    ]
    .join(",");
    let exact = format!(
        r#"{{"id":"exact","title":"Big Mix","date":"2004-05-01","country":"GB","barcode":"0123",
        "artist-credit":[{{"name":"Various Artists","joinphrase":"",
            "artist":{{"id":"89ad4ac3-39f7-470e-963a-56509c546377"}}}}],
        "release-group":{{"id":"group1","first-release-date":"1999-03-02",
            "genres":[{{"name":"pop","count":2}},{{"name":"alternative rock","count":9}}]}},
        "label-info":[{{"catalog-number":"CAT-1","label":{{"name":"Label"}}}}],
        "media":[{{"position":1,"format":"DVD","tracks":[]}},
            {{"position":2,"format":"CD","discs":[{{"id":"{id}"}}],"tracks":[{tracks}]}},
            {{"position":3,"format":"CD","tracks":[]}}]}}"#
    );
    let fuzzy = format!(
        r#"{{"id":"fuzzy","title":"Big Mix (Reissue)","date":"1999-01-01",
        "artist-credit":[{{"name":"Various Artists","artist":{{"id":"x"}}}}],
        "media":[{{"position":1,"format":"CD","tracks":[{tracks}]}}]}}"#
    );
    format!(r#"{{"id":"{id}","releases":[{fuzzy},{exact}]}}"#)
}

#[test]
fn musicbrainz_match_picks_the_exact_pressing() {
    let info = disc();
    let body = musicbrainz_reply(&info.disc_id());
    let server = Server::start(move |_| json(body.clone()));
    let result = server.metadata().identify(&info, &Settings::default());

    assert!(result.errors.is_empty(), "{:?}", result.errors);
    assert_eq!(result.matches.len(), 2);
    assert_eq!(result.selected, Some(0));
    assert!(result.matches[0].exact && !result.matches[1].exact);
    let m = &result.metadata;
    assert_eq!(m.album, "Big Mix");
    assert_eq!(m.album_artist, "Various Artists");
    assert!(m.compilation);
    assert_eq!(m.year, Some(1999));
    assert_eq!(m.genre, "Alternative Rock");
    // The DVD is not counted as a disc.
    assert_eq!((m.disc_number, m.disc_total), (1, 2));
    assert_eq!(m.tracks[1].artist, "Alpha feat. Beta");
    assert_eq!(m.tracks[2].title, "third song");
    assert_eq!(m.label, "Label");

    let paths = server.paths();
    assert!(
        paths[0].starts_with(&format!("/ws/2/discid/{}?toc=1+3+", info.disc_id())),
        "{paths:?}"
    );
    let ua = server.requests.lock().unwrap()[0]
        .headers
        .iter()
        .find(|h| h.starts_with("user-agent:"))
        .cloned()
        .unwrap();
    assert!(
        ua.contains("jrip/") && ua.contains("github.com/jmtdi/jrip"),
        "{ua}"
    );
}

#[test]
fn cleanup_applies_to_matches_when_enabled() {
    let info = disc();
    let body = musicbrainz_reply(&info.disc_id());
    let server = Server::start(move |_| json(body.clone()));
    let settings = Settings {
        fix_capitalization: true,
        ..Settings::default()
    };
    let result = server.metadata().identify(&info, &settings);
    assert_eq!(result.metadata.tracks[2].title, "Third Song");
}

#[test]
fn a_blocked_service_falls_back_to_cd_text() {
    let info = disc();
    let server = Server::start(|_| reply(403, "text/html", "<html>blocked</html>"));
    let result = server.metadata().identify(&info, &Settings::default());
    assert!(result.matches.is_empty());
    assert_eq!(result.metadata.album, "The Album");
    assert_eq!(result.metadata.tracks.len(), 3);
    assert!(result.errors[0].contains("filter"), "{:?}", result.errors);
}

#[test]
fn a_web_page_instead_of_data_is_reported() {
    let server = Server::start(|_| reply(200, "text/html; charset=utf-8", "<html>login</html>"));
    let result = server.metadata().identify(&disc(), &Settings::default());
    assert!(result.errors[0].contains("web page"), "{:?}", result.errors);
}

#[test]
fn no_network_is_not_a_crash() {
    let closed = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        format!("http://{}", listener.local_addr().unwrap())
    };
    let metadata = Metadata::new(Endpoints {
        musicbrainz: closed.clone(),
        coverart: closed.clone(),
        discogs: closed.clone(),
        ctdb: closed,
    });
    let info = disc();
    let result = metadata.identify(&info, &Settings::default());
    assert!(result.errors[0].contains("network"), "{:?}", result.errors);
    assert!(metadata.verification_db().lookup(&info.toc).is_err());
}

#[test]
fn an_unknown_disc_is_not_an_error_and_disabled_services_are_not_called() {
    let server = Server::start(|_| reply(404, "application/json", "{}"));
    let metadata = server.metadata();
    let result = metadata.identify(&disc(), &Settings::default());
    assert!(result.errors.is_empty() && result.matches.is_empty());
    assert_eq!(result.selected, None);

    let offline = Settings {
        musicbrainz_enabled: false,
        ..Settings::default()
    };
    let before = server.paths().len();
    assert!(metadata.identify(&disc(), &offline).errors.is_empty());
    assert_eq!(server.paths().len(), before);
}

#[test]
fn requests_are_spaced_and_retried_when_busy() {
    let count = Arc::new(Mutex::new(0));
    let server = Server::start(move |_| {
        let mut n = count.lock().unwrap();
        *n += 1;
        if *n == 1 {
            Reply {
                extra: "Retry-After: 0\r\n",
                ..reply(503, "application/json", "{}")
            }
        } else {
            json(r#"{"releases":[]}"#)
        }
    });
    let metadata = server.metadata();
    let result = metadata.search("a", "b", &Settings::default());
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    metadata.search("c", "d", &Settings::default());
    let requests = server.requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 3);
    for pair in requests.windows(2) {
        assert!(pair[1].at - pair[0].at >= Duration::from_millis(1000));
    }
}

#[test]
fn discogs_is_used_only_with_a_token_and_no_musicbrainz_match() {
    let info = disc();
    let server = Server::start(|r| {
        if r.path.starts_with("/ws/2/") {
            reply(404, "application/json", "{}")
        } else if r.path.starts_with("/database/search") {
            json(
                r#"{"results":[{"id":5,"title":"Some Band (2) - The Album","year":"1991",
                "country":"US","catno":"X1","format":["CD","Album"]}]}"#,
            )
        } else if r.path.starts_with("/releases/5") {
            json(
                r#"{"id":5,"title":"The Album","year":1991,"genres":["Rock"],
                "artists":[{"name":"Some Band (2)"}],
                "tracklist":[{"type_":"heading","title":"Side A","position":""},
                    {"type_":"track","position":"1","title":"One"},
                    {"type_":"track","position":"2","title":"Two","artists":[{"name":"Guest"}]},
                    {"type_":"track","position":"3","title":"Three"}],
                "images":[{"type":"primary","uri":"IMAGE"}]}"#,
            )
        } else {
            reply(404, "application/json", "{}")
        }
    });
    let metadata = server.metadata();

    let without = metadata.identify(&info, &Settings::default());
    assert!(without.matches.is_empty());
    assert!(server.paths().iter().all(|p| !p.starts_with("/database")));

    let settings = Settings {
        discogs_token: "secret".into(),
        ..Settings::default()
    };
    let result = metadata.identify(&info, &settings);
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    assert_eq!(result.matches[0].source, MatchSource::Discogs);
    assert_eq!(result.metadata.album_artist, "Some Band");
    assert_eq!(result.metadata.genre, "Rock");
    assert_eq!(result.metadata.tracks[1].artist, "Guest");
    assert_eq!(result.metadata.discogs_release, Some(5));
    assert_eq!(result.matches[0].cover_url.as_deref(), Some("IMAGE"));
    let requests = server.requests.lock().unwrap();
    let search = requests
        .iter()
        .find(|r| r.path.starts_with("/database"))
        .unwrap();
    assert!(
        search
            .headers
            .contains(&"authorization: discogs token=secret".to_string())
    );
}

#[test]
fn cover_art_falls_back_to_the_release_group() {
    let png = [0x89, b'P', b'N', b'G', 13, 10, 26, 10, 1, 2, 3];
    let server = Server::start(move |r| {
        if r.path == "/release-group/group1/front-1200" {
            reply(200, "image/png", png)
        } else if r.path.starts_with("/release/") {
            reply(404, "text/plain", "")
        } else {
            json(musicbrainz_reply(&disc().disc_id()))
        }
    });
    let metadata = server.metadata();
    let result = metadata.identify(&disc(), &Settings::default());
    let cover = metadata
        .cover(&result.matches[0], &Settings::default())
        .unwrap()
        .unwrap();
    assert_eq!(cover.mime, "image/png");
    assert_eq!(
        server.paths().last().unwrap(),
        "/release-group/group1/front-1200"
    );
}

#[test]
fn ctdb_entries_are_read() {
    let toc = Toc::from_lengths(&[100, 200]);
    let server = Server::start(|r| {
        assert!(
            r.path
                .starts_with("/lookup2.php?version=3&ctdb=1&fuzzy=1&metadata=none&toc=0:100:300")
        );
        reply(
            200,
            "text/xml",
            r#"<?xml version="1.0" encoding="UTF-8"?>
<ctdb xmlns="http://db.cuetools.net/ns/mmd-1.0#">
 <entry confidence="12" crc32="1" id="5" npar="8" stride="5880" toc="0:100:300" trackcrcs="0a1b2c3d ff00ff00"/>
</ctdb>"#,
        )
    });
    let entries = server.metadata().verification_db().lookup(&toc).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].confidence, 12);
    assert_eq!(entries[0].track_crcs, vec![0x0a1b2c3d, 0xff00ff00]);
}

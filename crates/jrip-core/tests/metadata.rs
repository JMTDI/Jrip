//! Metadata services against a local HTTP server.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use jrip_core::disc::mock::MockDisc;
use jrip_core::disc::{DiscInfo, DiscReader, DriveProvider, Toc};
use jrip_core::metadata::vision;
use jrip_core::metadata::{Endpoints, MatchSource, Metadata, rejoice};
use jrip_core::model::AlbumMetadata;
use jrip_core::notify::{self, Notification};
use jrip_core::rip::verify::VerificationDb;
use jrip_core::rip::{TrackReport, TrackStatus};
use jrip_core::settings::{AiProvider, InstrumentFilter, Settings};
use serde_json::Value;

#[derive(Clone)]
struct Request {
    path: String,
    headers: Vec<String>,
    body: Vec<u8>,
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
                let length = headers
                    .iter()
                    .find_map(|h| h.strip_prefix("content-length:"))
                    .map_or(0, |l| l.trim().parse().unwrap());
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let request = Request {
                    path: first
                        .split_whitespace()
                        .nth(1)
                        .unwrap_or_default()
                        .to_string(),
                    headers,
                    body,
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
            rejoice: self.url.clone(),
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

/// For tests of the other services; the Rejoice Music tests are below.
fn without_rejoice() -> Settings {
    Settings {
        rejoice_enabled: false,
        ..Settings::default()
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
    let result = server.metadata().identify(&info, &without_rejoice());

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
        ..without_rejoice()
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
        rejoice: closed.clone(),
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
    let result = metadata.identify(&disc(), &without_rejoice());
    assert!(result.errors.is_empty() && result.matches.is_empty());
    assert_eq!(result.selected, None);

    let offline = Settings {
        musicbrainz_enabled: false,
        ..without_rejoice()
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
    let result = metadata.search("a", "b", &without_rejoice());
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    metadata.search("c", "d", &without_rejoice());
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

    let without = metadata.identify(&info, &without_rejoice());
    assert!(without.matches.is_empty());
    assert!(server.paths().iter().all(|p| !p.starts_with("/database")));

    let settings = Settings {
        discogs_token: "secret".into(),
        ..without_rejoice()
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
    let result = metadata.identify(&disc(), &without_rejoice());
    let cover = metadata
        .cover(&result.matches[0], &without_rejoice())
        .unwrap()
        .unwrap();
    assert_eq!(cover.mime, "image/png");
    assert_eq!(
        server.paths().last().unwrap(),
        "/release-group/group1/front-1200"
    );
}

const CATALOG: &str = "/meta/latest/core.json.gz";

/// One row of a made-up catalog with Rejoice Music's fields.
fn song(album: &str, order: u16, name: &str, length: &str) -> Value {
    serde_json::json!({
        "albumID": album, "order": order, "albumSongName": name, "medleyName": "",
        "duration": length, "includesInstruments": false, "includesDrums": false,
    })
}

/// The catalog, gzipped without a Content-Encoding header like the real one.
fn catalog(albums: &[(&str, &str)], mut songs: Vec<Value>) -> Reply {
    let mut albums: Vec<Value> = albums
        .iter()
        .map(|(id, name)| {
            serde_json::json!({
                "albumID": id, "albumName": name, "artistID": "choir",
                "albumReleaseDate": "2015-03-01",
            })
        })
        .collect();
    // Rows of the wrong shape must not spoil the rest.
    albums.push(serde_json::json!({ "albumID": 7 }));
    songs.push(serde_json::json!({ "albumID": "five", "order": "last" }));
    let body = serde_json::json!({
        "album": albums,
        "artist": [{ "artistID": "choir", "artistName": "The Test Choir" }],
        "albumSong": songs,
        "albumStyle": [{ "albumStyleName": "Test Hymns", "albumList": ["five"] }],
    });
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    gzip.write_all(body.to_string().as_bytes()).unwrap();
    json(gzip.finish().unwrap())
}

/// A five-track album with a medley, one instrumental and one drum track, and a
/// gap in its numbering.
fn five_songs() -> Vec<Value> {
    let mut songs = vec![
        song("five", 1, "Opening", "00:01:00"),
        song("five", 2, "Second", "00:01:30"),
        song("five", 3, "Part A", "00:02:00"),
        song("five", 3, "Part B", "00:00:00"),
        song("five", 5, "Fourth", "00:01:10"),
        song("five", 6, "Fifth", "00:00:50"),
    ];
    songs[1]["includesInstruments"] = true.into();
    songs[2]["medleyName"] = "Joyful Medley".into();
    songs[3]["medleyName"] = "Joyful Medley".into();
    songs[4]["includesDrums"] = true.into();
    songs
}

fn disc_of(seconds: &[u32]) -> DiscInfo {
    let sectors: Vec<u32> = seconds.iter().map(|s| s * 75).collect();
    let provider = jrip_core::disc::mock::MockDriveProvider::new()
        .with_drive("d", Some(MockDisc::new(&sectors, 1)));
    provider.open("d").unwrap().info().clone()
}

/// The same album as MusicBrainz has it, without this disc's ID.
fn mb_release() -> String {
    let tracks = [r#"{"title":"Track"}"#; 5].join(",");
    format!(
        r#"{{"releases":[{{"id":"mb1","title":"Morning Hymns",
        "artist-credit":[{{"name":"Test Choir","artist":{{"id":"x"}}}}],
        "media":[{{"position":1,"format":"CD","tracks":[{tracks}]}}]}}]}}"#
    )
}

const JPEG: &[u8] = &[0xff, 0xd8, 0xff, 0xe0, 1, 2, 3];

#[test]
fn rejoice_music_is_the_first_choice_when_track_lengths_match() {
    let server = Server::start(|r| match r.path.as_str() {
        CATALOG => catalog(&[("five", "Morning Hymns")], five_songs()),
        p if p.starts_with("/ws/2/discid/") => json(mb_release()),
        "/release/mb1/front-1200" => reply(200, "image/jpeg", JPEG),
        _ => reply(404, "text/plain", ""),
    });
    let metadata = server.metadata();
    // Each track is within a few seconds of the catalog's length.
    let info = disc_of(&[61, 89, 121, 70, 52]);
    let result = metadata.identify(&info, &Settings::default());

    assert!(result.errors.is_empty(), "{:?}", result.errors);
    assert_eq!(result.selected, Some(0));
    assert_eq!(result.matches.len(), 2);
    assert_eq!(result.matches[0].source, MatchSource::Rejoice);
    assert!(result.matches[0].exact);
    let m = &result.metadata;
    assert_eq!(
        (m.album.as_str(), m.album_artist.as_str()),
        ("Morning Hymns", "The Test Choir")
    );
    assert_eq!((m.year, m.genre.as_str()), (Some(2015), "Test Hymns"));
    assert_eq!((m.disc_number, m.disc_total), (1, 1));
    let titles: Vec<&str> = m.tracks.iter().map(|t| t.title.as_str()).collect();
    assert_eq!(
        titles,
        ["Opening", "Second", "Joyful Medley", "Fourth", "Fifth"]
    );
    assert!(m.tracks.iter().all(|t| t.artist == "The Test Choir"));
    assert_eq!(m.rejoice.as_ref().unwrap().album_id, "five");

    let left_out = |instruments, drums| {
        let settings = Settings {
            rejoice_instruments: instruments,
            rejoice_skip_drums: drums,
            ..Settings::default()
        };
        rejoice::skipped(m, &settings)
            .into_iter()
            .map(|s| (s.number, s.reason))
            .collect::<Vec<_>>()
    };
    assert_eq!(left_out(InstrumentFilter::Keep, false), []);
    assert_eq!(
        left_out(InstrumentFilter::Skip, true),
        [(2, "Has instruments"), (4, "Has drums")]
    );
    assert_eq!(
        left_out(InstrumentFilter::Only, false),
        [1, 3, 4, 5].map(|n| (n, "No instruments"))
    );

    // The catalog has no artwork, so the same album's comes from MusicBrainz.
    let cover = metadata
        .cover(&result.matches[0], &Settings::default())
        .unwrap()
        .unwrap();
    assert_eq!(cover.mime, "image/jpeg");

    metadata.identify(&info, &Settings::default());
    let downloads = server.paths().iter().filter(|p| *p == CATALOG).count();
    assert_eq!(downloads, 1);
}

#[test]
fn rejoice_music_can_be_searched_when_the_lengths_differ() {
    let server = Server::start(|r| match r.path.as_str() {
        CATALOG => catalog(&[("five", "Morning Hymns")], five_songs()),
        p if p.starts_with("/ws/2/release?") => json(mb_release()),
        "/release/mb1/front-1200" => reply(200, "image/jpeg", JPEG),
        _ => reply(404, "text/plain", ""),
    });
    let metadata = server.metadata();
    // The last track is 12 s longer: too different for an automatic match.
    let info = disc_of(&[61, 89, 121, 70, 62]);
    let result = metadata.identify(&info, &Settings::default());
    assert!(result.matches.is_empty() && result.errors.is_empty());

    let mut found = metadata.search("test choir", "morning", &Settings::default());
    assert_eq!(found.matches[0].source, MatchSource::Rejoice);
    assert_eq!(found.matches[0].track_count, Some(5));
    let picked = &mut found.matches[0];
    let details = metadata
        .select(picked, &info, &Settings::default())
        .unwrap();
    assert_eq!(details.tracks[4].title, "Fifth");
    // A search result has no disc lookup behind it, so search MusicBrainz by name.
    let cover = metadata.cover(picked, &Settings::default()).unwrap();
    assert!(cover.is_some());
}

#[test]
fn rejoice_music_finds_one_disc_of_a_longer_set() {
    // 94 minutes, so two discs; the lengths are all different.
    let songs: Vec<Value> = (0..16u32)
        .map(|i| {
            let s = 300 + 7 * i;
            let length = format!("00:{:02}:{:02}", s / 60, s % 60);
            song("long", i as u16 + 1, &format!("Song {}", i + 1), &length)
        })
        .collect();
    let server = Server::start(move |r| {
        if r.path == CATALOG {
            catalog(&[("long", "Complete Set")], songs.clone())
        } else {
            reply(404, "text/plain", "")
        }
    });
    let metadata = server.metadata();
    let second: Vec<u32> = (8..16).map(|i| 300 + 7 * i).collect();
    let m = metadata
        .identify(&disc_of(&second), &Settings::default())
        .metadata;
    assert_eq!((m.disc_number, m.disc_total), (2, 2));
    assert_eq!(m.tracks[0].title, "Song 9");
    assert_eq!(m.tracks[7].number, 8);

    let first: Vec<u32> = (0..8).map(|i| 300 + 7 * i).collect();
    let m = metadata
        .identify(&disc_of(&first), &Settings::default())
        .metadata;
    assert_eq!((m.disc_number, m.disc_total), (1, 2));
    assert_eq!(m.tracks[7].title, "Song 8");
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

const PHOTO: &str = "data:image/jpeg;base64,/9j/AAA=";

fn local_ai(url: &str) -> vision::Endpoint {
    vision::Endpoint::from_settings(&Settings {
        ai_local_url: url.into(),
        ..Settings::default()
    })
    .unwrap()
}

fn chat(content: &str) -> Reply {
    json(
        serde_json::json!({
            "choices": [{"message": {"role": "assistant", "content": content}, "finish_reason": "stop"}]
        })
        .to_string(),
    )
}

#[test]
fn a_photo_of_the_case_fills_in_the_track_list() {
    let server = Server::start(|r| {
        if r.path == "/v1/models" {
            json(r#"{"object":"list","data":[{"id":"qwen3-coder-30b"},{"id":"gemma-4-26b"}]}"#)
        } else {
            chat(concat!(
                "<think>The case says {\"album\": \"x\"}</think>\n```json\n",
                r#"{"album":"NOW THAT'S MUSIC","albumArtist":"various","year":"1999 remaster","tracks":["#,
                r#"{"number":1,"title":"FIRST SONG","artist":"SOME BAND","length":"0:40"},"#,
                r#"{"number":2,"title":"Second Song","artist":"Other feat. Guest"},"#,
                r#"{"number":3,"title":"Third Song","artist":"Last"},"#,
                r#"{"number":4,"title":"Hidden Song"}]}"#,
                "\n```"
            ))
        }
    });
    let info = disc();
    let tracks: Vec<(u8, f64)> = info
        .toc
        .audio_track_numbers()
        .into_iter()
        .map(|n| (n, info.toc.track_seconds(n)))
        .collect();

    let (listing, model) =
        vision::read_photos(&local_ai(&server.url), &[PHOTO.into()], &tracks).unwrap();
    assert_eq!(model, "gemma-4-26b");
    let (metadata, notes) = vision::apply(
        &listing,
        &AlbumMetadata::from_disc(&info),
        &tracks,
        &Settings::default(),
    );
    assert_eq!(metadata.album, "Now That's Music");
    assert_eq!(metadata.album_artist, "Various Artists");
    assert!(metadata.compilation);
    assert_eq!(metadata.year, Some(1999));
    assert_eq!(metadata.tracks[0].title, "First Song");
    assert_eq!(metadata.tracks[0].artist, "Some Band");
    assert_eq!(metadata.tracks[1].artist, "Other feat. Guest");
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].contains("4 tracks; this disc has 3"), "{notes:?}");

    let requests = server.requests.lock().unwrap();
    let last = requests.last().unwrap();
    assert_eq!(last.path, "/v1/chat/completions");
    let body: Value = serde_json::from_slice(&last.body).unwrap();
    let content = &body["messages"][0]["content"];
    let prompt = content[0]["text"].as_str().unwrap();
    assert!(
        prompt.contains("3 audio tracks, lasting 0:40, 0:53, 0:33"),
        "{prompt}"
    );
    assert_eq!(content[1]["image_url"]["url"], PHOTO);
}

#[test]
fn a_photo_of_another_album_drops_the_matched_details() {
    let info = disc();
    let tracks: Vec<(u8, f64)> = info
        .toc
        .audio_track_numbers()
        .into_iter()
        .map(|n| (n, info.toc.track_seconds(n)))
        .collect();
    let mut matched = AlbumMetadata::from_disc(&info);
    matched.album = "The Dark Side of the Moon".into();
    matched.album_artist = "Pink Floyd".into();
    matched.year = Some(1973);
    matched.genre = "Rock".into();
    matched.barcode = "5099902987613".into();
    matched.musicbrainz_release = "release-id".into();
    let apply = |album: &str, artist: &str| {
        let listing = vision::Listing {
            album: album.into(),
            album_artist: artist.into(),
            ..Default::default()
        };
        let other = vision::shows_other_release(&listing, &matched);
        let (metadata, _) = vision::apply(&listing, &matched, &tracks, &Settings::default());
        (other, metadata)
    };

    let (other, m) = apply("The Paper Lantern Sessions", "Marlowe & the Tides");
    assert!(other);
    assert_eq!((m.year, m.genre.as_str()), (None, ""));
    assert!(m.barcode.is_empty() && m.musicbrainz_release.is_empty());

    // The same title by someone else is another release too.
    assert!(apply("The Dark Side of the Moon", "Easy Star All-Stars").0);

    let (other, m) = apply("Dark Side Of The Moon (Remastered)", "Pink Floyd");
    assert!(!other);
    assert_eq!((m.year, m.genre.as_str()), (Some(1973), "Rock"));
}

#[test]
fn photo_reading_problems_are_explained() {
    let read = |endpoint: &vision::Endpoint| {
        vision::read_photos(endpoint, &[PHOTO.into()], &[(1, 200.0)])
            .unwrap_err()
            .to_string()
    };

    let closed = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        format!("http://{}", listener.local_addr().unwrap())
    };
    let error = read(&local_ai(&closed));
    assert!(error.contains("No AI server answers"), "{error}");

    let text_only = Server::start(|r| {
        if r.path.ends_with("/models") {
            json(r#"{"data":[{"id":"text-only"}]}"#)
        } else {
            reply(
                500,
                "application/json",
                r#"{"error":{"message":"image input is not supported"}}"#,
            )
        }
    });
    let error = read(&local_ai(&text_only.url));
    assert!(
        error.contains("image input is not supported. Choose a model that can read images"),
        "{error}"
    );

    let blind = Server::start(|r| {
        if r.path.ends_with("/models") {
            json(r#"{"data":[{"id":"llava"}]}"#)
        } else {
            chat("I can't see a track list here.")
        }
    });
    let error = read(&local_ai(&blind.url));
    assert!(error.contains("No track list"), "{error}");

    let no_key = vision::Endpoint::from_settings(&Settings {
        ai_provider: AiProvider::Gemini,
        ..Settings::default()
    });
    assert!(no_key.unwrap_err().to_string().contains("Gemini API key"));
}

#[test]
fn ntfy_messages_are_published_as_json() {
    let server = Server::start(|r| {
        if r.headers
            .contains(&"authorization: bearer tk_secret".to_string())
        {
            json("{}")
        } else {
            reply(403, "application/json", r#"{"error":"forbidden"}"#)
        }
    });
    let settings = Settings {
        ntfy_server: server.url.clone(),
        ntfy_topic: "jrip-test".into(),
        ntfy_token: "tk_secret".into(),
        ..Settings::default()
    };
    let report = |track, status| TrackReport {
        track,
        status,
        reason: String::new(),
        crc32: 0,
        confidence: None,
        skipped_sectors: 0,
        samples: 0,
    };
    let tracks = [
        report(1, TrackStatus::Verified),
        report(2, TrackStatus::Check),
        report(3, TrackStatus::Check),
    ];
    let notification = Notification::music_done("Abbey Road", "The Beatles", &tracks, &[]);
    notify::send_ntfy(&settings, &notification).unwrap();
    let body: Value = serde_json::from_slice(&server.requests.lock().unwrap()[0].body).unwrap();
    assert_eq!(body["topic"], "jrip-test");
    assert_eq!(body["title"], "Ripped: Abbey Road");
    assert_eq!(
        body["message"],
        "The Beatles · 3 tracks. Check tracks 2 and 3."
    );
    assert_eq!(body["priority"], 4);

    let anonymous = Settings {
        ntfy_token: String::new(),
        ..settings.clone()
    };
    let error = notify::send_ntfy(&anonymous, &Notification::test()).unwrap_err();
    assert!(error.to_string().contains("forbidden"), "{error}");

    let bad_topic = Settings {
        ntfy_topic: "my topic".into(),
        ..settings
    };
    assert!(bad_topic.validate().is_err());
}

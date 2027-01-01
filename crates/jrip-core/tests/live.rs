//! Real MusicBrainz, Cover Art Archive, CUETools DB, Rejoice Music and ntfy requests. Not run by
//! default: `cargo test -p jrip-core --test live -- --ignored --nocapture`

use std::collections::BTreeMap;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use jrip_core::disc::{DiscInfo, Toc, TocTrack};
use jrip_core::metadata::{MatchSource, Metadata};
use jrip_core::notify::{self, Notification};
use jrip_core::rip::verify::VerificationDb;
use jrip_core::settings::Settings;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

// The example disc from the MusicBrainz web service documentation.
fn example_disc() -> DiscInfo {
    let offsets = [
        150, 22767, 41887, 58317, 72102, 91375, 104652, 115380, 132165, 143932, 159870, 174597,
    ];
    let tracks = offsets
        .iter()
        .zip(1..)
        .map(|(offset, number)| TocTrack {
            number,
            start: offset - 150,
            audio: true,
        })
        .collect();
    DiscInfo {
        toc: Toc::new(tracks, 267_257 - 150),
        cdtext: None,
        mcn: None,
        isrcs: BTreeMap::new(),
    }
}

#[test]
#[ignore = "uses the network"]
fn looks_up_a_disc_online() {
    let info = example_disc();
    assert_eq!(info.disc_id(), "I5l9cCSFccLKFEKS.7wqSZAorPU-");
    let metadata = Metadata::default();
    let settings = Settings::default();

    let found = metadata.identify(&info, &settings);
    assert!(found.errors.is_empty(), "{:?}", found.errors);
    let chosen = &found.matches[found.selected.expect("a MusicBrainz match")];
    println!(
        "MusicBrainz: {} matches; {} - {} ({} tracks)",
        found.matches.len(),
        found.metadata.album_artist,
        found.metadata.album,
        found.metadata.tracks.len()
    );

    let cover = metadata
        .cover(chosen, &settings)
        .expect("cover art request");
    println!("Cover Art Archive: {:?} bytes", cover.map(|c| c.data.len()));

    let entries = metadata
        .verification_db()
        .lookup(&info.toc)
        .expect("CUETools DB request");
    println!("CUETools DB: {} entries", entries.len());
}

#[test]
#[ignore = "uses the network"]
fn reads_the_rejoice_catalog() {
    let settings = Settings {
        musicbrainz_enabled: false,
        ..Settings::default()
    };
    let found = Metadata::default().search("", "a", &settings);
    assert!(found.errors.is_empty(), "{:?}", found.errors);
    let first = found.matches.first().expect("an album");
    assert_eq!(first.source, MatchSource::Rejoice);
    println!(
        "Rejoice Music: {} - {} ({:?} tracks)",
        first.artist, first.title, first.track_count
    );
}

#[test]
#[ignore = "uses the network"]
fn publishes_to_ntfy() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let settings = Settings {
        ntfy_topic: format!("jrip-test-{nanos:x}"),
        ..Settings::default()
    };
    assert!(notify::ntfy_enabled(&settings));
    notify::send_ntfy(&settings, &Notification::test()).expect("ntfy publish");

    let tls = TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    let agent: ureq::Agent = ureq::Agent::config_builder().tls_config(tls).build().into();
    let url = format!(
        "{}/{}/json?poll=1&since=all",
        notify::DEFAULT_SERVER,
        settings.ntfy_topic
    );
    // ntfy.sh caches messages in batches, so the first poll may come too early.
    let mut messages = String::new();
    for _ in 0..10 {
        thread::sleep(Duration::from_secs(1));
        messages = agent
            .get(&url)
            .call()
            .expect("ntfy poll")
            .body_mut()
            .read_to_string()
            .unwrap();
        if !messages.trim().is_empty() {
            break;
        }
    }
    println!("ntfy.sh: {}", messages.trim());
    assert!(messages.contains("\"title\":\"Jrip test\""), "{messages}");
}

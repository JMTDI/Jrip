//! Real MusicBrainz, Cover Art Archive and CUETools DB requests. Not run by default:
//! `cargo test -p jrip-core --test live -- --ignored --nocapture`

use std::collections::BTreeMap;

use jrip_core::disc::{DiscInfo, Toc, TocTrack};
use jrip_core::metadata::Metadata;
use jrip_core::rip::verify::VerificationDb;
use jrip_core::settings::Settings;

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

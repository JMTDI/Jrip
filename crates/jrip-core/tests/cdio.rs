//! The real libcdio path, against a BIN/CUE image (no drive needed).
//! Set `JRIP_REQUIRE_CDIO=1` to fail instead of skipping when libcdio is missing.

use std::collections::BTreeMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use jrip_core::disc::cdio::CdioDriveProvider;
use jrip_core::disc::{DriveProvider, SECTOR_BYTES, SectorSink};
use jrip_core::error::Result;
use jrip_core::rip::{RipMode, RipOptions, RipOutput, TrackOutput, TrackStatus, rip};

const SECTORS: usize = 500;

#[derive(Clone, Default)]
struct Memory(Arc<Mutex<BTreeMap<u8, Vec<u8>>>>);

struct Track(Memory, u8, Vec<u8>);

impl TrackOutput for Track {
    fn write(&mut self, pcm: &[u8]) -> Result<()> {
        self.2.extend_from_slice(pcm);
        Ok(())
    }
    fn close(&mut self) -> Result<()> {
        Ok(())
    }
    fn wait(self: Box<Self>) -> Result<()> {
        self.0.0.lock().unwrap().insert(self.1, self.2);
        Ok(())
    }
    fn discard(self: Box<Self>) {}
}

impl RipOutput for Memory {
    fn create(&mut self, track: u8) -> Result<Box<dyn TrackOutput>> {
        Ok(Box::new(Track(self.clone(), track, Vec::new())))
    }
}

/// Two sine tones, little-endian stereo, as a BIN file stores them.
fn audio() -> Vec<u8> {
    let mut data = Vec::with_capacity(SECTORS * SECTOR_BYTES);
    for i in 0..SECTORS * SECTOR_BYTES / 4 {
        let t = i as f64 / 44_100.0;
        for hz in [440.0, 660.0] {
            let sample = (9000.0 * (std::f64::consts::TAU * hz * t).sin()) as i16;
            data.extend_from_slice(&sample.to_le_bytes());
        }
    }
    data
}

#[test]
fn reads_a_disc_image() {
    let provider = match CdioDriveProvider::new(&[]) {
        Ok(p) => p,
        Err(e) => {
            assert!(
                std::env::var_os("JRIP_REQUIRE_CDIO").is_none(),
                "libcdio missing: {e}"
            );
            eprintln!("skipping: {e}");
            return;
        }
    };
    let dir = tempfile::tempdir().unwrap();
    let data = audio();
    std::fs::write(dir.path().join("disc.bin"), &data).unwrap();
    let cue = dir.path().join("disc.cue");
    std::fs::write(
        &cue,
        "FILE \"disc.bin\" BINARY\n  TRACK 01 AUDIO\n    INDEX 01 00:00:00\n  \
         TRACK 02 AUDIO\n    INDEX 01 00:04:00\n",
    )
    .unwrap();
    // libcdio only splits cue paths at '/', even on Windows, to find the .bin file.
    let source = cue.to_str().unwrap().replace('\\', "/");
    let source = source.as_str();
    let sectors = |from: usize, to: usize| &data[from * SECTOR_BYTES..to * SECTOR_BYTES];

    let info = provider.read_disc(source).unwrap();
    assert_eq!(info.toc.audio_track_numbers(), [1, 2]);
    assert_eq!(info.toc.track_range(2), Some(300..500));

    let mut reader = provider.open(source).unwrap();
    // More than libcdio returns in one call, across the track boundary.
    let mut buf = vec![0; 40 * SECTOR_BYTES];
    reader.read(280, &mut buf).unwrap();
    assert!(buf == sectors(280, 320), "fast read differs");

    let mut secure = Vec::new();
    let mut sink: Box<SectorSink<'_>> = Box::new(|s: &[u8]| {
        secure.extend_from_slice(s);
        Ok(())
    });
    reader.read_secure(100, 50, &mut *sink).unwrap();
    drop(sink);
    assert!(secure == sectors(100, 150), "secure read differs");

    let mut output = Memory::default();
    let options = RipOptions {
        mode: RipMode::Auto,
        read_offset: 0,
        tracks: vec![1, 2],
        expect_match: false,
    };
    let report = rip(
        reader.as_mut(),
        &options,
        None,
        &mut output,
        &AtomicBool::new(false),
        &mut |_| {},
    )
    .unwrap();
    assert!(
        report
            .tracks
            .iter()
            .all(|t| t.status == TrackStatus::Consistent),
        "{report:?}"
    );
    let done = output.0.lock().unwrap();
    assert!(done[&1] == sectors(0, 300), "track 1 differs");
    assert!(done[&2] == sectors(300, 500), "track 2 differs");
}

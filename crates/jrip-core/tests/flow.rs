//! Rip, encode, tag, file and eject with the mock drive and a real FFmpeg.
//! Set `JRIP_FFMPEG` to test a particular build; skipped if there is none.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use jrip_core::disc::mock::{MockDisc, MockDriveProvider};
use jrip_core::disc::{DriveProvider, DriveStatus};
use jrip_core::encode::{AudioFormat, Ffmpeg};
use jrip_core::job::{AlbumJob, JobContext, JobResult, rip_disc};
use jrip_core::model::AlbumMetadata;
use jrip_core::retag;
use jrip_core::settings::Settings;
use jrip_core::tag::{self, Cover};

const SECTORS: [u32; 3] = [225, 150, 300];

fn ffmpeg() -> Option<Ffmpeg> {
    // `locate` falls back to a system FFmpeg, which would hide a broken JRIP_FFMPEG.
    if let Some(path) = std::env::var_os("JRIP_FFMPEG") {
        let ffmpeg = Ffmpeg::new(path);
        ffmpeg.version().expect("JRIP_FFMPEG does not run");
        return Some(ffmpeg);
    }
    match Ffmpeg::locate(None, &[]) {
        Ok(f) => Some(f),
        Err(e) => {
            eprintln!("skipping: {e}");
            None
        }
    }
}

fn disc() -> MockDisc {
    MockDisc::new(&SECTORS, 7)
}

fn cover() -> Cover {
    // A 1x1 JPEG.
    const JPEG: &[u8] = &[
        0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0x4A, 0x46, 0x49, 0x46, 0x00, 0x01, 0x01, 0x00, 0x00,
        0x01, 0x00, 0x01, 0x00, 0x00, 0xFF, 0xDB, 0x00, 0x43, 0x00, 0x08, 0x06, 0x06, 0x07, 0x06,
        0x05, 0x08, 0x07, 0x07, 0x07, 0x09, 0x09, 0x08, 0x0A, 0x0C, 0x14, 0x0D, 0x0C, 0x0B, 0x0B,
        0x0C, 0x19, 0x12, 0x13, 0x0F, 0x14, 0x1D, 0x1A, 0x1F, 0x1E, 0x1D, 0x1A, 0x1C, 0x1C, 0x20,
        0x24, 0x2E, 0x27, 0x20, 0x22, 0x2C, 0x23, 0x1C, 0x1C, 0x28, 0x37, 0x29, 0x2C, 0x30, 0x31,
        0x34, 0x34, 0x34, 0x1F, 0x27, 0x39, 0x3D, 0x38, 0x32, 0x3C, 0x2E, 0x33, 0x34, 0x32, 0xFF,
        0xD9,
    ];
    Cover::from_bytes(JPEG.to_vec()).unwrap()
}

fn metadata() -> AlbumMetadata {
    let mut m = AlbumMetadata {
        album: "Test Album: Live?".into(),
        album_artist: "Tester".into(),
        year: Some(1999),
        genre: "Rock".into(),
        disc_number: 1,
        disc_total: 2,
        ..AlbumMetadata::default()
    };
    m.align_tracks(&[1, 2, 3]);
    m.tracks[0].title = "One; #1".into();
    m.tracks[1].title = "Two".into();
    m.tracks[1].artist = "Tester feat. Guest".into();
    m.tracks[2].title = "Drei Ünïcode".into();
    m
}

fn rip(dir: &Path, ffmpeg: &Ffmpeg, format: AudioFormat) -> (JobResult, MockDriveProvider) {
    let drives = MockDriveProvider::new().with_drive("d", Some(disc()));
    let settings = Settings {
        format,
        ..Settings::default()
    };
    let job = AlbumJob {
        metadata: metadata(),
        cover: Some(cover()),
        ..AlbumJob::default()
    };
    let context = JobContext {
        settings: &settings,
        output_dir: dir,
        ffmpeg,
        database: None,
    };
    let result = rip_disc(
        &drives,
        "d",
        &job,
        &context,
        &AtomicBool::new(false),
        &mut |_| {},
    )
    .unwrap_or_else(|e| panic!("{format:?}: {e}"));
    (result, drives)
}

fn decode(ffmpeg: &Ffmpeg, path: &Path) -> Vec<u8> {
    ffmpeg.decoder(path).unwrap().read_all().unwrap()
}

#[test]
fn every_format_encodes_tags_and_keeps_the_cover() {
    let Some(ffmpeg) = ffmpeg() else { return };
    for format in AudioFormat::ALL {
        let dir = tempfile::tempdir().unwrap();
        let (result, drives) = rip(dir.path(), &ffmpeg, format);
        assert!(
            result.warnings.is_empty(),
            "{format:?}: {:?}",
            result.warnings
        );
        assert_eq!(drives.status("d"), DriveStatus::NoDisc, "disc was ejected");
        assert!(result.ejected, "{format:?}: eject is reported");

        let paths: Vec<_> = result.files.values().cloned().collect();
        let folder = dir.path().join("Tester/1999 - Test Album - Live");
        assert_eq!(result.directory, folder, "{format:?}");
        assert!(folder.join("cover.jpg").is_file());

        if format == AudioFormat::M4b {
            assert!(paths.iter().all(|p| p == &paths[0]));
            assert!(
                paths[0].ends_with("Test Album - Live - Disc 1.m4b"),
                "{paths:?}"
            );
        } else {
            let name = format!("1-02 - Two.{}", format.extension());
            assert_eq!(paths[1], folder.join(name), "{format:?}");
        }

        let info = tag::read(&paths[1]).unwrap_or_else(|e| panic!("{format:?}: {e}"));
        assert_eq!(info.tags.album, "Test Album: Live?", "{format:?}");
        assert_eq!(info.tags.album_artist, "Tester", "{format:?}");
        assert_eq!(info.tags.year, Some(1999), "{format:?}");
        assert_eq!(info.tags.genre, "Rock", "{format:?}");
        assert_eq!(info.tags.disc, Some(1), "{format:?}");
        if format != AudioFormat::M4b {
            assert_eq!(info.tags.title, "Two", "{format:?}");
            assert_eq!(info.tags.artist, "Tester feat. Guest", "{format:?}");
            assert_eq!(info.tags.track, Some(2), "{format:?}");
            assert_eq!(info.tags.track_total, Some(3), "{format:?}");
        }
        // WavPack stores APE tags, whose pictures lofty does not model as front covers.
        assert_eq!(info.cover.map(|c| c.data), Some(cover().data), "{format:?}");

        // Audio is intact: exact for lossless formats, right length for lossy ones.
        let expected: Vec<u8> = disc().pcm(0..SECTORS.iter().sum());
        let mut unique = paths.clone();
        unique.dedup();
        let decoded: Vec<u8> = unique.iter().flat_map(|p| decode(&ffmpeg, p)).collect();
        if matches!(
            format,
            AudioFormat::Flac
                | AudioFormat::Alac
                | AudioFormat::Wav
                | AudioFormat::Aiff
                | AudioFormat::Wavpack
        ) {
            assert!(decoded == expected, "{format:?} is not lossless");
        } else {
            let difference = (decoded.len() as i64 - expected.len() as i64).abs() / 4;
            assert!(
                difference < 3 * 4096 * 2,
                "{format:?}: {difference} samples off"
            );
        }
    }
}

#[test]
fn m4b_chapters_survive_tagging() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let dir = tempfile::tempdir().unwrap();
    let (result, _) = rip(dir.path(), &ffmpeg, AudioFormat::M4b);
    let path = &result.files[&1];
    let output = std::process::Command::new(ffmpeg.path())
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-f", "ffmetadata", "pipe:1"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    assert_eq!(text.matches("[CHAPTER]").count(), 3, "{text}");
    assert!(text.contains("title=Drei Ünïcode"), "{text}");
}

#[test]
fn a_second_rip_does_not_overwrite_the_first() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let dir = tempfile::tempdir().unwrap();
    let (first, _) = rip(dir.path(), &ffmpeg, AudioFormat::Flac);
    let (second, _) = rip(dir.path(), &ffmpeg, AudioFormat::Flac);
    assert_ne!(first.directory, second.directory);
    assert!(second.directory.ends_with("1999 - Test Album - Live (2)"));
    assert!(first.files.values().all(|p| p.is_file()));
}

#[test]
fn retags_and_refiles_existing_files() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let dir = tempfile::tempdir().unwrap();
    let (first, _) = rip(dir.path(), &ffmpeg, AudioFormat::Mp3);

    let files = retag::scan(&[dir.path().to_path_buf()]);
    assert_eq!(files.len(), 3);
    assert!(files.iter().all(|f| f.has_cover && f.error.is_none()));
    assert_eq!(files[1].tags.title, "Two");

    let changes: Vec<retag::Change> = files
        .into_iter()
        .map(|f| {
            let mut tags = f.tags;
            tags.album = "Renamed".into();
            tags.genre = "Jazz".into();
            retag::Change { path: f.path, tags }
        })
        .collect();
    let results = retag::apply(&changes, None, &Settings::default(), Some(dir.path()));
    let folder = dir.path().join("Tester/1999 - Renamed");
    assert!(results.iter().all(|r| r.error.is_none()));
    assert_eq!(results[1].new_path, folder.join("1-02 - Two.mp3"));
    assert!(folder.join("cover.jpg").is_file());
    assert!(!first.directory.exists());
    let info = tag::read(&results[1].new_path).unwrap();
    assert_eq!(info.tags.album, "Renamed");
    assert_eq!(info.tags.genre, "Jazz");
    assert_eq!(info.cover.map(|c| c.data), Some(cover().data));

    // Applying the same tags again leaves the files where they are.
    let again = retag::apply(
        &[retag::Change {
            path: results[1].new_path.clone(),
            tags: changes[1].tags.clone(),
        }],
        None,
        &Settings::default(),
        Some(dir.path()),
    );
    assert_eq!(again[0].new_path, again[0].path);
}

#[test]
fn a_cancelled_rip_leaves_no_files_and_keeps_the_disc() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let dir = tempfile::tempdir().unwrap();
    let drives = MockDriveProvider::new().with_drive("d", Some(disc()));
    let settings = Settings::default();
    let cancel = AtomicBool::new(true);
    let context = JobContext {
        settings: &settings,
        output_dir: dir.path(),
        ffmpeg: &ffmpeg,
        database: None,
    };
    let job = AlbumJob {
        metadata: metadata(),
        replace: BTreeMap::new(),
        ..AlbumJob::default()
    };
    let result = rip_disc(&drives, "d", &job, &context, &cancel, &mut |_| {});
    assert!(result.is_err());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    assert_eq!(drives.status("d"), DriveStatus::Ready);
}

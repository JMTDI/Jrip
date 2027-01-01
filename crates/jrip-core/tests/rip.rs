//! The ripping engine against the mock drive.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use jrip_core::disc::mock::{Fault, MockDisc, MockDriveProvider};
use jrip_core::disc::{DriveProvider, SECTOR_BYTES, Toc};
use jrip_core::error::{Error, Result};
use jrip_core::rip::verify::{DbEntry, VerificationDb};
use jrip_core::rip::{
    RipEvent, RipMode, RipOptions, RipOutput, RipReport, TrackOutput, TrackStatus, rip,
};

const TRACKS: [u32; 3] = [300, 250, 200];
const STRIDE: usize = 5880;

fn disc() -> MockDisc {
    MockDisc::new(&TRACKS, 42)
}

#[derive(Clone, Default)]
struct Memory {
    done: Arc<Mutex<BTreeMap<u8, Vec<u8>>>>,
}

struct MemoryTrack {
    store: Memory,
    track: u8,
    data: Vec<u8>,
}

impl TrackOutput for MemoryTrack {
    fn write(&mut self, pcm: &[u8]) -> Result<()> {
        self.data.extend_from_slice(pcm);
        Ok(())
    }
    fn close(&mut self) -> Result<()> {
        Ok(())
    }
    fn wait(self: Box<Self>) -> Result<()> {
        self.store
            .done
            .lock()
            .unwrap()
            .insert(self.track, self.data);
        Ok(())
    }
    fn discard(self: Box<Self>) {}
}

impl RipOutput for Memory {
    fn create(&mut self, track: u8) -> Result<Box<dyn TrackOutput>> {
        Ok(Box::new(MemoryTrack {
            store: self.clone(),
            track,
            data: Vec::new(),
        }))
    }
}

struct FakeDb(Result<Vec<DbEntry>, String>);

impl VerificationDb for FakeDb {
    fn name(&self) -> &str {
        "fake"
    }
    fn lookup(&self, _: &Toc) -> Result<Vec<DbEntry>> {
        self.0.clone().map_err(Error::Network)
    }
}

/// An entry built the way CUETools computes track CRCs, from the correct audio.
fn database(disc: &MockDisc) -> FakeDb {
    let toc = disc.info.toc.clone();
    let audio = disc.pcm(0..toc.leadout);
    let total = audio.len() / 4;
    let crcs = toc
        .audio_track_numbers()
        .iter()
        .enumerate()
        .map(|(i, &n)| {
            let r = toc.track_range(n).unwrap();
            let mut start = r.start as usize * 588;
            let mut end = r.end as usize * 588;
            if i == 0 {
                start = STRIDE;
            }
            if i == TRACKS.len() - 1 {
                end = total - STRIDE - total % STRIDE;
            }
            crc32fast::hash(&audio[start * 4..end * 4])
        })
        .collect();
    FakeDb(Ok(vec![DbEntry {
        confidence: 7,
        stride: 5880,
        toc: Some(toc),
        track_crcs: crcs,
    }]))
}

fn run(
    disc: MockDisc,
    mode: RipMode,
    offset: i32,
    db: Option<&FakeDb>,
) -> (RipReport, BTreeMap<u8, Vec<u8>>) {
    let drives = MockDriveProvider::new().with_drive("d", Some(disc));
    let mut reader = drives.open("d").unwrap();
    let mut memory = Memory::default();
    let report = rip(
        reader.as_mut(),
        &RipOptions {
            mode,
            read_offset: offset,
            tracks: vec![1, 2, 3],
            expect_match: false,
        },
        db.map(|d| d as &dyn VerificationDb),
        &mut memory,
        &AtomicBool::new(false),
        &mut |_| {},
    )
    .unwrap();
    let done = memory.done.lock().unwrap().clone();
    (report, done)
}

fn assert_true_audio(disc: &MockDisc, done: &BTreeMap<u8, Vec<u8>>) {
    for (&n, data) in done {
        let expected = disc.pcm(disc.info.toc.track_range(n).unwrap());
        assert!(data == &expected, "track {n} differs from the disc");
    }
    assert_eq!(done.len(), 3);
}

fn statuses(report: &RipReport) -> Vec<TrackStatus> {
    report.tracks.iter().map(|t| t.status).collect()
}

use TrackStatus::{Check, Consistent, Verified};

#[test]
fn auto_verifies_a_clean_disc() {
    let db = database(&disc());
    let (report, done) = run(disc(), RipMode::Auto, 0, Some(&db));
    assert_eq!(statuses(&report), [Verified, Verified, Verified]);
    assert_eq!(report.tracks[0].confidence, Some(7));
    assert!(report.database_found);
    assert_true_audio(&disc(), &done);
}

#[test]
fn auto_without_a_database_reads_twice() {
    let (report, done) = run(disc(), RipMode::Auto, 0, None);
    assert_eq!(statuses(&report), [Consistent; 3]);
    assert!(report.tracks.iter().all(|t| t.reason == "Two reads match"));
    assert_true_audio(&disc(), &done);
}

#[test]
fn an_unreachable_database_falls_back_to_two_reads() {
    let db = FakeDb(Err("offline".into()));
    let (report, _) = run(disc(), RipMode::Auto, 0, Some(&db));
    assert_eq!(statuses(&report), [Consistent; 3]);
    assert!(report.database_error.unwrap().contains("offline"));
}

#[test]
fn jitter_is_repaired_with_a_secure_read() {
    let jittery = || disc().with_fault(Fault::Jitter { lsn: 400, times: 1 });
    let (report, done) = run(jittery(), RipMode::Auto, 0, None);
    assert_eq!(statuses(&report), [Consistent; 3]);
    assert_eq!(report.tracks[1].reason, "Secure read matches");
    assert_true_audio(&disc(), &done);

    let db = database(&disc());
    let (report, done) = run(jittery(), RipMode::Auto, 0, Some(&db));
    assert_eq!(statuses(&report), [Verified; 3]);
    assert_true_audio(&disc(), &done);
}

#[test]
fn a_mismatch_against_the_database_is_read_securely() {
    let db = database(&disc());
    let faulty = disc().with_fault(Fault::Consistent { lsn: 400 });
    let (report, done) = run(faulty, RipMode::Auto, 0, Some(&db));
    assert_eq!(statuses(&report), [Verified; 3]);
    assert_true_audio(&disc(), &done);
}

#[test]
fn read_errors_are_recovered_in_secure_mode() {
    let faulty = disc().with_fault(Fault::ReadError { lsn: 100 });
    let (report, done) = run(faulty, RipMode::Auto, 0, None);
    assert_eq!(statuses(&report), [Consistent; 3]);
    assert_eq!(report.tracks[0].reason, "Two secure reads match");
    assert_true_audio(&disc(), &done);
}

#[test]
fn unreadable_sectors_are_flagged() {
    let faulty = disc().with_fault(Fault::Unreadable { lsn: 400 });
    let (report, done) = run(faulty, RipMode::Auto, 0, None);
    assert_eq!(statuses(&report), [Consistent, Check, Consistent]);
    assert_eq!(report.tracks[1].reason, "1 sector could not be read");
    assert_eq!(report.tracks[1].skipped_sectors, 1);
    assert_eq!(done[&2].len(), TRACKS[1] as usize * SECTOR_BYTES);
    assert_eq!(report.problem_tracks(), [2]);
}

#[test]
fn fast_and_secure_modes() {
    let (report, _) = run(disc(), RipMode::Fast, 0, None);
    assert_eq!(statuses(&report), [Check; 3]);
    assert_eq!(report.tracks[0].reason, "Read once, not verified");

    let (report, done) = run(disc(), RipMode::Secure, 0, None);
    assert_eq!(statuses(&report), [Consistent; 3]);
    assert_true_audio(&disc(), &done);
}

#[test]
fn read_offset_shifts_audio_and_still_verifies() {
    let db = database(&disc());
    let (report, done) = run(disc(), RipMode::Auto, 30, Some(&db));
    assert_eq!(statuses(&report), [Verified; 3]);
    let all = disc().pcm(0..TRACKS.iter().sum());
    let first_len = TRACKS[0] as usize * SECTOR_BYTES;
    assert!(done[&1] == all[120..first_len + 120]);
    let last = &done[&3];
    assert!(last[last.len() - 120..].iter().all(|&b| b == 0));
}

#[test]
fn cancelling_discards_everything() {
    let drives = MockDriveProvider::new().with_drive("d", Some(disc()));
    let mut reader = drives.open("d").unwrap();
    let mut memory = Memory::default();
    let cancel = AtomicBool::new(false);
    let result = rip(
        reader.as_mut(),
        &RipOptions {
            mode: RipMode::Auto,
            read_offset: 0,
            tracks: vec![1, 2, 3],
            expect_match: false,
        },
        None,
        &mut memory,
        &cancel,
        &mut |event| {
            if let RipEvent::Progress { track: 2, .. } = event {
                cancel.store(true, Ordering::Relaxed);
            }
        },
    );
    assert!(matches!(result, Err(Error::Cancelled)));
    assert!(memory.done.lock().unwrap().is_empty());
}

#[test]
fn rips_only_selected_tracks() {
    let drives = MockDriveProvider::new().with_drive("d", Some(disc()));
    let mut reader = drives.open("d").unwrap();
    let mut memory = Memory::default();
    let report = rip(
        reader.as_mut(),
        &RipOptions {
            mode: RipMode::Auto,
            read_offset: 0,
            tracks: vec![2, 9],
            expect_match: false,
        },
        None,
        &mut memory,
        &AtomicBool::new(false),
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(report.tracks.len(), 1);
    assert_eq!(
        memory
            .done
            .lock()
            .unwrap()
            .keys()
            .copied()
            .collect::<Vec<_>>(),
        [2]
    );
}

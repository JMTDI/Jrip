//! A software disc drive used by tests, demos and benchmarks.

use std::collections::{HashMap, VecDeque};
use std::f64::consts::TAU;
use std::ops::Range;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use super::{
    CdText, CdTextTrack, DiscInfo, DiscReader, DriveInfo, DriveProvider, DriveStatus, SAMPLE_RATE,
    SAMPLES_PER_SECTOR, SECTOR_BYTES, SECTORS_PER_SECOND, SectorSink, SecureStats, Toc,
};
use crate::error::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// The first `times` fast reads of the sector return different garbage each time.
    Jitter { lsn: u32, times: u32 },
    /// Every fast read returns the same wrong data; secure reads are correct.
    Consistent { lsn: u32 },
    /// Fast reads fail; secure reads recover the data.
    ReadError { lsn: u32 },
    /// Nothing can read this sector; secure reads skip it.
    Unreadable { lsn: u32 },
}

impl Fault {
    fn lsn(self) -> u32 {
        match self {
            Fault::Jitter { lsn, .. }
            | Fault::Consistent { lsn }
            | Fault::ReadError { lsn }
            | Fault::Unreadable { lsn } => lsn,
        }
    }
}

#[derive(Debug, Clone)]
pub struct MockDisc {
    pub info: DiscInfo,
    seed: u64,
    faults: Vec<Fault>,
    /// Silent sample ranges, counted from LSN 0.
    silence: Vec<Range<u64>>,
    reads: Arc<Mutex<HashMap<u32, u32>>>,
}

fn splitmix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

impl MockDisc {
    /// A disc whose audio tracks have the given lengths in sectors.
    pub fn new(track_sectors: &[u32], seed: u64) -> Self {
        MockDisc {
            info: DiscInfo::from_toc(Toc::from_lengths(track_sectors)),
            seed,
            faults: Vec::new(),
            silence: Vec::new(),
            reads: Arc::default(),
        }
    }

    pub fn with_cdtext(mut self, album: &str, performer: &str, titles: &[&str]) -> Self {
        let tracks = titles
            .iter()
            .enumerate()
            .map(|(i, title)| {
                (
                    i as u8 + 1,
                    CdTextTrack {
                        title: Some((*title).to_string()),
                        performer: None,
                    },
                )
            })
            .collect();
        self.info.cdtext = Some(CdText {
            title: Some(album.to_string()),
            performer: Some(performer.to_string()),
            genre: None,
            tracks,
        });
        self
    }

    pub fn with_fault(mut self, fault: Fault) -> Self {
        self.faults.push(fault);
        self
    }

    /// Makes `seconds` of silence starting `at` seconds into the given track.
    pub fn with_silence(mut self, track: u8, at: f64, seconds: f64) -> Self {
        if let Some(range) = self.info.toc.track_range(track) {
            let start =
                u64::from(range.start) * SAMPLES_PER_SECTOR + (at * f64::from(SAMPLE_RATE)) as u64;
            let end = start + (seconds * f64::from(SAMPLE_RATE)) as u64;
            self.silence.push(start..end);
        }
        self
    }

    fn track_at(&self, lsn: u32) -> u8 {
        self.info
            .toc
            .tracks
            .iter()
            .rev()
            .find(|t| t.start <= lsn)
            .map_or(1, |t| t.number)
    }

    /// Writes the correct audio of one sector.
    pub fn sector(&self, lsn: u32, out: &mut [u8]) {
        debug_assert_eq!(out.len(), SECTOR_BYTES);
        let track = self.track_at(lsn);
        let freq = 220.0 + f64::from(track) * 37.0 + (self.seed % 97) as f64;
        let first = u64::from(lsn) * SAMPLES_PER_SECTOR;
        for (i, frame) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let n = first + i as u64;
            let (mut left, mut right) = (0i16, 0i16);
            if !self.silence.iter().any(|r| r.contains(&n)) {
                let noise = splitmix(n ^ (self.seed << 32));
                let t = n as f64 / f64::from(SAMPLE_RATE);
                left = ((TAU * freq * t).sin() * 6000.0) as i16 + (noise % 401) as i16 - 200;
                right = ((TAU * freq * 1.5 * t).sin() * 6000.0) as i16
                    + ((noise >> 16) % 401) as i16
                    - 200;
            }
            frame[..2].copy_from_slice(&left.to_le_bytes());
            frame[2..].copy_from_slice(&right.to_le_bytes());
        }
    }

    /// Correct audio for a sector range.
    pub fn pcm(&self, sectors: Range<u32>) -> Vec<u8> {
        let mut out = vec![0; (sectors.end - sectors.start) as usize * SECTOR_BYTES];
        for (lsn, chunk) in sectors.zip(out.as_chunks_mut::<SECTOR_BYTES>().0) {
            self.sector(lsn, chunk);
        }
        out
    }

    fn fault_at(&self, lsn: u32) -> Option<Fault> {
        self.faults.iter().copied().find(|f| f.lsn() == lsn)
    }

    fn damage(&self, sector: &mut [u8], variant: u64) {
        let noise = splitmix(variant ^ self.seed);
        for (i, b) in sector.iter_mut().skip(64).step_by(97).enumerate() {
            *b ^= (noise.rotate_left(i as u32) & 0x7f) as u8 | 1;
        }
    }
}

struct MockReader {
    disc: MockDisc,
    /// Read speed as a multiple of real time; `None` is instant.
    speed: Option<u32>,
}

impl MockReader {
    fn throttle(&self, sectors: u32, slowdown: u32) {
        if let Some(speed) = self.speed {
            let seconds = f64::from(sectors * slowdown)
                / f64::from(SECTORS_PER_SECOND)
                / f64::from(speed.max(1));
            thread::sleep(Duration::from_secs_f64(seconds));
        }
    }

    fn check_range(&self, lsn: u32, sectors: u32) -> Result<()> {
        if lsn + sectors > self.disc.info.toc.leadout {
            return Err(Error::Unreadable(format!(
                "sector {} is past the end of the disc",
                lsn + sectors
            )));
        }
        Ok(())
    }
}

impl DiscReader for MockReader {
    fn info(&self) -> &DiscInfo {
        &self.disc.info
    }

    fn read(&mut self, lsn: u32, buf: &mut [u8]) -> Result<()> {
        let sectors = (buf.len() / SECTOR_BYTES) as u32;
        self.check_range(lsn, sectors)?;
        self.throttle(sectors, 1);
        for (i, chunk) in buf.as_chunks_mut::<SECTOR_BYTES>().0.iter_mut().enumerate() {
            let at = lsn + i as u32;
            self.disc.sector(at, chunk);
            match self.disc.fault_at(at) {
                Some(Fault::ReadError { .. } | Fault::Unreadable { .. }) => {
                    return Err(Error::Unreadable(format!("read error at sector {at}")));
                }
                Some(Fault::Consistent { .. }) => self.disc.damage(chunk, u64::from(at)),
                Some(Fault::Jitter { times, .. }) => {
                    let mut reads = self.disc.reads.lock().unwrap();
                    let count = reads.entry(at).or_default();
                    *count += 1;
                    if *count <= times {
                        let variant = u64::from(*count) << 32 | u64::from(at);
                        self.disc.damage(chunk, variant);
                    }
                }
                None => {}
            }
        }
        Ok(())
    }

    fn read_secure(
        &mut self,
        lsn: u32,
        sectors: u32,
        sink: &mut SectorSink<'_>,
    ) -> Result<SecureStats> {
        self.check_range(lsn, sectors)?;
        self.throttle(sectors, 3);
        let mut stats = SecureStats::default();
        let mut buf = vec![0; SECTOR_BYTES];
        for at in lsn..lsn + sectors {
            self.disc.sector(at, &mut buf);
            match self.disc.fault_at(at) {
                Some(Fault::Unreadable { .. }) => {
                    stats.skipped += 1;
                    stats.read_errors += 1;
                    buf.fill(0);
                }
                Some(_) => stats.corrected += 1,
                None => {}
            }
            sink(&buf)?;
        }
        Ok(stats)
    }
}

struct MockDrive {
    info: DriveInfo,
    disc: Option<MockDisc>,
    /// Discs inserted one by one after each eject.
    queue: VecDeque<MockDisc>,
    ejected_at: Option<Instant>,
}

pub struct MockDriveProvider {
    drives: Mutex<Vec<MockDrive>>,
    reinsert_after: Duration,
    speed: Option<u32>,
}

impl MockDriveProvider {
    pub fn new() -> Self {
        MockDriveProvider {
            drives: Mutex::new(Vec::new()),
            reinsert_after: Duration::ZERO,
            speed: None,
        }
    }

    pub fn with_drive(self, id: &str, disc: Option<MockDisc>) -> Self {
        self.drives.lock().unwrap().push(MockDrive {
            info: DriveInfo {
                id: id.to_string(),
                name: format!("Mock drive {id}"),
            },
            disc,
            queue: VecDeque::new(),
            ejected_at: None,
        });
        self
    }

    /// Queues a disc to be "inserted" some time after the current one is ejected.
    pub fn queue(&self, id: &str, disc: MockDisc) {
        if let Some(d) = self
            .drives
            .lock()
            .unwrap()
            .iter_mut()
            .find(|d| d.info.id == id)
        {
            d.queue.push_back(disc);
        }
    }

    pub fn insert(&self, id: &str, disc: MockDisc) {
        if let Some(d) = self
            .drives
            .lock()
            .unwrap()
            .iter_mut()
            .find(|d| d.info.id == id)
        {
            d.disc = Some(disc);
        }
    }

    pub fn reinsert_after(mut self, delay: Duration) -> Self {
        self.reinsert_after = delay;
        self
    }

    pub fn speed(mut self, times_real_time: Option<u32>) -> Self {
        self.speed = times_real_time;
        self
    }

    /// Ready-made setups selected with the `JRIP_MOCK_DRIVE` environment variable.
    pub fn demo(preset: &str) -> Self {
        let seconds = |s: u32| s * SECTORS_PER_SECOND;
        let album = MockDisc::new(&[31, 24, 28, 35, 22, 30, 26, 33].map(seconds), 1).with_cdtext(
            "the dark side of the moon",
            "PINK FLOYD",
            &[
                "Speak to Me",
                "Breathe",
                "On the Run",
                "Time",
                "The Great Gig in the Sky",
                "Money",
                "Us and Them",
                "Any Colour You Like",
            ],
        );
        // Discs 1 and 3 start with a pause, so only the chapter running from
        // disc 1 onto disc 2 gets joined.
        let book = |n: u32| {
            // Real discs never share a table of contents, so the lengths differ.
            let lengths = [40, 45, 38, 41 + n].map(seconds);
            let mut disc = MockDisc::new(&lengths, 100 + u64::from(n))
                .with_silence(2, 20.0, 2.5)
                .with_silence(3, 0.0, 2.5)
                .with_cdtext(
                    &format!("Treasure Island (Disc {n})"),
                    "Robert Louis Stevenson",
                    &["Track 1", "Track 2", "Track 3", "Track 4"],
                );
            if n != 2 {
                disc = disc.with_silence(1, 0.0, 2.5);
            }
            disc
        };
        let provider = match preset {
            "audiobook" => {
                let p = MockDriveProvider::new().with_drive("mock0", Some(book(1)));
                p.queue("mock0", book(2));
                p.queue("mock0", book(3));
                p
            }
            "faults" => MockDriveProvider::new().with_drive(
                "mock0",
                Some(
                    album
                        .with_fault(Fault::Jitter {
                            lsn: seconds(40),
                            times: 1,
                        })
                        .with_fault(Fault::ReadError { lsn: seconds(70) })
                        .with_fault(Fault::Unreadable { lsn: seconds(100) }),
                ),
            ),
            "multi" => MockDriveProvider::new()
                .with_drive("mock0", Some(album))
                .with_drive("mock1", Some(book(1))),
            "empty" => MockDriveProvider::new().with_drive("mock0", None),
            _ => {
                let p = MockDriveProvider::new().with_drive("mock0", Some(album.clone()));
                p.queue("mock0", album);
                p
            }
        };
        provider
            .reinsert_after(Duration::from_secs(4))
            .speed(Some(40))
    }
}

impl Default for MockDriveProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl DriveProvider for MockDriveProvider {
    fn drives(&self) -> Result<Vec<DriveInfo>> {
        Ok(self
            .drives
            .lock()
            .unwrap()
            .iter()
            .map(|d| d.info.clone())
            .collect())
    }

    fn status(&self, drive: &str) -> DriveStatus {
        let mut drives = self.drives.lock().unwrap();
        let Some(d) = drives.iter_mut().find(|d| d.info.id == drive) else {
            return DriveStatus::NoDisc;
        };
        if d.disc.is_none()
            && d.ejected_at
                .is_some_and(|t| t.elapsed() >= self.reinsert_after)
        {
            d.disc = d.queue.pop_front();
            d.ejected_at = None;
        }
        if d.disc.is_some() {
            DriveStatus::Ready
        } else {
            DriveStatus::NoDisc
        }
    }

    fn open(&self, drive: &str) -> Result<Box<dyn DiscReader>> {
        let drives = self.drives.lock().unwrap();
        let d = drives
            .iter()
            .find(|d| d.info.id == drive)
            .ok_or_else(|| Error::DriveNotFound(drive.to_string()))?;
        let disc = d.disc.clone().ok_or(Error::NoDisc)?;
        Ok(Box::new(MockReader {
            disc,
            speed: self.speed,
        }))
    }

    fn eject(&self, drive: &str) -> Result<()> {
        let mut drives = self.drives.lock().unwrap();
        let d = drives
            .iter_mut()
            .find(|d| d.info.id == drive)
            .ok_or_else(|| Error::DriveNotFound(drive.to_string()))?;
        d.disc = None;
        d.ejected_at = Some(Instant::now());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eject_then_next_disc() {
        let p = MockDriveProvider::new().with_drive("a", Some(MockDisc::new(&[10], 1)));
        p.queue("a", MockDisc::new(&[20], 2));
        assert_eq!(p.status("a"), DriveStatus::Ready);
        p.eject("a").unwrap();
        assert_eq!(p.status("a"), DriveStatus::Ready);
        assert_eq!(p.read_disc("a").unwrap().toc.leadout, 20);
        p.eject("a").unwrap();
        assert_eq!(p.status("a"), DriveStatus::NoDisc);
        assert!(matches!(p.open("a"), Err(Error::NoDisc)));
    }

    #[test]
    fn jitter_differs_then_recovers() {
        let disc = MockDisc::new(&[10], 3).with_fault(Fault::Jitter { lsn: 4, times: 1 });
        let p = MockDriveProvider::new().with_drive("a", Some(disc.clone()));
        let mut reader = p.open("a").unwrap();
        let mut first = vec![0; 10 * SECTOR_BYTES];
        let mut second = first.clone();
        reader.read(0, &mut first).unwrap();
        reader.read(0, &mut second).unwrap();
        assert_ne!(first, second);
        assert_eq!(second, disc.pcm(0..10));
    }
}

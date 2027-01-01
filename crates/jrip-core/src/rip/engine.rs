//! Reads tracks, hands the audio to an output and decides how far to trust it.
//!
//! Auto mode reads fast and checks CUETools DB. Tracks it cannot confirm are read
//! again (after flushing the drive cache) and compared; read errors, mismatches and
//! damaged tracks are read again in secure (paranoia) mode.

use std::collections::{BTreeMap, HashSet};
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};

use crc32fast::Hasher;
use serde::{Deserialize, Serialize};

use super::crc::PrefixCrc;
use super::verify::{
    AudioLayout, DbEntry, STRIDE, TrackMatch, VerificationDb, match_track, matching_layout,
};
use crate::disc::{BYTES_PER_SAMPLE, DiscReader, SAMPLES_PER_SECTOR, SECTOR_BYTES, SecureStats};
use crate::error::{Error, Result};

/// Sectors per fast read request: a whole number of libcdio's 8-sector reads
/// on macOS and Windows, and within its 25-sector limit on Linux.
const CHUNK: u32 = 24;
/// Sectors read elsewhere to push a track out of the drive cache before reading it again.
const CACHE_FLUSH: u32 = 3000;
/// Abort once this many sectors in a row cannot be read at all.
const MAX_CONSECUTIVE_ERRORS: u32 = 1500;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RipMode {
    #[default]
    Auto,
    Fast,
    Secure,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TrackStatus {
    Verified,
    Consistent,
    Check,
}

impl TrackStatus {
    pub fn label(self) -> &'static str {
        match self {
            TrackStatus::Verified => "Verified",
            TrackStatus::Consistent => "Consistent",
            TrackStatus::Check => "Check this",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackReport {
    pub track: u8,
    pub status: TrackStatus,
    pub reason: String,
    /// CRC32 of the audio that was written.
    pub crc32: u32,
    pub confidence: Option<u32>,
    pub skipped_sectors: u32,
    pub samples: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RipReport {
    pub tracks: Vec<TrackReport>,
    /// Set when the verification database could not be queried.
    pub database_error: Option<String>,
    /// Whether the database knows this disc.
    pub database_found: bool,
}

impl RipReport {
    pub fn problem_tracks(&self) -> Vec<u8> {
        self.tracks
            .iter()
            .filter(|t| t.status == TrackStatus::Check)
            .map(|t| t.track)
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RipStage {
    Reading,
    Rereading,
    Secure,
    Finishing,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum RipEvent {
    Progress {
        track: u8,
        stage: RipStage,
        fraction: f32,
    },
    Track {
        report: TrackReport,
    },
}

/// Receives the audio of one track.
pub trait TrackOutput: Send {
    fn write(&mut self, pcm: &[u8]) -> Result<()>;
    /// Marks the end of the audio; encoding may continue in the background.
    fn close(&mut self) -> Result<()>;
    /// Blocks until the output file is complete.
    fn wait(self: Box<Self>) -> Result<()>;
    /// Stops and removes any partial file.
    fn discard(self: Box<Self>);
}

pub trait RipOutput {
    fn create(&mut self, track: u8) -> Result<Box<dyn TrackOutput>>;
}

#[derive(Debug, Clone)]
pub struct RipOptions {
    pub mode: RipMode,
    /// Drive read offset correction in samples.
    pub read_offset: i32,
    /// Audio track numbers to rip.
    pub tracks: Vec<u8>,
    /// Earlier tracks of this disc matched the database, so a track that
    /// doesn't match is suspicious.
    pub expect_match: bool,
}

struct Span<'a> {
    reader: &'a mut dyn DiscReader,
    cancel: &'a AtomicBool,
    /// Audio session on the disc, in absolute samples.
    audio: Range<i64>,
    offset: i64,
}

#[derive(Default)]
struct SpanOutcome {
    stats: SecureStats,
}

/// Receives (position, audio, damaged).
type Sink<'a> = dyn FnMut(u64, &[u8], bool) -> Result<()> + 'a;

/// Sends `samples` samples of silence (nothing if negative).
fn emit_silence(sink: &mut Sink<'_>, position: &mut u64, mut samples: i64) -> Result<()> {
    let block = vec![0u8; CHUNK as usize * SECTOR_BYTES];
    while samples > 0 {
        let n = samples.min((block.len() / BYTES_PER_SAMPLE) as i64);
        sink(*position, &block[..n as usize * BYTES_PER_SAMPLE], false)?;
        *position += n as u64;
        samples -= n;
    }
    Ok(())
}

impl Span<'_> {
    fn check_cancel(&self) -> Result<()> {
        if self.cancel.load(Ordering::Relaxed) {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    }

    /// Reads timeline samples `span`, shifted by the read offset, padding with
    /// silence outside the audio session.
    fn read(&mut self, span: Range<u64>, secure: bool, sink: &mut Sink<'_>) -> Result<SpanOutcome> {
        let to_disc = self.audio.start + self.offset;
        let first = span.start as i64 + to_disc;
        let last = span.end as i64 + to_disc;
        let mut outcome = SpanOutcome::default();
        let mut position = span.start;
        emit_silence(sink, &mut position, self.audio.start.min(last) - first)?;

        let read_start = first.max(self.audio.start);
        let read_end = last.min(self.audio.end);
        if read_start < read_end {
            let spp = SAMPLES_PER_SECTOR as i64;
            let first_sector = (read_start / spp) as u32;
            let end_sector = ((read_end + spp - 1) / spp) as u32;
            // Sends the part of a block of sectors that falls inside the span.
            let mut forward = |lsn: u32, data: &[u8], damaged: bool| -> Result<()> {
                let block_start = i64::from(lsn) * spp;
                let from = (read_start - block_start).max(0) as usize * BYTES_PER_SAMPLE;
                let to = ((read_end - block_start) as usize * BYTES_PER_SAMPLE).min(data.len());
                if from < to {
                    sink(position, &data[from..to], damaged)?;
                    position += ((to - from) / BYTES_PER_SAMPLE) as u64;
                }
                Ok(())
            };
            if secure {
                let mut lsn = first_sector;
                let cancel = self.cancel;
                outcome.stats = self.reader.read_secure(
                    first_sector,
                    end_sector - first_sector,
                    &mut |sector| {
                        if cancel.load(Ordering::Relaxed) {
                            return Err(Error::Cancelled);
                        }
                        forward(lsn, sector, false)?;
                        lsn += 1;
                        Ok(())
                    },
                )?;
            } else {
                let mut buf = vec![0u8; CHUNK as usize * SECTOR_BYTES];
                let mut lsn = first_sector;
                let mut consecutive = 0;
                while lsn < end_sector {
                    self.check_cancel()?;
                    let count = CHUNK.min(end_sector - lsn);
                    let block = &mut buf[..count as usize * SECTOR_BYTES];
                    if self.reader.read(lsn, block).is_ok() {
                        consecutive = 0;
                        forward(lsn, block, false)?;
                    } else {
                        // Find the bad sectors so only they are lost.
                        for (i, sector) in block
                            .as_chunks_mut::<SECTOR_BYTES>()
                            .0
                            .iter_mut()
                            .enumerate()
                        {
                            self.check_cancel()?;
                            let at = lsn + i as u32;
                            let ok = self.reader.read(at, sector).is_ok();
                            if ok {
                                consecutive = 0;
                            } else {
                                sector.fill(0);
                                outcome.stats.read_errors += 1;
                                consecutive += 1;
                                if consecutive > MAX_CONSECUTIVE_ERRORS {
                                    return Err(Error::Unreadable(
                                        "too many read errors; the disc may be damaged or removed"
                                            .into(),
                                    ));
                                }
                            }
                            forward(at, sector, !ok)?;
                        }
                    }
                    lsn += count;
                }
            }
        }
        let tail = last - first.max(self.audio.end);
        emit_silence(sink, &mut position, tail)?;
        Ok(outcome)
    }

    /// Reads far away from `avoid` so the next read comes from the disc, not the drive cache.
    fn flush_cache(&mut self, avoid: Range<u64>) -> Result<()> {
        let spp = SAMPLES_PER_SECTOR as i64;
        let start = (self.audio.start / spp) as u32;
        let end = (self.audio.end / spp) as u32;
        let count = CACHE_FLUSH.min(end - start);
        let avoid_start = (self.audio.start + avoid.start as i64) / spp;
        let from = if avoid_start >= i64::from(start + count) {
            start
        } else {
            end - count
        };
        let mut buf = vec![0u8; CHUNK as usize * SECTOR_BYTES];
        let mut lsn = from;
        while lsn < from + count {
            self.check_cancel()?;
            let n = CHUNK.min(from + count - lsn);
            // Only the side effect matters; errors here are irrelevant.
            let _ = self.reader.read(lsn, &mut buf[..n as usize * SECTOR_BYTES]);
            lsn += n;
        }
        Ok(())
    }
}

/// A contiguous stretch of selected tracks read in one pass.
struct Segment {
    /// Indices into the audio layout.
    tracks: Vec<usize>,
    start: u64,
    crc: PrefixCrc,
}

impl Segment {
    fn new(layout: &AudioLayout, tracks: Vec<usize>) -> Self {
        let start = layout.tracks[tracks[0]].1.saturating_sub(STRIDE);
        let windows = tracks
            .iter()
            .flat_map(|&i| layout.windows(i))
            .map(|(a, b)| (a.saturating_sub(start), b.saturating_sub(start)))
            .collect();
        Segment {
            tracks,
            start,
            crc: PrefixCrc::new(windows),
        }
    }

    fn end(&self, layout: &AudioLayout) -> u64 {
        let last = *self.tracks.last().expect("segments are not empty");
        (layout.tracks[last].2 + STRIDE).min(layout.total)
    }
}

/// The part of `data` (starting at `position`) inside a track.
fn overlap<'d>(position: u64, data: &'d [u8], track: &(u8, u64, u64)) -> Option<&'d [u8]> {
    let end = position + (data.len() / BYTES_PER_SAMPLE) as u64;
    let (from, to) = (position.max(track.1), end.min(track.2));
    (from < to).then(|| {
        &data[(from - position) as usize * BYTES_PER_SAMPLE
            ..(to - position) as usize * BYTES_PER_SAMPLE]
    })
}

fn fraction(position: u64, data: &[u8], track: &(u8, u64, u64)) -> f32 {
    let end = position + (data.len() / BYTES_PER_SAMPLE) as u64;
    let done = end.min(track.2).saturating_sub(track.1);
    (done as f64 / (track.2 - track.1).max(1) as f64) as f32
}

#[derive(Default)]
struct TrackState {
    crc: u32,
    second_crc: Option<u32>,
    damaged: bool,
    skipped: u32,
    matched: Option<TrackMatch>,
}

struct Ripper<'a> {
    span: Span<'a>,
    layout: AudioLayout,
    output: &'a mut dyn RipOutput,
    outputs: &'a mut BTreeMap<u8, Box<dyn TrackOutput>>,
    events: &'a mut dyn FnMut(RipEvent),
    entries: Vec<DbEntry>,
}

impl Ripper<'_> {
    fn replace_output(&mut self, track: u8) -> Result<()> {
        if let Some(old) = self.outputs.remove(&track) {
            old.discard();
        }
        let out = self.output.create(track)?;
        self.outputs.insert(track, out);
        Ok(())
    }

    /// Reads a segment, writing its tracks and collecting CRCs.
    fn read_segment(
        &mut self,
        segment: &mut Segment,
        states: &mut BTreeMap<usize, TrackState>,
        secure: bool,
        stage: RipStage,
    ) -> Result<()> {
        for &i in &segment.tracks {
            self.replace_output(self.layout.tracks[i].0)?;
        }
        let mut hashers: Vec<Hasher> = segment.tracks.iter().map(|_| Hasher::new()).collect();
        let mut damaged = vec![false; segment.tracks.len()];
        let range = segment.start..segment.end(&self.layout);
        let Ripper {
            span,
            layout,
            outputs,
            events,
            ..
        } = self;
        let outcome = span.read(range, secure, &mut |position, data, bad| {
            segment.crc.update(data);
            for (k, &i) in segment.tracks.iter().enumerate() {
                let track = &layout.tracks[i];
                let Some(part) = overlap(position, data, track) else {
                    continue;
                };
                hashers[k].update(part);
                damaged[k] |= bad;
                let number = track.0;
                if let Some(out) = outputs.get_mut(&number) {
                    out.write(part)?;
                }
                events(RipEvent::Progress {
                    track: number,
                    stage,
                    fraction: fraction(position, data, track),
                });
            }
            Ok(())
        })?;
        for ((k, &i), hasher) in segment.tracks.iter().enumerate().zip(hashers) {
            if let Some(out) = outputs.get_mut(&layout.tracks[i].0) {
                out.close()?;
            }
            let state = states.entry(i).or_default();
            state.crc = hasher.finalize();
            state.damaged = damaged[k];
            state.skipped = outcome.stats.skipped;
        }
        Ok(())
    }

    /// Reads one track without writing it and returns its CRC and damage.
    fn read_track_crc(&mut self, index: usize, secure: bool) -> Result<(u32, bool, u32)> {
        let track = self.layout.tracks[index];
        self.span.flush_cache(track.1..track.2)?;
        let mut hasher = Hasher::new();
        let mut damaged = false;
        let stage = if secure {
            RipStage::Secure
        } else {
            RipStage::Rereading
        };
        let events = &mut self.events;
        let outcome = self
            .span
            .read(track.1..track.2, secure, &mut |position, data, bad| {
                hasher.update(data);
                damaged |= bad;
                events(RipEvent::Progress {
                    track: track.0,
                    stage,
                    fraction: fraction(position, data, &track),
                });
                Ok(())
            })?;
        Ok((hasher.finalize(), damaged, outcome.stats.skipped))
    }

    fn find_match(&self, index: usize, segment: &Segment) -> Option<TrackMatch> {
        match_track(
            &self.layout,
            index,
            &self.entries,
            &segment.crc,
            segment.start,
        )
    }

    /// Replaces a track with a secure read and decides its status.
    fn secure_reread(
        &mut self,
        index: usize,
        state: &mut TrackState,
        suspicious: bool,
    ) -> Result<(TrackStatus, String)> {
        let earlier = [Some(state.crc), state.second_crc];
        let track = self.layout.tracks[index];
        self.span.flush_cache(track.1..track.2)?;
        let mut segment = Segment::new(&self.layout, vec![index]);
        let mut states = BTreeMap::new();
        self.read_segment(&mut segment, &mut states, true, RipStage::Secure)?;
        let fresh = states.remove(&index).unwrap_or_default();
        state.crc = fresh.crc;
        state.skipped = fresh.skipped;
        state.matched = self.find_match(index, &segment);
        if let Some(m) = &state.matched {
            return Ok((TrackStatus::Verified, verified_reason(m)));
        }
        if fresh.skipped > 0 {
            return Ok((TrackStatus::Check, skipped_reason(fresh.skipped)));
        }
        if earlier.contains(&Some(fresh.crc)) && !state.damaged {
            return Ok(if suspicious {
                (TrackStatus::Check, UNCONFIRMED.into())
            } else {
                (TrackStatus::Consistent, "Secure read matches".into())
            });
        }
        let (again, _, skipped) = self.read_track_crc(index, true)?;
        Ok(if again == fresh.crc && skipped == 0 {
            if suspicious {
                (TrackStatus::Check, UNCONFIRMED.into())
            } else {
                (TrackStatus::Consistent, "Two secure reads match".into())
            }
        } else {
            (TrackStatus::Check, "Secure reads differ".into())
        })
    }
}

const UNCONFIRMED: &str = "Reads agree but don't match CUETools DB, unlike other tracks";

fn verified_reason(m: &TrackMatch) -> String {
    format!("Matches CUETools DB (confidence {})", m.confidence)
}

fn skipped_reason(skipped: u32) -> String {
    format!(
        "{skipped} sector{} could not be read",
        if skipped == 1 { "" } else { "s" }
    )
}

/// Groups selected track indices into runs that can be read in one pass.
fn segments(layout: &AudioLayout, indices: &[usize], one_per_track: bool) -> Vec<Segment> {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for &i in indices {
        match groups.last_mut() {
            Some(g) if !one_per_track && g.last() == Some(&(i - 1)) => g.push(i),
            _ => groups.push(vec![i]),
        }
    }
    groups
        .into_iter()
        .map(|g| Segment::new(layout, g))
        .collect()
}

fn run(
    ripper: &mut Ripper<'_>,
    indices: &[usize],
    options: &RipOptions,
    database: Option<std::thread::ScopedJoinHandle<'_, Result<Vec<DbEntry>>>>,
) -> Result<RipReport> {
    let mut report = RipReport::default();
    let mut states = BTreeMap::new();
    let mode = options.mode;
    let secure = mode == RipMode::Secure;
    let mut first_pass = segments(&ripper.layout, indices, secure);
    let stage = if secure {
        RipStage::Secure
    } else {
        RipStage::Reading
    };
    for segment in &mut first_pass {
        ripper.read_segment(segment, &mut states, secure, stage)?;
    }

    match database.map(|h| h.join()) {
        Some(Ok(Ok(entries))) => {
            ripper.entries = matching_layout(entries, &ripper.layout);
            report.database_found = !ripper.entries.is_empty();
        }
        Some(Ok(Err(e))) => report.database_error = Some(e.to_string()),
        Some(Err(_)) => report.database_error = Some("database lookup failed".into()),
        None => {}
    }
    for segment in &first_pass {
        for &i in &segment.tracks {
            let matched = ripper.find_match(i, segment);
            if let Some(state) = states.get_mut(&i) {
                state.matched = matched;
            }
        }
    }
    // Some tracks matching an entry shows this is the same pressing.
    let same_pressing: HashSet<usize> = states
        .values()
        .filter_map(|s| s.matched.as_ref())
        .flat_map(|m| m.entries.iter().copied())
        .collect();

    for &i in indices {
        let mut state = states.remove(&i).unwrap_or_default();
        let number = ripper.layout.tracks[i].0;
        let suspicious = state.matched.is_none()
            && (!same_pressing.is_empty() || (options.expect_match && report.database_found));
        let (status, reason) = if let Some(m) = &state.matched {
            (TrackStatus::Verified, verified_reason(m))
        } else {
            match mode {
                RipMode::Fast => (
                    TrackStatus::Check,
                    if state.damaged {
                        "Read errors".into()
                    } else if suspicious {
                        "Doesn't match CUETools DB".into()
                    } else {
                        "Read once, not verified".into()
                    },
                ),
                RipMode::Secure if state.skipped > 0 => {
                    (TrackStatus::Check, skipped_reason(state.skipped))
                }
                RipMode::Secure if suspicious => {
                    let (again, _, skipped) = ripper.read_track_crc(i, true)?;
                    let reason = if again == state.crc && skipped == 0 {
                        UNCONFIRMED
                    } else {
                        "Secure reads differ"
                    };
                    (TrackStatus::Check, reason.into())
                }
                RipMode::Secure => (TrackStatus::Consistent, "Secure read, no errors".into()),
                RipMode::Auto if state.damaged || suspicious => {
                    ripper.secure_reread(i, &mut state, suspicious)?
                }
                RipMode::Auto => {
                    let (again, damaged, _) = ripper.read_track_crc(i, false)?;
                    if again == state.crc && !damaged {
                        (TrackStatus::Consistent, "Two reads match".into())
                    } else {
                        state.second_crc = (!damaged).then_some(again);
                        ripper.secure_reread(i, &mut state, suspicious)?
                    }
                }
            }
        };
        let track = ripper.layout.tracks[i];
        let result = TrackReport {
            track: number,
            status,
            reason,
            crc32: state.crc,
            confidence: state.matched.as_ref().map(|m| m.confidence),
            skipped_sectors: state.skipped,
            samples: track.2 - track.1,
        };
        (ripper.events)(RipEvent::Track {
            report: result.clone(),
        });
        report.tracks.push(result);
    }
    Ok(report)
}

/// Rips the selected tracks. On error or cancellation all outputs are discarded.
pub fn rip(
    reader: &mut dyn DiscReader,
    options: &RipOptions,
    database: Option<&dyn VerificationDb>,
    output: &mut dyn RipOutput,
    cancel: &AtomicBool,
    events: &mut dyn FnMut(RipEvent),
) -> Result<RipReport> {
    let toc = reader.info().toc.clone();
    let layout = AudioLayout::new(&toc);
    let mut indices: Vec<usize> = options
        .tracks
        .iter()
        .filter_map(|&n| layout.index_of(n))
        .collect();
    indices.sort_unstable();
    indices.dedup();
    if indices.is_empty() {
        return Err(Error::NoAudio);
    }
    let audio = toc.audio_range();
    let spp = SAMPLES_PER_SECTOR as i64;
    let mut outputs = BTreeMap::new();

    let result = std::thread::scope(|scope| {
        let lookup = database.map(|db| {
            let toc = toc.clone();
            scope.spawn(move || db.lookup(&toc))
        });
        let mut ripper = Ripper {
            span: Span {
                reader,
                cancel,
                audio: i64::from(audio.start) * spp..i64::from(audio.end) * spp,
                offset: i64::from(options.read_offset),
            },
            layout,
            output,
            outputs: &mut outputs,
            events: &mut *events,
            entries: Vec::new(),
        };
        run(&mut ripper, &indices, options, lookup)
    });

    let result = result.and_then(|report| {
        for &number in outputs.keys() {
            events(RipEvent::Progress {
                track: number,
                stage: RipStage::Finishing,
                fraction: 0.0,
            });
        }
        while let Some((number, out)) = outputs.pop_first() {
            out.wait()?;
            events(RipEvent::Progress {
                track: number,
                stage: RipStage::Finishing,
                fraction: 1.0,
            });
        }
        Ok(report)
    });
    if result.is_err() {
        for (_, out) in std::mem::take(&mut outputs) {
            out.discard();
        }
    }
    result
}

//! Turning staged tracks and chapters into finished files, and previews.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

use super::analyze::{LoudnessMeter, SilenceDetector, apply_gain, gain_for};
use super::chapters::{self, Chapter, Segment};
use super::{BookOutput, BookProject, BookStore, require_file};
use crate::disc::{BYTES_PER_SAMPLE, SAMPLE_RATE};
use crate::encode::{AudioFormat, ChapterMark, Decoder, Ffmpeg, ffmetadata};
use crate::error::{Error, Result};
use crate::settings::Settings;
use crate::tag::{self, Tags, template};

const CHUNK: usize = 64 * 1024;
const MIN_CHAPTER: u64 = 10 * SAMPLE_RATE as u64;

fn seconds(samples: u64) -> f64 {
    samples as f64 / f64::from(SAMPLE_RATE)
}

fn samples(seconds: f64) -> u64 {
    (seconds.max(0.0) * f64::from(SAMPLE_RATE)).round() as u64
}

/// Reads segments in order, reusing the decoder while moving forward in a track.
struct SegmentReader<'a> {
    books: &'a BookStore,
    id: &'a str,
    ffmpeg: &'a Ffmpeg,
    open: Option<(u32, u8, u64, Decoder)>,
    buffer: Vec<u8>,
}

impl<'a> SegmentReader<'a> {
    fn new(books: &'a BookStore, id: &'a str, ffmpeg: &'a Ffmpeg) -> Self {
        SegmentReader {
            books,
            id,
            ffmpeg,
            open: None,
            buffer: vec![0; CHUNK],
        }
    }

    /// Passes the segment's audio to `sink` in blocks of whole samples.
    fn read(
        &mut self,
        segment: &Segment,
        sink: &mut dyn FnMut(&mut [u8]) -> Result<()>,
    ) -> Result<()> {
        let reusable = self.open.as_ref().is_some_and(|(d, t, at, _)| {
            (*d, *t) == (segment.disc, segment.track) && *at <= segment.start
        });
        if !reusable {
            let path = self.books.track_path(self.id, segment.disc, segment.track);
            require_file(&path)?;
            let decoder = self.ffmpeg.decoder_at(&path, seconds(segment.start))?;
            self.open = Some((segment.disc, segment.track, segment.start, decoder));
        }
        let Some((_, _, position, decoder)) = &mut self.open else {
            unreachable!("opened above");
        };
        while *position < segment.end {
            let ahead = segment.start.saturating_sub(*position);
            let wanted = if ahead > 0 {
                ahead
            } else {
                segment.end - *position
            };
            let size = (wanted.saturating_mul(BYTES_PER_SAMPLE as u64)).min(CHUNK as u64) as usize;
            let buffer = &mut self.buffer[..size];
            let mut filled = 0;
            while filled < size {
                match decoder.read(&mut buffer[filled..])? {
                    0 => break,
                    n => filled += n,
                }
            }
            if filled < size {
                // A short file is padded so chapter times stay correct.
                buffer[filled..].fill(0);
            }
            *position += (size / BYTES_PER_SAMPLE) as u64;
            if ahead == 0 {
                sink(buffer)?;
            }
        }
        Ok(())
    }
}

/// Volume gain per disc, measuring discs not yet measured.
fn disc_gains(
    books: &BookStore,
    project: &mut BookProject,
    ffmpeg: &Ffmpeg,
    settings: &Settings,
    discs: &[u32],
    cancel: &AtomicBool,
) -> Result<impl Fn(u32) -> f64 + use<>> {
    if settings.level_volume {
        let mut measured = false;
        let id = project.id.clone();
        for disc in project
            .discs
            .iter_mut()
            .filter(|d| discs.contains(&d.number))
        {
            if disc.loudness.is_some() {
                continue;
            }
            let mut meter = LoudnessMeter::default();
            for track in disc.tracks.iter().filter(|t| t.status.is_some()) {
                if cancel.load(Ordering::Relaxed) {
                    return Err(Error::Cancelled);
                }
                let path = books.track_path(&id, disc.number, track.number);
                require_file(&path)?;
                let mut decoder = ffmpeg.decoder(&path)?;
                let mut buffer = vec![0; CHUNK];
                let mut kept = 0;
                loop {
                    let n = decoder.read(&mut buffer[kept..])?;
                    if n == 0 {
                        break;
                    }
                    let whole = (kept + n) / BYTES_PER_SAMPLE * BYTES_PER_SAMPLE;
                    meter.push(&buffer[..whole]);
                    buffer.copy_within(whole..kept + n, 0);
                    kept = kept + n - whole;
                }
                decoder.finish()?;
            }
            disc.loudness = meter.integrated();
            measured = true;
        }
        if measured {
            books.save(project)?;
        }
    }
    let target = settings.target_lufs;
    let gains: Vec<(u32, f64)> = project
        .discs
        .iter()
        .map(|d| {
            let gain = if settings.level_volume {
                gain_for(d.loudness, target)
            } else {
                1.0
            };
            (d.number, gain)
        })
        .collect();
    Ok(move |disc| {
        gains
            .iter()
            .find(|(n, _)| *n == disc)
            .map_or(1.0, |(_, g)| *g)
    })
}

fn silences_in(
    books: &BookStore,
    id: &str,
    ffmpeg: &Ffmpeg,
    chapter: &Chapter,
    threshold_db: f64,
    min_seconds: f64,
) -> Result<Vec<std::ops::Range<u64>>> {
    let mut detector = SilenceDetector::new(threshold_db, min_seconds);
    let mut reader = SegmentReader::new(books, id, ffmpeg);
    for segment in &chapter.segments {
        reader.read(segment, &mut |pcm| {
            detector.push(pcm);
            Ok(())
        })?;
    }
    Ok(detector.finish())
}

/// Merges the chapters either side of the change from disc `disc` to the next
/// one, unless there is a pause between them.
pub(crate) fn join_across(
    books: &BookStore,
    project: &mut BookProject,
    ffmpeg: &Ffmpeg,
    settings: &Settings,
    disc: u32,
) -> Result<()> {
    let complete = |n| project.disc(n).is_some_and(|d| d.is_complete());
    if disc == 0 || !complete(disc) || !complete(disc + 1) {
        return Ok(());
    }
    let Some(index) = chapters::disc_boundary(&project.chapters, disc) else {
        return Ok(());
    };
    let (Some(&last), Some(&first)) = (
        project.chapters[index].segments.last(),
        project.chapters[index + 1].segments.first(),
    ) else {
        return Ok(());
    };
    // Only a boundary between whole tracks is a disc change.
    let lengths = super::track_lengths(project);
    if lengths.get(&(last.disc, last.track)) != Some(&last.end) || first.start != 0 {
        return Ok(());
    }
    let window = samples(3.0);
    let tail = Segment {
        start: last.end.saturating_sub(window).max(last.start),
        ..last
    };
    let head = Segment {
        end: (first.start + window).min(first.end),
        ..first
    };
    let threshold = settings.silence_db;
    let mut reader = SegmentReader::new(books, &project.id, ffmpeg);
    let mut pause = 0;
    let mut measure = |segment: Segment, trailing: bool| -> Result<()> {
        let mut detector = SilenceDetector::new(threshold, 0.1);
        reader.read(&segment, &mut |pcm| {
            detector.push(pcm);
            Ok(())
        })?;
        let found = detector.finish();
        let length = segment.len();
        let quiet = if trailing {
            found.last().filter(|r| r.end + samples(0.1) >= length)
        } else {
            found.first().filter(|r| r.start == 0)
        };
        pause += quiet.map_or(0, |r| r.end - r.start);
        Ok(())
    };
    measure(tail, true)?;
    measure(head, false)?;
    if pause < samples(1.0) {
        chapters::merge(&mut project.chapters, index)?;
    }
    Ok(())
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ChapterOp {
    Rename {
        index: usize,
        title: String,
    },
    Merge {
        index: usize,
    },
    /// `seconds` from the start of the chapter.
    Split {
        index: usize,
        seconds: f64,
    },
    /// Split one chapter at its pauses.
    SplitSilence {
        index: usize,
    },
    /// Rebuild every chapter from the pauses in the whole book.
    FromSilence,
    /// One chapter per ripped track.
    PerTrack,
    JoinDiscs,
}

pub fn apply_chapter_op(
    books: &BookStore,
    project: &mut BookProject,
    ffmpeg: &Ffmpeg,
    settings: &Settings,
    op: ChapterOp,
) -> Result<()> {
    let no_pauses = || Error::other("No pauses long enough were found");
    match op {
        ChapterOp::Rename { index, title } => {
            chapters::rename(&mut project.chapters, index, &title)?
        }
        ChapterOp::Merge { index } => chapters::merge(&mut project.chapters, index)?,
        ChapterOp::Split { index, seconds } => {
            chapters::split(&mut project.chapters, index, &[samples(seconds)])?
        }
        ChapterOp::SplitSilence { index } => {
            let chapter = project
                .chapters
                .get(index)
                .ok_or_else(|| Error::other("That chapter does not exist"))?;
            let silences = silences_in(
                books,
                &project.id,
                ffmpeg,
                chapter,
                settings.silence_db,
                settings.silence_seconds,
            )?;
            let cuts = chapters::cuts_from_silences(&silences, chapter.len(), MIN_CHAPTER);
            if cuts.is_empty() {
                return Err(no_pauses());
            }
            chapters::split(&mut project.chapters, index, &cuts)?;
        }
        ChapterOp::FromSilence => {
            if project.chapters.is_empty() {
                return Err(Error::other("Rip a disc first"));
            }
            let whole = chapters::whole(&project.chapters);
            let silences = silences_in(
                books,
                &project.id,
                ffmpeg,
                &whole,
                settings.silence_db,
                settings.silence_seconds,
            )?;
            let cuts = chapters::cuts_from_silences(&silences, whole.len(), MIN_CHAPTER);
            if cuts.is_empty() {
                return Err(no_pauses());
            }
            let mut rebuilt = vec![whole];
            chapters::split(&mut rebuilt, 0, &cuts)?;
            project.chapters = rebuilt;
        }
        ChapterOp::PerTrack => {
            let mut rebuilt = Vec::new();
            for disc in &project.discs {
                for track in disc.tracks.iter().filter(|t| t.status.is_some()) {
                    chapters::insert_track(&mut rebuilt, disc.number, track.number, track.samples);
                }
            }
            project.chapters = rebuilt;
        }
        ChapterOp::JoinDiscs => {
            let numbers: Vec<u32> = project.discs.iter().map(|d| d.number).collect();
            for number in numbers {
                join_across(books, project, ffmpeg, settings, number)?;
            }
        }
    }
    books.save(project)
}

fn wav(pcm: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(44 + pcm.len());
    let rate = SAMPLE_RATE;
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + pcm.len() as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    for value in [16u32, 0x0002_0001, rate, rate * 4, 0x0010_0004] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    out.extend_from_slice(pcm);
    out
}

/// WAV audio around a point of the book, `offset` seconds into `chapter`, with
/// `radius` seconds either side, leveled as it will be exported.
pub fn preview(
    books: &BookStore,
    project: &mut BookProject,
    ffmpeg: &Ffmpeg,
    settings: &Settings,
    chapter: usize,
    offset: f64,
    radius: f64,
) -> Result<Vec<u8>> {
    let before: u64 = project
        .chapters
        .get(..chapter)
        .ok_or_else(|| Error::other("That chapter does not exist"))?
        .iter()
        .map(Chapter::len)
        .sum();
    let position = before + samples(offset);
    let radius = samples(radius.clamp(0.5, 30.0));
    let window = position.saturating_sub(radius)..position + radius;

    let mut pieces = Vec::new();
    let mut at = 0;
    for segment in project.chapters.iter().flat_map(|c| &c.segments) {
        let end = at + segment.len();
        let from = window.start.max(at);
        let to = window.end.min(end);
        if from < to {
            pieces.push(Segment {
                start: segment.start + (from - at),
                end: segment.start + (to - at),
                ..*segment
            });
        }
        at = end;
    }
    let discs: Vec<u32> = pieces.iter().map(|p| p.disc).collect();
    let cancel = AtomicBool::new(false);
    let gain = disc_gains(books, project, ffmpeg, settings, &discs, &cancel)?;
    let mut pcm = Vec::new();
    let mut reader = SegmentReader::new(books, &project.id, ffmpeg);
    for piece in &pieces {
        let g = gain(piece.disc);
        reader.read(piece, &mut |block| {
            apply_gain(block, g);
            pcm.extend_from_slice(block);
            Ok(())
        })?;
    }
    Ok(wav(&pcm))
}

pub struct ExportContext<'a> {
    pub settings: &'a Settings,
    pub output_dir: &'a Path,
    pub ffmpeg: &'a Ffmpeg,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportResult {
    pub files: Vec<PathBuf>,
    pub directory: PathBuf,
    pub warnings: Vec<String>,
}

fn values(project: &BookProject) -> template::Values {
    let info = &project.info;
    template::Values {
        album_artist: info.author.clone(),
        artist: info.author.clone(),
        album: info.title.clone(),
        year: info.year,
        genre: info.genre.clone(),
        title: info.title.clone(),
        author: info.author.clone(),
        narrator: info.narrator.clone(),
        series: info.series.clone(),
        series_num: info.series_number.clone(),
        composer: info.narrator.clone(),
        ..template::Values::default()
    }
}

fn tags(project: &BookProject) -> Tags {
    let info = &project.info;
    let mut comment = Vec::new();
    if !info.narrator.is_empty() {
        comment.push(format!("Read by {}", info.narrator));
    }
    if !info.series.is_empty() {
        let number = if info.series_number.is_empty() {
            String::new()
        } else {
            format!(", book {}", info.series_number)
        };
        comment.push(format!("{}{number}", info.series));
    }
    Tags {
        title: info.title.clone(),
        artist: info.author.clone(),
        album: info.title.clone(),
        album_artist: info.author.clone(),
        year: info.year,
        genre: info.genre.clone(),
        composer: info.narrator.clone(),
        comment: comment.join(". "),
        audiobook: true,
        ..Tags::default()
    }
}

/// The chapter file paths, moving to a "(2)" folder instead of overwriting.
fn mp3_paths(
    settings: &Settings,
    output_dir: &Path,
    project: &BookProject,
) -> Result<Vec<PathBuf>> {
    let mut relative = Vec::new();
    // Long books have 100+ files, which must still sort by name.
    let width = project.chapters.len().to_string().len();
    for (i, chapter) in project.chapters.iter().enumerate() {
        let mut v = values(project);
        v.track_width = width;
        v.track = Some(i as u32 + 1);
        v.chapter.clone_from(&chapter.title);
        relative.push(template::render(&settings.book_mp3_template, &v).map_err(Error::other)?);
    }
    let mut suffix = 1;
    loop {
        let mut used = std::collections::HashSet::new();
        let mut paths = Vec::new();
        let mut taken = false;
        for rel in &relative {
            let folder = rel.parent().filter(|p| !p.as_os_str().is_empty());
            let mut base = output_dir.join(rel);
            if let (Some(folder), true) = (folder, suffix > 1) {
                let mut name = folder.file_name().unwrap_or_default().to_os_string();
                name.push(format!(" ({suffix})"));
                base = output_dir
                    .join(folder.with_file_name(name))
                    .join(rel.file_name().unwrap_or_default());
            }
            let path = template::unique_path(&base, "mp3", |p| used.contains(p));
            if path.exists() {
                if folder.is_some() {
                    taken = true;
                    break;
                }
                let path = template::unique_path(&base, "mp3", |p| p.exists() || used.contains(p));
                used.insert(path.clone());
                paths.push(path);
                continue;
            }
            used.insert(path.clone());
            paths.push(path);
        }
        if !taken {
            return Ok(paths);
        }
        suffix += 1;
    }
}

/// Writes the finished book.
pub fn export(
    books: &BookStore,
    project: &mut BookProject,
    ctx: &ExportContext<'_>,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(f32),
) -> Result<ExportResult> {
    let total: u64 = project.chapters.iter().map(Chapter::len).sum();
    if total == 0 {
        return Err(Error::other("Rip at least one disc first"));
    }
    let mut warnings = Vec::new();
    let expected = project.info.disc_total;
    let complete = project.discs.iter().filter(|d| d.is_complete()).count() as u32;
    if expected > 0 && complete < expected {
        warnings.push(format!("Only {complete} of {expected} discs are included."));
    }
    let discs: Vec<u32> = project.discs.iter().map(|d| d.number).collect();
    let gain = disc_gains(books, project, ctx.ffmpeg, ctx.settings, &discs, cancel)?;
    let cover = books.cover(project);
    let embed = cover.as_ref().filter(|_| ctx.settings.embed_cover);
    let id = project.id.clone();
    let mut reader = SegmentReader::new(books, &id, ctx.ffmpeg);
    let mut done = 0u64;
    let mut write_chapter =
        |chapter: &Chapter, encoder: &mut crate::encode::Encoder| -> Result<()> {
            for segment in &chapter.segments {
                let g = gain(segment.disc);
                reader.read(segment, &mut |block| {
                    if cancel.load(Ordering::Relaxed) {
                        return Err(Error::Cancelled);
                    }
                    apply_gain(block, g);
                    encoder.write_pcm(block)?;
                    done += (block.len() / BYTES_PER_SAMPLE) as u64;
                    progress((done as f64 / total as f64) as f32);
                    Ok(())
                })?;
            }
            Ok(())
        };

    let files = match project.info.output {
        BookOutput::M4b => {
            let base = ctx.output_dir.join(
                template::render(&ctx.settings.book_template, &values(project))
                    .map_err(Error::other)?,
            );
            let path = template::unique_path(&base, "m4b", Path::exists);
            let mut start = 0;
            let marks: Vec<ChapterMark> = project
                .chapters
                .iter()
                .map(|c| {
                    let mark = ChapterMark {
                        title: c.title.clone(),
                        start,
                        end: start + c.len(),
                    };
                    start = mark.end;
                    mark
                })
                .collect();
            let chapter_file = books.dir(&id).join("chapters.txt");
            std::fs::write(&chapter_file, ffmetadata(&marks))
                .map_err(Error::file(&chapter_file))?;
            let codec = AudioFormat::M4b.args(&ctx.settings.quality);
            let mut encoder = ctx.ffmpeg.encoder(&path, &codec, Some(&chapter_file))?;
            for chapter in &project.chapters {
                write_chapter(chapter, &mut encoder)?;
            }
            encoder.finish()?;
            let _ = std::fs::remove_file(&chapter_file);
            if let Err(e) = tag::write(&path, &tags(project), embed) {
                warnings.push(e.to_string());
            }
            vec![path]
        }
        BookOutput::Mp3 => {
            let paths = mp3_paths(ctx.settings, ctx.output_dir, project)?;
            let codec = AudioFormat::Mp3.args(&ctx.settings.quality);
            let count = project.chapters.len() as u32;
            for (i, (chapter, path)) in project.chapters.iter().zip(&paths).enumerate() {
                let mut encoder = ctx.ffmpeg.encoder(path, &codec, None)?;
                write_chapter(chapter, &mut encoder)?;
                encoder.finish()?;
                let mut t = tags(project);
                t.title.clone_from(&chapter.title);
                t.track = Some(i as u32 + 1);
                t.track_total = Some(count);
                if let Err(e) = tag::write(path, &t, embed) {
                    warnings.push(e.to_string());
                }
            }
            paths
        }
    };
    let directory = files
        .first()
        .and_then(|f| f.parent())
        .unwrap_or(ctx.output_dir)
        .to_path_buf();
    if project.info.output == BookOutput::Mp3
        && ctx.settings.folder_image
        && let Some(cover) = &cover
    {
        let path = directory.join(format!("cover.{}", cover.extension()));
        if let Err(e) = std::fs::write(&path, &cover.data) {
            warnings.push(format!("{}: {e}", path.display()));
        }
    }
    project.exported.clone_from(&files);
    books.save(project)?;
    Ok(ExportResult {
        files,
        directory,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_of_long_books_sort_by_name() {
        let mut project = BookProject::default();
        project.info.title = "Long".into();
        project.info.author = "Author".into();
        for track in 1..=100 {
            chapters::insert_track(&mut project.chapters, 1, track, 44_100);
        }
        let paths = mp3_paths(&Settings::default(), Path::new("out"), &project).unwrap();
        let name = |i: usize| paths[i].file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(name(0), "001 - Chapter 1.mp3");
        assert_eq!(name(99), "100 - Chapter 100.mp3");
    }
}

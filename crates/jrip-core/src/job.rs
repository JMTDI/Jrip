//! The main flow for one music disc: read, encode, tag, file and eject.

use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use serde::Serialize;

use crate::disc::{BYTES_PER_SAMPLE, DriveProvider};
use crate::encode::{AudioFormat, ChapterMark, Ffmpeg, ffmetadata};
use crate::error::{Error, Result};
use crate::model::AlbumMetadata;
use crate::rip::verify::VerificationDb;
use crate::rip::{RipEvent, RipOptions, RipOutput, RipReport, RipStage, TrackOutput, rip};
use crate::settings::Settings;
use crate::tag::{self, Cover, template};

#[derive(Debug, Clone, Default)]
pub struct AlbumJob {
    pub metadata: AlbumMetadata,
    pub cover: Option<Cover>,
    /// Audio track numbers; empty means all.
    pub tracks: Vec<u8>,
    /// Overwrite these files instead of creating new ones (retrying problem tracks).
    pub replace: BTreeMap<u8, PathBuf>,
}

pub struct JobContext<'a> {
    pub settings: &'a Settings,
    pub output_dir: &'a Path,
    pub ffmpeg: &'a Ffmpeg,
    pub database: Option<&'a dyn VerificationDb>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobResult {
    pub disc_id: String,
    pub report: RipReport,
    /// For M4B every track maps to the same file.
    pub files: BTreeMap<u8, PathBuf>,
    pub directory: PathBuf,
    pub seconds: f64,
    pub warnings: Vec<String>,
    pub ejected: bool,
}

/// Ejects after a rip; a failure is only a warning.
pub(crate) fn eject_after(
    provider: &dyn DriveProvider,
    drive: &str,
    settings: &Settings,
    warnings: &mut Vec<String>,
) -> bool {
    if !settings.eject_after {
        return false;
    }
    match provider.eject(drive) {
        Ok(()) => true,
        Err(e) => {
            warnings.push(format!("Could not eject: {e}"));
            false
        }
    }
}

/// Relative paths for the tracks, numbered "(2)" if the album folder is taken.
fn plan_paths(
    settings: &Settings,
    output_dir: &Path,
    metadata: &AlbumMetadata,
    tracks: &[u8],
) -> Result<BTreeMap<u8, PathBuf>> {
    let template = if metadata.compilation {
        &settings.compilation_template
    } else {
        &settings.music_template
    };
    let format = settings.format;
    let relative: Vec<(u8, PathBuf)> = tracks
        .iter()
        .map(|&n| {
            let mut path =
                template::render(template, &metadata.template_values(n)).map_err(Error::other)?;
            if format == AudioFormat::M4b {
                // One file per disc, named after the album.
                let mut name = metadata.album.clone();
                if metadata.disc_total > 1 {
                    name = format!("{name} - Disc {}", metadata.disc_number);
                }
                path.set_file_name(template::sanitize(&name));
            }
            Ok((n, path))
        })
        .collect::<Result<_>>()?;

    let mut suffix = 1;
    loop {
        let mut used = HashSet::new();
        let mut paths = BTreeMap::new();
        let mut taken = false;
        for (n, rel) in &relative {
            let folder = rel.parent().filter(|p| !p.as_os_str().is_empty());
            let mut base = output_dir.join(rel);
            if let (Some(folder), true) = (folder, suffix > 1) {
                let mut name = folder.file_name().unwrap_or_default().to_os_string();
                name.push(format!(" ({suffix})"));
                base = output_dir
                    .join(folder.with_file_name(name))
                    .join(rel.file_name().unwrap_or_default());
            }
            if format == AudioFormat::M4b
                && let Some((_, first)) = paths.first_key_value()
            {
                paths.insert(*n, PathBuf::clone(first));
                continue;
            }
            let extension = format.extension();
            let mut path = template::unique_path(&base, extension, |p| used.contains(p));
            if path.exists() {
                if folder.is_some() {
                    taken = true;
                    break;
                }
                path = template::unique_path(&base, extension, |p| p.exists() || used.contains(p));
            }
            used.insert(path.clone());
            paths.insert(*n, path);
        }
        if !taken {
            return Ok(paths);
        }
        suffix += 1;
    }
}

/// Raw audio kept on disk until the single M4B file can be written.
struct PcmFile {
    file: Option<BufWriter<File>>,
    path: PathBuf,
}

impl TrackOutput for PcmFile {
    fn write(&mut self, pcm: &[u8]) -> Result<()> {
        match &mut self.file {
            Some(f) => f.write_all(pcm).map_err(Error::file(&self.path)),
            None => Err(Error::other("track already closed")),
        }
    }

    fn close(&mut self) -> Result<()> {
        if let Some(mut f) = self.file.take() {
            f.flush().map_err(Error::file(&self.path))?;
        }
        Ok(())
    }

    fn wait(mut self: Box<Self>) -> Result<()> {
        self.close()
    }

    fn discard(self: Box<Self>) {
        let _ = std::fs::remove_file(&self.path);
    }
}

struct Outputs<'a> {
    ffmpeg: &'a Ffmpeg,
    codec: Vec<String>,
    paths: &'a BTreeMap<u8, PathBuf>,
    /// Set for M4B.
    raw_dir: Option<PathBuf>,
}

impl RipOutput for Outputs<'_> {
    fn create(&mut self, track: u8) -> Result<Box<dyn TrackOutput>> {
        if let Some(dir) = &self.raw_dir {
            let path = dir.join(format!("{track}.pcm"));
            let file = File::create(&path).map_err(Error::file(&path))?;
            return Ok(Box::new(PcmFile {
                file: Some(BufWriter::new(file)),
                path,
            }));
        }
        let path = self.paths.get(&track).ok_or(Error::NoAudio)?;
        Ok(Box::new(self.ffmpeg.encoder(path, &self.codec, None)?))
    }
}

/// Joins raw tracks into one chaptered M4B.
fn write_m4b(
    ctx: &JobContext<'_>,
    raw_dir: &Path,
    metadata: &AlbumMetadata,
    tracks: &[u8],
    path: &Path,
) -> Result<()> {
    let mut chapters = Vec::new();
    let mut start = 0;
    for &n in tracks {
        let pcm = raw_dir.join(format!("{n}.pcm"));
        let len = std::fs::metadata(&pcm).map_err(Error::file(&pcm))?.len();
        let end = start + len / BYTES_PER_SAMPLE as u64;
        chapters.push(ChapterMark {
            title: metadata
                .track(n)
                .map_or_else(|| format!("Track {n}"), |t| t.title.clone()),
            start,
            end,
        });
        start = end;
    }
    let chapter_file = raw_dir.join("chapters.txt");
    std::fs::write(&chapter_file, ffmetadata(&chapters)).map_err(Error::file(&chapter_file))?;
    let codec = AudioFormat::M4b.args(&ctx.settings.quality);
    let mut encoder = ctx.ffmpeg.encoder(path, &codec, Some(&chapter_file))?;
    let mut buf = vec![0; 1 << 16];
    for &n in tracks {
        let pcm = raw_dir.join(format!("{n}.pcm"));
        let mut file = File::open(&pcm).map_err(Error::file(&pcm))?;
        loop {
            let read = file.read(&mut buf).map_err(Error::file(&pcm))?;
            if read == 0 {
                break;
            }
            encoder.write_pcm(&buf[..read])?;
        }
    }
    encoder.finish()
}

fn remove_empty_dirs(mut dir: &Path, stop: &Path) {
    while dir != stop && dir.starts_with(stop) && std::fs::remove_dir(dir).is_ok() {
        match dir.parent() {
            Some(parent) => dir = parent,
            None => break,
        }
    }
}

/// Reads the disc in `drive`, writes tagged files and ejects.
pub fn rip_disc(
    provider: &dyn DriveProvider,
    drive: &str,
    job: &AlbumJob,
    ctx: &JobContext<'_>,
    cancel: &AtomicBool,
    events: &mut dyn FnMut(RipEvent),
) -> Result<JobResult> {
    let started = Instant::now();
    let mut reader = provider.open(drive)?;
    let disc_id = reader.info().disc_id();
    let audio = reader.info().toc.audio_track_numbers();
    let tracks: Vec<u8> = if job.tracks.is_empty() {
        audio
    } else {
        audio
            .into_iter()
            .filter(|n| job.tracks.contains(n))
            .collect()
    };
    if tracks.is_empty() {
        return Err(Error::NoAudio);
    }
    let settings = ctx.settings;
    let mut paths = plan_paths(settings, ctx.output_dir, &job.metadata, &tracks)?;
    for (n, path) in &job.replace {
        if let Some(p) = paths.get_mut(n) {
            p.clone_from(path);
        }
    }
    let first = paths.values().next().ok_or(Error::NoAudio)?;
    let directory = first.parent().unwrap_or(ctx.output_dir).to_path_buf();
    std::fs::create_dir_all(&directory).map_err(Error::file(&directory))?;

    let raw_dir =
        (settings.format == AudioFormat::M4b).then(|| directory.join(format!(".jrip-{disc_id}")));
    if let Some(dir) = &raw_dir {
        std::fs::create_dir_all(dir).map_err(Error::file(dir))?;
    }
    let mut outputs = Outputs {
        ffmpeg: ctx.ffmpeg,
        codec: settings.format.args(&settings.quality),
        paths: &paths,
        raw_dir: raw_dir.clone(),
    };
    let options = RipOptions {
        mode: settings.rip_mode,
        read_offset: settings.read_offset,
        tracks: tracks.clone(),
        expect_match: false,
    };
    let ripped = rip(
        reader.as_mut(),
        &options,
        ctx.database,
        &mut outputs,
        cancel,
        events,
    );
    // Close the device before ejecting or returning.
    drop(reader);
    let finished = ripped.and_then(|report| {
        if let (Some(dir), Some(path)) = (&raw_dir, paths.values().next()) {
            events(RipEvent::Progress {
                track: tracks[0],
                stage: RipStage::Finishing,
                fraction: 0.0,
            });
            write_m4b(ctx, dir, &job.metadata, &tracks, path)?;
        }
        Ok(report)
    });
    if let Some(dir) = &raw_dir {
        let _ = std::fs::remove_dir_all(dir);
    }
    let report = match finished {
        Ok(report) => report,
        Err(e) => {
            remove_empty_dirs(&directory, ctx.output_dir);
            return Err(e);
        }
    };

    let mut warnings = Vec::new();
    let cover = job.cover.as_ref().filter(|_| settings.embed_cover);
    let mut tagged = HashSet::new();
    for (&n, path) in &paths {
        events(RipEvent::Progress {
            track: n,
            stage: RipStage::Finishing,
            fraction: 0.5,
        });
        if !tagged.insert(path.clone()) {
            continue;
        }
        let mut tags = job.metadata.tags(n);
        if settings.format == AudioFormat::M4b {
            tags.title.clone_from(&tags.album);
            tags.artist.clone_from(&tags.album_artist);
            tags.track = None;
            tags.track_total = None;
        }
        if let Err(e) = tag::write(path, &tags, cover) {
            warnings.push(e.to_string());
        }
    }
    if let Some(cover) = job.cover.as_ref().filter(|_| settings.folder_image) {
        let path = directory.join(format!("cover.{}", cover.extension()));
        if let Err(e) = std::fs::write(&path, &cover.data) {
            warnings.push(format!("{}: {e}", path.display()));
        }
    }
    let ejected = eject_after(provider, drive, settings, &mut warnings);
    Ok(JobResult {
        disc_id,
        report,
        files: paths,
        directory,
        seconds: started.elapsed().as_secs_f64(),
        warnings,
        ejected,
    })
}

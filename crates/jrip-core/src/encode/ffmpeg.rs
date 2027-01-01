//! Running FFmpeg as a separate process.

use std::ffi::OsStr;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::thread::{self, JoinHandle};

use crate::error::{Error, Result};
use crate::rip::TrackOutput;

#[cfg(target_os = "windows")]
const BUNDLED_NAME: &str = "jrip-ffmpeg.exe";
#[cfg(not(target_os = "windows"))]
const BUNDLED_NAME: &str = "jrip-ffmpeg";

/// Queued blocks before the reader waits for the encoder (about 15 MB).
const QUEUE: usize = 256;

const RAW_INPUT: [&str; 6] = ["-f", "s16le", "-ar", "44100", "-ch_layout", "stereo"];

#[derive(Debug, Clone)]
pub struct Ffmpeg {
    path: PathBuf,
}

impl Ffmpeg {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Ffmpeg { path: path.into() }
    }

    /// Finds the configured, bundled or system FFmpeg, and checks that it runs.
    pub fn locate(configured: Option<&Path>, dirs: &[PathBuf]) -> Result<Self> {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf));
        let candidates = configured
            .map(Path::to_path_buf)
            .into_iter()
            .chain(std::env::var_os("JRIP_FFMPEG").map(PathBuf::from))
            .chain(
                dirs.iter()
                    .chain(exe_dir.iter())
                    .map(|d| d.join(BUNDLED_NAME))
                    .filter(|p| p.is_file()),
            )
            .chain(std::iter::once(PathBuf::from("ffmpeg")));
        let mut last_error = String::new();
        for path in candidates {
            let ffmpeg = Ffmpeg { path };
            match ffmpeg.version() {
                Ok(_) => return Ok(ffmpeg),
                Err(e) => last_error = e.to_string(),
            }
        }
        Err(Error::Ffmpeg(format!(
            "not found. Install Jrip again or install FFmpeg. ({last_error})"
        )))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn command(&self) -> Command {
        let mut command = Command::new(&self.path);
        command.args(["-hide_banner", "-loglevel", "error", "-nostats"]);
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        command
    }

    pub fn version(&self) -> Result<String> {
        let mut command = self.command();
        command.arg("-version");
        let output = command
            .stdin(Stdio::null())
            .output()
            .map_err(Error::file(&self.path))?;
        if !output.status.success() {
            return Err(Error::Ffmpeg(format!("{} failed", self.path.display())));
        }
        Ok(String::from_utf8_lossy(&output.stdout)
            .lines()
            .next()
            .unwrap_or_default()
            .to_string())
    }

    /// Starts encoding 44.1 kHz stereo PCM into `path`.
    ///
    /// `metadata` is an FFMETADATA file whose tags and chapters are copied.
    pub fn encoder(
        &self,
        path: &Path,
        codec_args: &[String],
        metadata: Option<&Path>,
    ) -> Result<Encoder> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(Error::file(parent))?;
        }
        let part = part_path(path);
        let mut command = self.command();
        command.arg("-y").args(RAW_INPUT).args(["-i", "pipe:0"]);
        if let Some(metadata) = metadata {
            command
                .args(["-f", "ffmetadata", "-i"])
                .arg(metadata)
                .args(["-map", "0:a", "-map_metadata", "1", "-map_chapters", "1"]);
        }
        command
            .args(codec_args)
            .arg(&part)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let mut child = command.spawn().map_err(Error::file(&self.path))?;
        let mut stdin = child.stdin.take().expect("stdin is piped");
        let stderr = collect(child.stderr.take().expect("stderr is piped"));
        let (sender, receiver) = sync_channel::<Vec<u8>>(QUEUE);
        let feeder = thread::spawn(move || {
            for block in receiver {
                stdin.write_all(&block)?;
            }
            stdin.flush()
        });
        Ok(Encoder {
            child: Some(child),
            sender: Some(sender),
            feeder: Some(feeder),
            stderr: Some(stderr),
            part,
            path: path.to_path_buf(),
        })
    }

    /// Decodes any audio file to 44.1 kHz stereo signed 16-bit PCM.
    pub fn decoder(&self, path: impl AsRef<OsStr>) -> Result<Decoder> {
        self.decoder_at(path, 0.0)
    }

    /// Like [`Ffmpeg::decoder`], starting `start` seconds into the file.
    pub fn decoder_at(&self, path: impl AsRef<OsStr>, start: f64) -> Result<Decoder> {
        let mut command = self.command();
        if start > 0.0 {
            command.args(["-ss", &format!("{start:.6}")]);
        }
        command
            .arg("-i")
            .arg(path.as_ref())
            .args(["-vn", "-map", "0:a:0", "-ac", "2", "-ar", "44100"])
            .args(["-c:a", "pcm_s16le", "-f", "s16le", "pipe:1"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().map_err(Error::file(&self.path))?;
        let stdout = child.stdout.take().expect("stdout is piped");
        let stderr = collect(child.stderr.take().expect("stderr is piped"));
        Ok(Decoder {
            child,
            stdout,
            stderr: Some(stderr),
        })
    }
}

fn part_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".part");
    PathBuf::from(name)
}

/// Drains a stream on a thread, keeping the last few kilobytes.
fn collect(mut stream: impl Read + Send + 'static) -> JoinHandle<String> {
    thread::spawn(move || {
        let mut kept = Vec::new();
        let mut buf = [0; 4096];
        while let Ok(n) = stream.read(&mut buf) {
            if n == 0 {
                break;
            }
            kept.extend_from_slice(&buf[..n]);
            if kept.len() > 4096 {
                kept.drain(..kept.len() - 4096);
            }
        }
        String::from_utf8_lossy(&kept).trim().to_string()
    })
}

pub struct Encoder {
    child: Option<Child>,
    sender: Option<SyncSender<Vec<u8>>>,
    feeder: Option<JoinHandle<std::io::Result<()>>>,
    stderr: Option<JoinHandle<String>>,
    part: PathBuf,
    path: PathBuf,
}

impl Encoder {
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn error_text(&mut self) -> String {
        self.stderr
            .take()
            .and_then(|h| h.join().ok())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "encoding failed".into())
    }

    fn kill(&mut self) {
        self.sender = None;
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(feeder) = self.feeder.take() {
            let _ = feeder.join();
        }
        let _ = std::fs::remove_file(&self.part);
    }

    pub fn write_pcm(&mut self, data: &[u8]) -> Result<()> {
        let sent = self
            .sender
            .as_ref()
            .is_some_and(|s| s.send(data.to_vec()).is_ok());
        if sent {
            Ok(())
        } else {
            let message = self.error_text();
            self.kill();
            Err(Error::Ffmpeg(message))
        }
    }

    pub fn finish(&mut self) -> Result<()> {
        self.sender = None;
        let Some(mut child) = self.child.take() else {
            return Err(Error::Ffmpeg("encoder already stopped".into()));
        };
        let fed = self.feeder.take().map(JoinHandle::join);
        let status = child.wait().map_err(Error::file(&self.part))?;
        let message = self.error_text();
        if !status.success() || !matches!(fed, Some(Ok(Ok(())))) {
            let _ = std::fs::remove_file(&self.part);
            return Err(Error::Ffmpeg(message));
        }
        std::fs::rename(&self.part, &self.path).map_err(Error::file(&self.path))
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        if self.child.is_some() {
            self.kill();
        }
    }
}

impl TrackOutput for Encoder {
    fn write(&mut self, pcm: &[u8]) -> Result<()> {
        self.write_pcm(pcm)
    }

    fn close(&mut self) -> Result<()> {
        self.sender = None;
        Ok(())
    }

    fn wait(mut self: Box<Self>) -> Result<()> {
        self.finish()
    }

    fn discard(mut self: Box<Self>) {
        self.kill();
    }
}

pub struct Decoder {
    child: Child,
    stdout: ChildStdout,
    stderr: Option<JoinHandle<String>>,
}

impl Decoder {
    /// Waits for FFmpeg after all output has been read.
    pub fn finish(mut self) -> Result<()> {
        let status = self.child.wait()?;
        if status.success() {
            Ok(())
        } else {
            let message = self
                .stderr
                .take()
                .and_then(|h| h.join().ok())
                .unwrap_or_default();
            Err(Error::Ffmpeg(message))
        }
    }

    /// Reads the whole file.
    pub fn read_all(mut self) -> Result<Vec<u8>> {
        let mut data = Vec::new();
        self.stdout.read_to_end(&mut data)?;
        self.finish()?;
        data.truncate(data.len() - data.len() % 4);
        Ok(data)
    }
}

impl Read for Decoder {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.stdout.read(buf)
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

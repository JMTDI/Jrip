use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("No disc in the drive")]
    NoDisc,
    #[error("The disc could not be read: {0}")]
    Unreadable(String),
    #[error("This disc has no audio tracks")]
    NoAudio,
    #[error("CD drive library not available: {0}")]
    DriveLibrary(String),
    #[error("Drive not found: {0}")]
    DriveNotFound(String),
    #[error("Cancelled")]
    Cancelled,
    #[error("FFmpeg: {0}")]
    Ffmpeg(String),
    #[error("Tagging {path}: {message}")]
    Tag { path: PathBuf, message: String },
    #[error("{0}")]
    Network(String),
    #[error("{path}: {source}")]
    File {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Other(String),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

impl Error {
    pub fn other(message: impl Into<String>) -> Self {
        Error::Other(message.into())
    }

    pub fn file(path: impl Into<PathBuf>) -> impl FnOnce(std::io::Error) -> Self {
        let path = path.into();
        move |source| Error::File { path, source }
    }
}

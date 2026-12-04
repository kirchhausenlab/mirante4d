use std::path::PathBuf;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AnnotationError {
    #[error("i/o error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("format error: {0}")]
    Format(#[from] m4d_format::FormatError),
    #[error("csv error: {0}")]
    Csv(#[from] csv::Error),
    #[error("tiff error: {0}")]
    Tiff(String),
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("label limit reached (65535 labels per channel)")]
    LabelOverflow,
    #[error("session directory is locked by another process")]
    SessionLocked,
}

impl AnnotationError {
    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }
}

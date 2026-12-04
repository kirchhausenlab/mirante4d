use std::path::PathBuf;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum FormatError {
    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid manifest: {0}")]
    InvalidManifest(String),
    #[error("invalid index: {0}")]
    InvalidIndex(String),
    #[error("invalid histograms: {0}")]
    InvalidHistograms(String),
    #[error("corrupt checksum at {0}")]
    ChecksumMismatch(String),
    #[error("codec error: {0}")]
    Codec(String),
    #[error("invalid brick key: {0}")]
    InvalidKey(String),
}

impl FormatError {
    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }
}

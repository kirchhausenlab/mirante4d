use std::path::PathBuf;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum PackagingError {
    #[error("i/o error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("format error: {0}")]
    Format(#[from] m4d_format::FormatError),
    #[error("unsupported source: {0}")]
    UnsupportedSource(String),
    #[error("invalid configuration: {0}")]
    InvalidConfig(String),
    #[error("tiff decode error at {path}: {message}")]
    Tiff { path: PathBuf, message: String },
    #[error("mrc error at {path}: {message}")]
    Mrc { path: PathBuf, message: String },
    #[error("packaging cancelled")]
    Cancelled,
}

impl PackagingError {
    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }
}

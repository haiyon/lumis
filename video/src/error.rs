use thiserror::Error;

#[derive(Debug, Error)]
pub enum VideoError {
    #[error("invalid input: {0}")]
    InvalidInput(String),

    #[error("unsupported format: {0}")]
    UnsupportedFormat(String),

    #[error("container probe failed: {0}")]
    Probe(String),

    #[error("missing external toolchain: {0}")]
    MissingToolchain(String),

    #[error("transcoding failed: {0}")]
    Transcode(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

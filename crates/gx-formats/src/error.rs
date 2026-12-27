use thiserror::Error;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Error)]
pub enum Error {
    #[error("{what}: offset {offset:#x} + {len:#x} exceeds data size {size:#x}")]
    OutOfBounds {
        what: &'static str,
        offset: usize,
        len: usize,
        size: usize,
    },
    #[error("lz: {0}")]
    Lz(String),
    #[error("disc: {0}")]
    Disc(String),
    #[error("coli: {0}")]
    Coli(String),
    #[error("asset: {0}")]
    Asset(String),
    #[error("gcmf: {0}")]
    Gcmf(String),
    #[error("track_segment: {0}")]
    TrackSegment(String),
    #[error("collision: {0}")]
    Collision(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("{path}: {source}")]
    Context {
        path: String,
        #[source]
        source: Box<Error>,
    },
}

impl Error {
    /// Add a structural path while preserving the underlying error.
    pub fn context(self, path: impl Into<String>) -> Self {
        Self::Context {
            path: path.into(),
            source: Box::new(self),
        }
    }
}

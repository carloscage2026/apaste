use thiserror::Error;

/// Unified error type for `apaste-core` domain, storage, media, sync, and updater operations.
#[derive(Debug, Error)]
pub enum CoreError {
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),

    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),

    #[error("json serialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("image error: {0}")]
    Image(#[from] image::ImageError),

    #[error("invalid argument: {0}")]
    InvalidArgument(String),

    #[error("not found: {0}")]
    NotFound(String),

    #[error("sync error: {0}")]
    Sync(String),

    #[error("crypto error: {0}")]
    Crypto(String),

    #[error("credential store error: {0}")]
    Credential(String),

    #[error("updater error: {0}")]
    Updater(String),

    #[error("state lock poisoned")]
    LockPoisoned,
}

pub type Result<T> = std::result::Result<T, CoreError>;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum PlatformError {
    #[error("clipboard error: {0}")]
    Clipboard(String),

    #[error("hotkey error: {0}")]
    Hotkey(String),

    #[error("tray error: {0}")]
    Tray(String),

    #[error("autostart error: {0}")]
    Autostart(String),

    #[error("platform unsupported: {0}")]
    Unsupported(String),

    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, PlatformError>;

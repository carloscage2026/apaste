//! Core domain models, SQLite/FTS5 storage, content classification, media cache,
//! Paste Stack, S3 encrypted cloud sync, and Ed25519 updater for aPaste.

pub mod classifier;
pub mod db;
pub mod engine;
pub mod error;
pub mod media;
pub mod model;
pub mod privacy;
pub mod stack;
pub mod sync;
pub mod updater;

pub use engine::{CoreEngine, resolve_default_data_dir};

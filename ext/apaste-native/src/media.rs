//! Content-addressed media storage, thumbnail generation, and orphan garbage collection.

use std::{
    collections::HashSet,
    fs,
    io::Cursor,
    path::{Component, Path, PathBuf},
};

use image::{DynamicImage, ImageFormat};
use thiserror::Error;

use crate::classifier::sha256_hex;

/// Maximum pixel dimension (width or height) for generated card thumbnails.
pub const MAX_THUMB_DIMENSION: u32 = 480;

/// Errors returned by the media store.
#[derive(Debug, Error)]
pub enum MediaError {
    /// Underlying filesystem error.
    #[error("media I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// Image decoding or encoding failure.
    #[error("image codec error: {0}")]
    Image(#[from] image::ImageError),
    /// Caller supplied invalid pixel buffer or unsafe relative path.
    #[error("invalid media input: {0}")]
    InvalidInput(String),
}

/// Manages content-addressed image blobs, thumbnails, and cached application icons.
#[derive(Debug, Clone)]
pub struct MediaStore {
    data_dir: PathBuf,
}

impl MediaStore {
    /// Creates or opens the media directory structure under `data_dir`.
    pub fn open(data_dir: impl AsRef<Path>) -> Result<Self, MediaError> {
        let root = data_dir.as_ref().to_path_buf();
        fs::create_dir_all(root.join("blobs"))?;
        fs::create_dir_all(root.join("thumbs"))?;
        fs::create_dir_all(root.join("icons"))?;
        Ok(Self { data_dir: root })
    }

    /// Saves encoded image bytes (PNG, JPEG, or WebP) and generates a `<= 480px` PNG thumbnail.
    ///
    /// Returns `(blob_rel_path, thumb_rel_path, width, height, byte_size)`.
    pub fn save_image_and_thumb(
        &self,
        bytes: &[u8],
        content_hash: &str,
    ) -> Result<(String, String, u32, u32, u64), MediaError> {
        if bytes.is_empty() {
            return Err(MediaError::InvalidInput("empty image payload".to_owned()));
        }

        let detected = image::guess_format(bytes).ok();
        let img = image::load_from_memory(bytes)?;
        let width = img.width();
        let height = img.height();

        let (ext, stored_bytes): (&str, Vec<u8>) = match detected {
            Some(ImageFormat::Png) => ("png", bytes.to_vec()),
            Some(ImageFormat::Jpeg) => ("jpg", bytes.to_vec()),
            Some(ImageFormat::WebP) => ("webp", bytes.to_vec()),
            _ => ("png", encode_png(&img)?),
        };

        let byte_size = stored_bytes.len() as u64;
        let (p1, p2) = shard_prefix(content_hash);
        let blob_rel = format!("blobs/{p1}/{p2}/{content_hash}.{ext}");
        let thumb_rel = format!("thumbs/{p1}/{p2}/{content_hash}.png");

        let blob_abs = self.resolve_rel_path(&blob_rel)?;
        if !blob_abs.exists() {
            write_atomic(&blob_abs, &stored_bytes)?;
        }

        let thumb_abs = self.resolve_rel_path(&thumb_rel)?;
        if !thumb_abs.exists() {
            let thumb_img = if width > MAX_THUMB_DIMENSION || height > MAX_THUMB_DIMENSION {
                img.thumbnail(MAX_THUMB_DIMENSION, MAX_THUMB_DIMENSION)
            } else {
                img
            };
            let thumb_bytes = encode_png(&thumb_img)?;
            write_atomic(&thumb_abs, &thumb_bytes)?;
        }

        Ok((blob_rel, thumb_rel, width, height, byte_size))
    }

    /// Caches a source application icon PNG under `<data_dir>/icons/<hash>.png`.
    pub fn save_app_icon(&self, app_id: &str, png_bytes: &[u8]) -> Result<String, MediaError> {
        if png_bytes.is_empty() {
            return Err(MediaError::InvalidInput("empty icon payload".to_owned()));
        }
        let key = sha256_hex(app_id.trim().to_ascii_lowercase().as_bytes());
        let rel = format!("icons/{}.png", &key[..24]);
        let abs = self.resolve_rel_path(&rel)?;
        if !abs.exists() {
            write_atomic(&abs, png_bytes)?;
        }
        Ok(rel)
    }

    /// Resolves a stored relative path safely inside `<data_dir>`.
    pub fn resolve_rel_path(&self, rel_path: &str) -> Result<PathBuf, MediaError> {
        let trimmed = rel_path.trim();
        if trimmed.is_empty() {
            return Err(MediaError::InvalidInput("empty relative path".to_owned()));
        }
        let rel = Path::new(trimmed);
        let mut clean = PathBuf::new();
        for comp in rel.components() {
            match comp {
                Component::Normal(part) => clean.push(part),
                Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    return Err(MediaError::InvalidInput(format!(
                        "unsafe media path: {rel_path}"
                    )));
                }
            }
        }
        Ok(self.data_dir.join(clean))
    }

    /// Reads bytes from a stored relative path inside `<data_dir>`.
    pub fn read_rel_bytes(&self, rel_path: &str) -> Result<Vec<u8>, MediaError> {
        let abs = self.resolve_rel_path(rel_path)?;
        Ok(fs::read(abs)?)
    }

    /// Deletes unreferenced files under `blobs/` and `thumbs/`, pruning empty shard directories.
    ///
    /// Returns the number of deleted files.
    pub fn cleanup_orphans(&self, referenced_paths: &HashSet<String>) -> Result<u64, MediaError> {
        let mut removed = 0u64;
        for bucket in ["blobs", "thumbs"] {
            let root = self.data_dir.join(bucket);
            if !root.exists() {
                continue;
            }
            removed += self.sweep_dir(&root, referenced_paths)?;
        }
        Ok(removed)
    }

    fn sweep_dir(&self, dir: &Path, referenced_paths: &HashSet<String>) -> Result<u64, MediaError> {
        let mut removed = 0u64;
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.is_dir() {
                removed += self.sweep_dir(&path, referenced_paths)?;
                if fs::read_dir(&path)?.next().is_none() {
                    let _ = fs::remove_dir(&path);
                }
            } else if path.is_file()
                && let Ok(rel) = path.strip_prefix(&self.data_dir)
            {
                let normalized = normalize_rel_path(rel);
                if !referenced_paths.contains(&normalized) {
                    fs::remove_file(&path)?;
                    removed += 1;
                }
            }
        }
        Ok(removed)
    }
}

fn shard_prefix(content_hash: &str) -> (&str, &str) {
    if content_hash.len() >= 4 && content_hash.is_ascii() {
        (&content_hash[0..2], &content_hash[2..4])
    } else {
        ("00", "00")
    }
}

fn normalize_rel_path(rel: &Path) -> String {
    rel.components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn encode_png(img: &DynamicImage) -> Result<Vec<u8>, MediaError> {
    let mut cursor = Cursor::new(Vec::new());
    img.write_to(&mut cursor, ImageFormat::Png)?;
    Ok(cursor.into_inner())
}

fn write_atomic(target: &Path, bytes: &[u8]) -> Result<(), MediaError> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp_name = format!(
        ".tmp_{}_{}",
        std::process::id(),
        target
            .file_name()
            .map_or_else(|| "file".to_owned(), |n| n.to_string_lossy().into_owned())
    );
    let tmp_path = target.with_file_name(tmp_name);
    fs::write(&tmp_path, bytes)?;
    fs::rename(&tmp_path, target)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgba};
    use tempfile::tempdir;

    fn make_test_png(width: u32, height: u32) -> Vec<u8> {
        let img: ImageBuffer<Rgba<u8>, Vec<u8>> = ImageBuffer::from_fn(width, height, |x, y| {
            Rgba([(x % 255) as u8, (y % 255) as u8, 128, 255])
        });
        let mut cursor = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(img)
            .write_to(&mut cursor, ImageFormat::Png)
            .unwrap();
        cursor.into_inner()
    }

    #[test]
    fn saves_image_generates_resized_thumbnail_and_cleans_orphans() {
        let dir = tempdir().unwrap();
        let store = MediaStore::open(dir.path()).unwrap();

        let png = make_test_png(960, 640);
        let hash1 = sha256_hex(&png);
        let (blob1, thumb1, w, h, size) = store.save_image_and_thumb(&png, &hash1).unwrap();
        assert_eq!((w, h), (960, 640));
        assert!(size > 0);
        assert!(blob1.starts_with("blobs/"));
        assert!(thumb1.starts_with("thumbs/"));

        let thumb_bytes = store.read_rel_bytes(&thumb1).unwrap();
        let thumb_img = image::load_from_memory(&thumb_bytes).unwrap();
        assert!(thumb_img.width() <= MAX_THUMB_DIMENSION);
        assert!(thumb_img.height() <= MAX_THUMB_DIMENSION);
        assert_eq!((thumb_img.width(), thumb_img.height()), (480, 320));

        // Second image will become unreferenced and should be swept by cleanup_orphans
        let png2 = make_test_png(120, 80);
        let hash2 = sha256_hex(&png2);
        let (blob2, thumb2, _, _, _) = store.save_image_and_thumb(&png2, &hash2).unwrap();

        let mut referenced = HashSet::new();
        referenced.insert(blob1.clone());
        referenced.insert(thumb1.clone());

        let removed = store.cleanup_orphans(&referenced).unwrap();
        assert_eq!(removed, 2);
        assert!(store.resolve_rel_path(&blob1).unwrap().exists());
        assert!(store.resolve_rel_path(&thumb1).unwrap().exists());
        assert!(!store.resolve_rel_path(&blob2).unwrap().exists());
        assert!(!store.resolve_rel_path(&thumb2).unwrap().exists());
    }

    #[test]
    fn rejects_path_traversal() {
        let dir = tempdir().unwrap();
        let store = MediaStore::open(dir.path()).unwrap();
        assert!(store.resolve_rel_path("../secret.txt").is_err());
        assert!(store.resolve_rel_path("/etc/passwd").is_err());
    }
}

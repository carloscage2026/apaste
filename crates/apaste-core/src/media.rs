use crate::classifier::sha256_hex;
use crate::error::{CoreError, Result};
use image::ImageFormat;
use std::collections::HashSet;
use std::fs;
use std::io::Cursor;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TMP_WRITE_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Maximum width or height for generated card thumbnails.
pub const MAX_THUMB_DIMENSION: u32 = 480;

/// Maximum width or height for cached application icons.
pub const MAX_ICON_DIMENSION: u32 = 64;

/// Saved image paths and decoded dimensions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedImage {
    pub blob_rel_path: String,
    pub thumb_rel_path: String,
    pub width: u32,
    pub height: u32,
    pub byte_size: u64,
}

/// Content-addressed media storage under `<data_dir>/{blobs,thumbs,icons}`.
#[derive(Debug, Clone)]
pub struct MediaStore {
    root: PathBuf,
}

impl MediaStore {
    pub fn new(root: PathBuf) -> Result<Self> {
        fs::create_dir_all(root.join("blobs"))?;
        fs::create_dir_all(root.join("thumbs"))?;
        fs::create_dir_all(root.join("icons"))?;
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Safely resolve a `/`-separated relative path under `root`, rejecting traversal.
    pub fn resolve_rel_path(&self, rel: &str) -> Result<PathBuf> {
        let trimmed = rel.trim();
        if trimmed.is_empty() {
            return Err(CoreError::InvalidArgument("empty media path".to_owned()));
        }
        let path = Path::new(trimmed);
        let mut clean = PathBuf::new();
        for comp in path.components() {
            match comp {
                Component::Normal(part) => clean.push(part),
                Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    return Err(CoreError::InvalidArgument(format!(
                        "unsafe media path: {trimmed}"
                    )));
                }
            }
        }
        if clean.as_os_str().is_empty() {
            return Err(CoreError::InvalidArgument("empty media path".to_owned()));
        }
        Ok(self.root.join(clean))
    }

    /// Validate, decode, and persist an image blob plus its `<=480px` PNG thumbnail.
    pub fn save_image_and_thumb(&self, bytes: &[u8], content_hash: &str) -> Result<SavedImage> {
        let clean_hash = content_hash.trim();
        if clean_hash.is_empty()
            || clean_hash.contains('/')
            || clean_hash.contains('\\')
            || clean_hash.contains("..")
        {
            return Err(CoreError::InvalidArgument(format!(
                "invalid media content_hash: {content_hash}"
            )));
        }
        let img = image::load_from_memory(bytes)?;
        let width = img.width();
        let height = img.height();

        let guessed = image::guess_format(bytes).ok();
        let (ext, blob_bytes): (&str, Vec<u8>) = match guessed {
            Some(ImageFormat::Png) => ("png", bytes.to_vec()),
            Some(ImageFormat::Jpeg) => ("jpg", bytes.to_vec()),
            Some(ImageFormat::WebP) => ("webp", bytes.to_vec()),
            _ => ("png", encode_png(&img)?),
        };

        let (p1, p2) = shard_prefix(clean_hash);
        let blob_rel = format!("blobs/{p1}/{p2}/{clean_hash}.{ext}");
        let thumb_rel = format!("thumbs/{p1}/{p2}/{clean_hash}.png");

        let blob_abs = self.resolve_rel_path(&blob_rel)?;
        if !blob_abs.exists() {
            atomic_write(&blob_abs, &blob_bytes)?;
        }

        let thumb_abs = self.resolve_rel_path(&thumb_rel)?;
        if !thumb_abs.exists() {
            let thumb_img = if width > MAX_THUMB_DIMENSION || height > MAX_THUMB_DIMENSION {
                img.thumbnail(MAX_THUMB_DIMENSION, MAX_THUMB_DIMENSION)
            } else {
                img
            };
            let thumb_bytes = encode_png(&thumb_img)?;
            atomic_write(&thumb_abs, &thumb_bytes)?;
        }

        Ok(SavedImage {
            blob_rel_path: blob_rel,
            thumb_rel_path: thumb_rel,
            width,
            height,
            byte_size: blob_bytes.len() as u64,
        })
    }

    /// Cache a source application icon (resized to `<= 64x64` PNG) keyed by lowercased app ID.
    pub fn save_app_icon(&self, app_id: &str, raw_image_bytes: &[u8]) -> Result<String> {
        let hash = sha256_hex(app_id.trim().to_ascii_lowercase().as_bytes());
        let key = &hash[..24.min(hash.len())];
        let rel = format!("icons/{key}.png");
        let abs = self.resolve_rel_path(&rel)?;
        if abs.exists() {
            return Ok(rel);
        }
        let img = image::load_from_memory(raw_image_bytes)?;
        let resized = if img.width() > MAX_ICON_DIMENSION || img.height() > MAX_ICON_DIMENSION {
            img.thumbnail(MAX_ICON_DIMENSION, MAX_ICON_DIMENSION)
        } else {
            img
        };
        let png = encode_png(&resized)?;
        atomic_write(&abs, &png)?;
        Ok(rel)
    }

    /// Read raw bytes from a relative path under `root`.
    pub fn read_bytes(&self, rel_path: &str) -> Result<Vec<u8>> {
        let abs = self.resolve_rel_path(rel_path)?;
        Ok(fs::read(abs)?)
    }

    /// Read an image blob and guarantee PNG-encoded bytes (transcoding JPEG/WebP on the fly).
    pub fn read_png_bytes(&self, rel_path: &str) -> Result<Vec<u8>> {
        let raw = self.read_bytes(rel_path)?;
        ensure_png_bytes(&raw)
    }

    /// Returns true if a relative media file exists on disk.
    pub fn exists(&self, rel_path: &str) -> bool {
        self.resolve_rel_path(rel_path)
            .map(|p| p.is_file())
            .unwrap_or(false)
    }

    /// Sweep `blobs/` and `thumbs/` deleting any file not in `referenced_rel_paths`
    /// and pruning empty shard directories bottom-up. (`icons/` is preserved.)
    pub fn cleanup_orphans(&self, referenced_rel_paths: &HashSet<String>) -> Result<u64> {
        let mut removed = 0u64;
        for dir_name in ["blobs", "thumbs"] {
            let dir = self.root.join(dir_name);
            if dir.exists() {
                removed += self.sweep_dir(&dir, referenced_rel_paths, false)?;
            }
        }
        Ok(removed)
    }

    fn sweep_dir(
        &self,
        dir: &Path,
        referenced: &HashSet<String>,
        remove_if_empty: bool,
    ) -> Result<u64> {
        let mut removed = 0u64;
        let entries = match fs::read_dir(dir) {
            Ok(e) => e,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(err) => return Err(err.into()),
        };

        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            if path.is_dir() {
                removed += self.sweep_dir(&path, referenced, true)?;
            } else if path.is_file() {
                if path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with(".tmp_"))
                {
                    continue;
                }
                let rel = path
                    .strip_prefix(&self.root)
                    .ok()
                    .map(normalize_rel_slashes)
                    .unwrap_or_default();
                if !referenced.contains(&rel) && fs::remove_file(&path).is_ok() {
                    removed += 1;
                }
            }
        }

        if remove_if_empty {
            let is_empty = fs::read_dir(dir)
                .map(|mut it| it.next().is_none())
                .unwrap_or(false);
            if is_empty {
                let _ = fs::remove_dir(dir);
            }
        }
        Ok(removed)
    }
}

/// Transcode JPEG/WebP/other supported image bytes to PNG; return PNG bytes directly.
pub fn ensure_png_bytes(raw: &[u8]) -> Result<Vec<u8>> {
    if matches!(image::guess_format(raw), Ok(ImageFormat::Png)) {
        return Ok(raw.to_vec());
    }
    let img = image::load_from_memory(raw)?;
    encode_png(&img)
}

fn encode_png(img: &image::DynamicImage) -> Result<Vec<u8>> {
    let mut cursor = Cursor::new(Vec::new());
    img.write_to(&mut cursor, ImageFormat::Png)?;
    Ok(cursor.into_inner())
}

fn shard_prefix(hash: &str) -> (&str, &str) {
    if hash.len() >= 4 && hash.is_ascii() {
        (&hash[0..2], &hash[2..4])
    } else {
        ("00", "00")
    }
}

fn atomic_write(dest: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let file_name = dest.file_name().and_then(|n| n.to_str()).unwrap_or("blob");
    let seq = TMP_WRITE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_name = format!(".tmp_{}_{}_{file_name}", std::process::id(), seq);
    let tmp_path = dest.with_file_name(tmp_name);
    fs::write(&tmp_path, bytes)?;
    if let Err(err) = fs::rename(&tmp_path, dest) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err.into());
    }
    Ok(())
}

fn normalize_rel_slashes(path: &Path) -> String {
    path.components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgba};
    use tempfile::TempDir;

    fn sample_png(w: u32, h: u32) -> Vec<u8> {
        let buf: ImageBuffer<Rgba<u8>, Vec<u8>> =
            ImageBuffer::from_pixel(w, h, Rgba([37, 99, 235, 255]));
        let dyn_img = image::DynamicImage::ImageRgba8(buf);
        encode_png(&dyn_img).unwrap()
    }

    #[test]
    fn saves_image_thumb_and_cleans_orphans() {
        let tmp = TempDir::new().unwrap();
        let store = MediaStore::new(tmp.path().to_path_buf()).unwrap();
        let png = sample_png(960, 480);
        let hash = sha256_hex(&png);

        let saved = store.save_image_and_thumb(&png, &hash).unwrap();
        assert_eq!(saved.width, 960);
        assert_eq!(saved.height, 480);
        assert!(store.exists(&saved.blob_rel_path));
        assert!(store.exists(&saved.thumb_rel_path));

        let thumb_bytes = store.read_bytes(&saved.thumb_rel_path).unwrap();
        let thumb_img = image::load_from_memory(&thumb_bytes).unwrap();
        assert_eq!(thumb_img.width(), 480);
        assert_eq!(thumb_img.height(), 240);

        let keep: HashSet<String> = [saved.blob_rel_path.clone(), saved.thumb_rel_path.clone()]
            .into_iter()
            .collect();
        assert_eq!(store.cleanup_orphans(&keep).unwrap(), 0);
        assert_eq!(store.cleanup_orphans(&HashSet::new()).unwrap(), 2);
        assert!(!store.exists(&saved.blob_rel_path));
    }

    #[test]
    fn rejects_path_traversal() {
        let tmp = TempDir::new().unwrap();
        let store = MediaStore::new(tmp.path().to_path_buf()).unwrap();
        assert!(store.resolve_rel_path("../secret.txt").is_err());
        assert!(store.resolve_rel_path("/etc/passwd").is_err());
    }
}

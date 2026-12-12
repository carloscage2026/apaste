//! Streaming update asset downloads with SHA-256 verification and URL safety checks.

use super::UpdatePlatformAsset;
use crate::classifier::hex_lower;
use crate::error::{CoreError, Result};
use sha2::{Digest, Sha256};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Largest update archive accepted when the manifest does not declare a size.
const MAX_DOWNLOAD_BYTES: u64 = 256 * 1024 * 1024;

/// Download URLs must be https. Debug builds also accept loopback http for local tests.
pub(super) fn download_url_allowed(url: &str) -> bool {
    if url.starts_with("https://") {
        return true;
    }
    cfg!(debug_assertions)
        && ["http://127.0.0.1", "http://localhost"].iter().any(
            |host| matches!(url.strip_prefix(host), Some(rest) if rest.starts_with([':', '/'])),
        )
}

pub(super) fn is_sha256_hex(s: &str) -> bool {
    let s = s.trim();
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// An asset the app will download and install: an allowed URL and a SHA-256 to check it against.
pub(super) fn is_installable_asset(asset: &UpdatePlatformAsset) -> bool {
    download_url_allowed(&asset.url) && asset.sha256.as_deref().is_some_and(is_sha256_hex)
}

/// Lowercase hex SHA-256 and byte length of a file, streamed.
pub fn sha256_hex_of_file(path: &Path) -> Result<(String, u64)> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let len = std::io::copy(&mut file, &mut hasher)?;
    Ok((hex_lower(&hasher.finalize()), len))
}

/// Download `url` to `dest` with progress callbacks (`0.0..=1.0`), verifying its SHA-256 and,
/// when the manifest declares one, its size.
///
/// The bytes go to `<dest>.part` and are moved to `dest` only after they check out, so `dest`
/// is never a partial or unverified file. A `dest` that already matches the checksum is reused
/// without downloading again.
pub fn download_update_asset(
    url: &str,
    expected_sha256: &str,
    expected_size: Option<u64>,
    dest: &Path,
    mut on_progress: impl FnMut(f32),
) -> Result<()> {
    if !download_url_allowed(url) {
        return Err(CoreError::Updater(format!(
            "refusing to download from {url}: update downloads must use https"
        )));
    }
    if !is_sha256_hex(expected_sha256) {
        return Err(CoreError::Updater(
            "refusing to download an update without a SHA-256 to check it against".to_owned(),
        ));
    }
    let expected = expected_sha256.trim().to_ascii_lowercase();
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir)?;
    }

    if dest.is_file()
        && let Ok((actual, _)) = sha256_hex_of_file(dest)
        && actual == expected
    {
        on_progress(1.0);
        return Ok(());
    }

    let mut part = dest.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let result = download_to_file(url, &part, &expected, expected_size, &mut on_progress);
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
        return result;
    }
    let _ = std::fs::remove_file(dest);
    std::fs::rename(&part, dest)?;
    Ok(())
}

fn download_to_file(
    url: &str,
    path: &Path,
    expected_sha256: &str,
    expected_size: Option<u64>,
    on_progress: &mut impl FnMut(f32),
) -> Result<()> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(120))
        .build();
    let resp = agent
        .get(url)
        .set("User-Agent", "aPaste-Updater")
        .call()
        .map_err(|e| CoreError::Updater(format!("download failed: {e}")))?;

    let content_length = resp
        .header("Content-Length")
        .and_then(|v| v.parse::<u64>().ok());
    if let (Some(declared), Some(sent)) = (expected_size, content_length)
        && declared != sent
    {
        return Err(CoreError::Updater(format!(
            "the server offers {sent} bytes but the manifest says {declared}"
        )));
    }
    let total = expected_size.or(content_length).unwrap_or(0);
    let limit = expected_size.unwrap_or(MAX_DOWNLOAD_BYTES);

    // Read one byte past the limit so an oversized body is noticed rather than truncated.
    let mut reader = resp.into_reader().take(limit + 1);
    let mut file = std::fs::File::create(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 32 * 1024];
    let mut received = 0u64;

    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        received += n as u64;
        if received > limit {
            return Err(CoreError::Updater(format!(
                "the download is larger than the {limit} bytes it should be"
            )));
        }
        std::io::Write::write_all(&mut file, &buf[..n])?;
        hasher.update(&buf[..n]);
        if total > 0 {
            on_progress((received as f32 / total as f32).clamp(0.0, 1.0));
        }
    }
    file.sync_all()?;

    if let Some(declared) = expected_size
        && received != declared
    {
        return Err(CoreError::Updater(format!(
            "the download is {received} bytes but should be {declared}"
        )));
    }
    let actual = hex_lower(&hasher.finalize());
    if actual != expected_sha256 {
        return Err(CoreError::Updater(format!(
            "SHA-256 mismatch: expected {expected_sha256}, got {actual}"
        )));
    }
    on_progress(1.0);
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::classifier::sha256_hex;

    // The tests that talk to a loopback http server need debug assertions: release builds
    // accept https only.
    #[cfg(debug_assertions)]
    #[test]
    fn downloads_verify_the_checksum_and_never_leave_partial_files() {
        let body = b"pretend this is an update archive".to_vec();
        let base = super::super::tests::serve(vec![("/ok.zip", body.clone())]);
        let dir = tempfile::TempDir::new().unwrap();
        let dest = dir
            .path()
            .join("updates")
            .join("aPaste-9.9.9-windows-x86_64.zip");
        let good = sha256_hex(&body);

        // Happy path: verified, in place, progress reaches 1.0, no .part left over.
        let mut last = 0.0;
        download_update_asset(
            &format!("{base}/ok.zip"),
            &good,
            Some(body.len() as u64),
            &dest,
            |p| last = p,
        )
        .unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), body);
        assert!((last - 1.0).abs() < f32::EPSILON);
        assert!(!dest.with_extension("zip.part").exists());

        // A different checksum is rejected and leaves nothing under the final name.
        let other = dir.path().join("other.zip");
        let err = download_update_asset(
            &format!("{base}/ok.zip"),
            &sha256_hex(b"something else"),
            None,
            &other,
            |_| {},
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("SHA-256 mismatch"), "{err}");
        assert!(!other.exists());
        assert!(!dir.path().join("other.zip.part").exists());

        // A size that disagrees with what the server sends is rejected before reading the body.
        let sized = dir.path().join("sized.zip");
        let err = download_update_asset(&format!("{base}/ok.zip"), &good, Some(5), &sized, |_| {})
            .unwrap_err()
            .to_string();
        assert!(err.contains("manifest says 5"), "{err}");
        assert!(!sized.exists());

        // A missing file is an error, not an empty download.
        assert!(
            download_update_asset(&format!("{base}/gone.zip"), &good, None, &sized, |_| {})
                .is_err()
        );
    }

    #[cfg(debug_assertions)]
    #[test]
    fn reuses_a_download_that_already_matches_without_the_network() {
        let dir = tempfile::TempDir::new().unwrap();
        let dest = dir.path().join("update.zip");
        std::fs::write(&dest, b"already downloaded").unwrap();
        // Nothing listens on this port, so any connection attempt would fail.
        download_update_asset(
            "http://127.0.0.1:9/update.zip",
            &sha256_hex(b"already downloaded"),
            None,
            &dest,
            |_| {},
        )
        .unwrap();
    }

    #[test]
    fn refuses_unsafe_download_requests() {
        let dest = std::env::temp_dir().join("apaste-never-written.zip");
        let sha = sha256_hex(b"x");
        let refused = |url: &str, sha: &str| {
            download_update_asset(url, sha, None, &dest, |_| {})
                .unwrap_err()
                .to_string()
        };
        assert!(refused("http://example.com/u.zip", &sha).contains("https"));
        assert!(refused("ftp://example.com/u.zip", &sha).contains("https"));
        assert!(refused("https://example.com/u.zip", "").contains("SHA-256"));
        assert!(refused("https://example.com/u.zip", "abc123").contains("SHA-256"));
        assert!(!dest.exists());
    }

    #[test]
    fn only_https_or_loopback_download_urls_are_allowed() {
        assert!(download_url_allowed(
            "https://github.com/o/r/releases/download/v1/a.zip"
        ));
        // Loopback http is for local tests, and only in builds with debug assertions.
        for loopback in ["http://127.0.0.1:8123/a.zip", "http://localhost/a.zip"] {
            assert_eq!(
                download_url_allowed(loopback),
                cfg!(debug_assertions),
                "{loopback}"
            );
        }
        for bad in [
            "http://github.com/a.zip",
            "http://127.0.0.1.evil.test/a.zip",
            "http://localhostile/a.zip",
            "file:///C:/a.zip",
            "",
        ] {
            assert!(!download_url_allowed(bad), "{bad}");
        }
    }

    #[test]
    fn only_assets_with_a_checksum_and_a_safe_url_are_installable() {
        let asset = |url: &str, sha256: Option<&str>| UpdatePlatformAsset {
            url: url.to_owned(),
            sha256: sha256.map(str::to_owned),
            signature: None,
            size: None,
        };
        let sha = "a".repeat(64);
        assert!(is_installable_asset(&asset("https://h/a.zip", Some(&sha))));
        assert!(!is_installable_asset(&asset("https://h/a.zip", None)));
        assert!(!is_installable_asset(&asset(
            "https://h/a.zip",
            Some("abc")
        )));
        assert!(!is_installable_asset(&asset(
            "https://h/a.zip",
            Some(&"z".repeat(64))
        )));
        assert!(!is_installable_asset(&asset("http://h/a.zip", Some(&sha))));
    }
}

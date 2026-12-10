use crate::error::{CoreError, Result};
use crate::model::UpdateChannel;
use base64::Engine as _;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Default GitHub repository for update releases.
pub const DEFAULT_GITHUB_REPO: &str = "carloscage2026/apaste";

/// Rolling beta-channel manifest URL.
pub const BETA_MANIFEST_URL: &str =
    "https://github.com/carloscage2026/apaste/releases/download/beta-channel/latest.json";

/// Embedded Ed25519 public key (`keys/update.pub`).
pub const UPDATE_PUBLIC_KEY_B64: &str = "LeA7GYywqWAzQQKCdpwXp/+fEJYhxX57+NJoZiFZJts=";

/// Signed update manifest schema (`latest.json`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateManifest {
    pub version: String,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub pub_date: Option<String>,
    #[serde(default)]
    pub platforms: std::collections::BTreeMap<String, UpdatePlatformAsset>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdatePlatformAsset {
    pub url: String,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub signature: Option<String>,
}

/// Update availability result returned to UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub available_version: Option<String>,
    pub notes: Option<String>,
    pub download_url: Option<String>,
    pub sha256: Option<String>,
    pub release_page_url: String,
    pub can_install: bool,
}

/// Verify an Ed25519 signature (base64 or hex) over raw manifest bytes.
pub fn verify_manifest_signature(
    manifest_bytes: &[u8],
    sig_raw: &str,
    pub_key_b64: &str,
) -> Result<()> {
    let key_bytes = base64::engine::general_purpose::STANDARD
        .decode(pub_key_b64.trim())
        .map_err(|e| CoreError::Updater(format!("invalid public key base64: {e}")))?;
    let key_arr: [u8; 32] = key_bytes
        .try_into()
        .map_err(|_| CoreError::Updater("public key must be 32 bytes".to_owned()))?;
    let verifying_key = VerifyingKey::from_bytes(&key_arr)
        .map_err(|e| CoreError::Updater(format!("invalid Ed25519 public key: {e}")))?;

    let sig_bytes = base64::engine::general_purpose::STANDARD
        .decode(sig_raw.trim())
        .map_err(|e| CoreError::Updater(format!("invalid signature base64: {e}")))?;
    let sig_arr: [u8; 64] = sig_bytes
        .try_into()
        .map_err(|_| CoreError::Updater("signature must be 64 bytes".to_owned()))?;
    let signature = Signature::from_bytes(&sig_arr);

    verifying_key
        .verify(manifest_bytes, &signature)
        .map_err(|_| {
            CoreError::Updater("manifest Ed25519 signature verification failed".to_owned())
        })
}

/// Resolve the manifest URL for the chosen update channel.
pub fn manifest_url_for_channel(channel: UpdateChannel) -> String {
    match channel {
        UpdateChannel::Beta => BETA_MANIFEST_URL.to_owned(),
        UpdateChannel::Stable => {
            format!("https://github.com/{DEFAULT_GITHUB_REPO}/releases/latest/download/latest.json")
        }
    }
}

/// Current target platform key used in `latest.json`.
pub fn current_platform_key() -> &'static str {
    if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        "windows-x86_64"
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "macos-aarch64"
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        "macos-x86_64"
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        "linux-x86_64"
    } else {
        "unknown"
    }
}

/// Compare two SemVer strings (`MAJOR.MINOR.PATCH[-prerelease]`). Returns `true` if `remote > current`.
pub fn is_newer_version(current: &str, remote: &str) -> bool {
    let parse = |v: &str| -> (u64, u64, u64, Option<String>) {
        let trimmed = v.trim().trim_start_matches('v');
        let (core, pre) = match trimmed.split_once('-') {
            Some((c, p)) => (c, Some(p.to_owned())),
            None => (trimmed, None),
        };
        let mut parts = core.split('.').map(|p| p.parse::<u64>().unwrap_or(0));
        let maj = parts.next().unwrap_or(0);
        let min = parts.next().unwrap_or(0);
        let pat = parts.next().unwrap_or(0);
        (maj, min, pat, pre)
    };
    let (cmaj, cmin, cpat, cpre) = parse(current);
    let (rmaj, rmin, rpat, rpre) = parse(remote);
    if (rmaj, rmin, rpat) != (cmaj, cmin, cpat) {
        return (rmaj, rmin, rpat) > (cmaj, cmin, cpat);
    }
    match (cpre, rpre) {
        (Some(_), None) => true,  // stable > prerelease
        (None, Some(_)) => false, // prerelease < stable
        (None, None) => false,
        (Some(c), Some(r)) => r > c,
    }
}

/// Check GitHub Releases for a signed update manifest.
pub fn check_for_update(
    current_version: &str,
    channel: UpdateChannel,
) -> Result<UpdateCheckResult> {
    let manifest_url = manifest_url_for_channel(channel);
    let sig_url = format!("{manifest_url}.sig");
    let release_page_url = format!("https://github.com/{DEFAULT_GITHUB_REPO}/releases");

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(30))
        .build();

    let mut manifest_bytes = Vec::new();
    agent
        .get(&manifest_url)
        .set("User-Agent", "aPaste-Updater")
        .call()
        .map_err(|e| CoreError::Updater(format!("failed to fetch manifest: {e}")))?
        .into_reader()
        .take(2 * 1024 * 1024)
        .read_to_end(&mut manifest_bytes)?;

    let sig_text = agent
        .get(&sig_url)
        .set("User-Agent", "aPaste-Updater")
        .call()
        .map_err(|e| CoreError::Updater(format!("failed to fetch manifest signature: {e}")))?
        .into_string()
        .map_err(|e| CoreError::Updater(format!("failed to read signature: {e}")))?;

    verify_manifest_signature(&manifest_bytes, &sig_text, UPDATE_PUBLIC_KEY_B64)?;

    let manifest: UpdateManifest = serde_json::from_slice(&manifest_bytes)?;
    if !is_newer_version(current_version, &manifest.version) {
        return Ok(UpdateCheckResult {
            current_version: current_version.to_owned(),
            available_version: None,
            notes: None,
            download_url: None,
            sha256: None,
            release_page_url,
            can_install: false,
        });
    }

    let asset = manifest.platforms.get(current_platform_key());
    Ok(UpdateCheckResult {
        current_version: current_version.to_owned(),
        available_version: Some(manifest.version),
        notes: manifest.notes,
        download_url: asset.map(|a| a.url.clone()),
        sha256: asset.and_then(|a| a.sha256.clone()),
        release_page_url,
        can_install: asset.is_some() && cfg!(target_os = "windows"),
    })
}

/// Download an update archive to `dest_dir` with progress callbacks (`0.0..=1.0`) and optional SHA-256 verification.
pub fn download_update_asset(
    url: &str,
    expected_sha256: Option<&str>,
    dest_dir: &Path,
    mut on_progress: impl FnMut(f32),
) -> Result<PathBuf> {
    std::fs::create_dir_all(dest_dir)?;
    let filename = url
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("apaste-update.bin");
    let dest = dest_dir.join(filename);

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(120))
        .build();
    let resp = agent
        .get(url)
        .set("User-Agent", "aPaste-Updater")
        .call()
        .map_err(|e| CoreError::Updater(format!("download failed: {e}")))?;

    let total = resp
        .header("Content-Length")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);

    let mut reader = resp.into_reader();
    let mut file = std::fs::File::create(&dest)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 32 * 1024];
    let mut received = 0u64;

    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        std::io::Write::write_all(&mut file, &buf[..n])?;
        hasher.update(&buf[..n]);
        received += n as u64;
        if total > 0 {
            on_progress((received as f32 / total as f32).clamp(0.0, 1.0));
        }
    }
    on_progress(1.0);

    if let Some(expected) = expected_sha256 {
        let digest = hasher.finalize();
        let mut actual = String::with_capacity(64);
        for b in digest {
            use std::fmt::Write as _;
            let _ = write!(&mut actual, "{b:02x}");
        }
        if !actual.eq_ignore_ascii_case(expected.trim()) {
            let _ = std::fs::remove_file(&dest);
            return Err(CoreError::Updater(format!(
                "SHA-256 mismatch: expected {expected}, got {actual}"
            )));
        }
    }

    Ok(dest)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    #[test]
    fn compares_semver_with_prereleases() {
        assert!(is_newer_version("0.1.2-beta.6", "0.1.2"));
        assert!(is_newer_version("0.1.2-beta.5", "0.1.2-beta.6"));
        assert!(is_newer_version("0.1.2", "0.2.0-alpha.1"));
        assert!(!is_newer_version("0.2.0", "0.2.0-alpha.1"));
        assert!(!is_newer_version("0.2.0", "0.2.0"));
    }

    #[test]
    fn verifies_ed25519_manifest_signature() {
        let signing = SigningKey::from_bytes(&[7u8; 32]);
        let pub_b64 =
            base64::engine::general_purpose::STANDARD.encode(signing.verifying_key().to_bytes());
        let manifest = br#"{"version":"0.2.0"}"#;
        let sig = signing.sign(manifest);
        let sig_b64 = base64::engine::general_purpose::STANDARD.encode(sig.to_bytes());

        assert!(verify_manifest_signature(manifest, &sig_b64, &pub_b64).is_ok());
        assert!(verify_manifest_signature(b"tampered", &sig_b64, &pub_b64).is_err());
    }
}

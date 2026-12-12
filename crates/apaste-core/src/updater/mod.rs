mod download;
pub mod install;

pub use download::{download_update_asset, sha256_hex_of_file};

use crate::error::{CoreError, Result};
use crate::model::UpdateChannel;
use base64::Engine as _;
use download::is_installable_asset;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use std::io::Read as _;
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    /// Archive size in bytes, used to bound and sanity-check the download.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
}

/// Update availability result returned to UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub available_version: Option<String>,
    pub notes: Option<String>,
    pub download_url: Option<String>,
    pub sha256: Option<String>,
    pub size: Option<u64>,
    pub release_page_url: String,
    pub can_install: bool,
}

/// Overrides for local end-to-end tests of the updater, read from the environment.
///
/// They exist only in builds with debug assertions. A release build cannot be pointed at another
/// update source or trust another key, whatever its environment says.
#[cfg(debug_assertions)]
fn dev_override(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

#[cfg(not(debug_assertions))]
fn dev_override(_name: &str) -> Option<String> {
    None
}

const DEV_MANIFEST_URL: &str = "APASTE_UPDATE_MANIFEST_URL";
const DEV_PUBLIC_KEY: &str = "APASTE_UPDATE_PUBLIC_KEY";
const DEV_CURRENT_VERSION: &str = "APASTE_UPDATE_CURRENT_VERSION";

/// The public key manifests must be signed with.
pub fn trusted_public_key() -> String {
    dev_override(DEV_PUBLIC_KEY).unwrap_or_else(|| UPDATE_PUBLIC_KEY_B64.to_owned())
}

/// The version to compare against, which is the compiled-in `compiled` unless a debug build
/// is pretending to be another one.
pub fn effective_current_version(compiled: &str) -> String {
    dev_override(DEV_CURRENT_VERSION).unwrap_or_else(|| compiled.to_owned())
}

/// Whether this build may replace its own executable.
///
/// Debug builds only do so when pointed at a test manifest, so that running from `target/` never
/// swaps the developer's binary for a release.
pub fn self_update_supported() -> bool {
    cfg!(target_os = "windows")
        && (!cfg!(debug_assertions) || dev_override(DEV_MANIFEST_URL).is_some())
}

/// File name an update archive is stored under, matching the release asset's name.
pub fn update_archive_name(version: &str, platform: &str) -> String {
    format!("aPaste-{version}-{platform}.zip")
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
    if let Some(url) = dev_override(DEV_MANIFEST_URL) {
        return url;
    }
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

/// Parse a release version (`1.2.3`, `1.2.3-beta.4`, with an optional leading `v`) per SemVer 2.0.
fn parse_version(raw: &str) -> Result<semver::Version> {
    let trimmed = raw.trim();
    let bare = trimmed.strip_prefix('v').unwrap_or(trimmed);
    semver::Version::parse(bare)
        .map_err(|e| CoreError::Updater(format!("invalid version {raw:?}: {e}")))
}

/// Compare two SemVer 2.0 versions. Returns `Ok(true)` if `remote` has higher precedence than
/// `current`, and an error if either is not a valid version.
///
/// Pre-release identifiers compare numerically when both are numeric (`beta.10 > beta.9`),
/// build metadata is ignored.
pub fn is_newer_version(current: &str, remote: &str) -> Result<bool> {
    // `semver::Version`'s ordering falls back to build metadata as a final tie-breaker, which
    // SemVer 2.0 section 10 says must not affect precedence.
    let without_build = |mut v: semver::Version| {
        v.build = semver::BuildMetadata::EMPTY;
        v
    };
    Ok(without_build(parse_version(remote)?) > without_build(parse_version(current)?))
}

/// Succeeds if `raw` is a valid SemVer 2.0 release version (optional leading `v`).
pub fn validate_version(raw: &str) -> Result<()> {
    parse_version(raw).map(|_| ())
}

/// Fetch `manifest_url` and its detached `.sig`, verify the Ed25519 signature over the exact
/// bytes downloaded, and parse the manifest.
///
/// This is the single path the app and the release tooling use to trust a manifest.
pub fn fetch_manifest(manifest_url: &str, pub_key_b64: &str) -> Result<UpdateManifest> {
    let sig_url = format!("{manifest_url}.sig");

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(30))
        .build();

    let mut manifest_bytes = Vec::new();
    agent
        .get(manifest_url)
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

    verify_manifest_signature(&manifest_bytes, &sig_text, pub_key_b64)?;
    Ok(serde_json::from_slice(&manifest_bytes)?)
}

/// Check GitHub Releases for a signed update manifest.
pub fn check_for_update(
    current_version: &str,
    channel: UpdateChannel,
) -> Result<UpdateCheckResult> {
    let manifest_url = manifest_url_for_channel(channel);
    let release_page_url = format!("https://github.com/{DEFAULT_GITHUB_REPO}/releases");

    let manifest = fetch_manifest(&manifest_url, &trusted_public_key())?;
    if !is_newer_version(current_version, &manifest.version)? {
        return Ok(UpdateCheckResult {
            current_version: current_version.to_owned(),
            available_version: None,
            notes: None,
            download_url: None,
            sha256: None,
            size: None,
            release_page_url,
            can_install: false,
        });
    }

    // Only an https asset with a SHA-256 is offered for download. Anything else, such as a
    // manifest without a checksum, sends the user to the release page instead.
    let asset = manifest
        .platforms
        .get(current_platform_key())
        .filter(|a| is_installable_asset(a));
    Ok(UpdateCheckResult {
        current_version: current_version.to_owned(),
        available_version: Some(manifest.version),
        notes: manifest.notes,
        download_url: asset.map(|a| a.url.clone()),
        sha256: asset.and_then(|a| a.sha256.clone()),
        size: asset.and_then(|a| a.size),
        release_page_url,
        can_install: asset.is_some() && self_update_supported(),
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
pub(super) mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    #[test]
    fn compares_semver_with_prereleases() {
        assert!(is_newer_version("0.1.2-beta.6", "0.1.2").unwrap());
        assert!(is_newer_version("0.1.2-beta.5", "0.1.2-beta.6").unwrap());
        assert!(is_newer_version("0.1.2", "0.2.0-alpha.1").unwrap());
        assert!(!is_newer_version("0.2.0", "0.2.0-alpha.1").unwrap());
        assert!(!is_newer_version("0.2.0", "0.2.0").unwrap());
    }

    /// `(current, remote, remote_is_newer)`. Each pair is also checked in reverse.
    const PRECEDENCE: &[(&str, &str, bool)] = &[
        // Numeric pre-release identifiers compare as numbers, not text.
        ("0.2.0-beta.9", "0.2.0-beta.10", true),
        ("0.2.0-beta.2", "0.2.0-beta.11", true),
        ("0.2.0-beta.1", "0.2.0-beta.2", true),
        ("0.2.0-alpha.2", "0.2.0-beta.1", true),
        ("0.2.0-beta.1", "0.2.0", true),
        ("0.1.2-beta.6", "0.2.0-alpha.1", true),
        ("v0.2.0-beta.1", "v0.2.0-beta.2", true),
        // The chain from SemVer 2.0 section 11.
        ("1.0.0-alpha", "1.0.0-alpha.1", true),
        ("1.0.0-alpha.1", "1.0.0-alpha.beta", true),
        ("1.0.0-alpha.beta", "1.0.0-beta", true),
        ("1.0.0-beta", "1.0.0-beta.2", true),
        ("1.0.0-beta.2", "1.0.0-beta.11", true),
        ("1.0.0-beta.11", "1.0.0-rc.1", true),
        ("1.0.0-rc.1", "1.0.0", true),
        ("1.0.0-1", "1.0.0-alpha", true),
        // Build metadata never affects precedence.
        ("0.2.5", "0.2.6+x", true),
        ("0.2.0-beta.1+a", "0.2.0-beta.1+b", false),
        ("0.2.0+a", "0.2.0+b", false),
        ("0.2.0-beta.1", "0.2.0-beta.1", false),
    ];

    #[test]
    fn orders_versions_by_semver_precedence() {
        for &(current, remote, newer) in PRECEDENCE {
            assert_eq!(
                is_newer_version(current, remote).unwrap(),
                newer,
                "{remote} newer than {current}"
            );
            // Strictly ordered pairs reversed would be a downgrade, equal pairs are no update
            // either way, so the reverse direction is never an update.
            assert!(
                !is_newer_version(remote, current).unwrap(),
                "{current} must not be offered as an update over {remote}"
            );
        }
    }

    #[test]
    fn never_offers_a_downgrade_across_beta_ten() {
        assert!(!is_newer_version("0.2.0-beta.10", "0.2.0-beta.9").unwrap());
        assert!(!is_newer_version("0.2.6+x", "0.2.5").unwrap());
        assert!(!is_newer_version("0.2.0", "0.2.0-beta.9").unwrap());
    }

    #[test]
    fn rejects_versions_that_are_not_semver() {
        for bad in ["", "latest", "1.2", "1.2.3.4", "01.2.3", "1.2.3-", "v"] {
            assert!(is_newer_version("0.2.0", bad).is_err(), "remote {bad:?}");
            assert!(is_newer_version(bad, "0.2.0").is_err(), "current {bad:?}");
        }
    }

    /// Serves fixed bodies by path on a loopback port and returns its `http://127.0.0.1:port`.
    /// The thread ends with the test process.
    #[cfg(debug_assertions)]
    pub(super) fn serve(routes: Vec<(&'static str, Vec<u8>)>) -> String {
        use std::io::Write as _;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..n]).into_owned();
                let path = request.split_whitespace().nth(1).unwrap_or("/");
                let body = routes.iter().find(|(p, _)| *p == path).map(|(_, b)| b);
                let _ = match body {
                    Some(body) => {
                        let head = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        stream
                            .write_all(head.as_bytes())
                            .and_then(|()| stream.write_all(body))
                    }
                    None => stream.write_all(
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    ),
                };
            }
        });
        format!("http://127.0.0.1:{port}")
    }

    // `fetch_manifest` itself allows any scheme, but the test server is plain http on loopback.
    #[cfg(debug_assertions)]
    #[test]
    fn fetch_manifest_accepts_only_what_the_trusted_key_signed() {
        let signing = SigningKey::from_bytes(&[7u8; 32]);
        let pub_b64 =
            base64::engine::general_purpose::STANDARD.encode(signing.verifying_key().to_bytes());
        let manifest = br#"{"version":"0.2.0-beta.2","platforms":{}}"#.to_vec();
        let sig =
            base64::engine::general_purpose::STANDARD.encode(signing.sign(&manifest).to_bytes());
        let mut tampered = manifest.clone();
        tampered.push(b' ');

        let base = serve(vec![
            ("/good/latest.json", manifest.clone()),
            ("/good/latest.json.sig", sig.clone().into_bytes()),
            ("/tampered/latest.json", tampered),
            ("/tampered/latest.json.sig", sig.into_bytes()),
        ]);

        let fetched = fetch_manifest(&format!("{base}/good/latest.json"), &pub_b64).unwrap();
        assert_eq!(fetched.version, "0.2.0-beta.2");
        assert!(
            fetch_manifest(&format!("{base}/tampered/latest.json"), &pub_b64)
                .unwrap_err()
                .to_string()
                .contains("signature verification failed")
        );
        let stranger = base64::engine::general_purpose::STANDARD.encode(
            SigningKey::from_bytes(&[9u8; 32])
                .verifying_key()
                .to_bytes(),
        );
        assert!(fetch_manifest(&format!("{base}/good/latest.json"), &stranger).is_err());
        assert!(fetch_manifest(&format!("{base}/missing/latest.json"), &pub_b64).is_err());
    }

    #[test]
    fn embedded_public_key_matches_keys_update_pub() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../keys/update.pub");
        let file = std::fs::read_to_string(path).unwrap();
        assert_eq!(
            file.trim(),
            UPDATE_PUBLIC_KEY_B64,
            "keys/update.pub and UPDATE_PUBLIC_KEY_B64 must change together"
        );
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

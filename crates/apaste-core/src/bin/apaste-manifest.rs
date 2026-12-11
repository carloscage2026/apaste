//! Release tooling for aPaste's signed update manifests.
//!
//! ```text
//! apaste-manifest notes  --changelog CHANGELOG.md --version 0.2.0-beta.2 --out release-notes.md
//! apaste-manifest sign   --version 0.2.0-beta.2 --zip dist/aPaste-0.2.0-beta.2-windows-x86_64.zip \
//!                        --base-url https://github.com/o/r/releases/download/v0.2.0-beta.2 \
//!                        --notes release-notes.md --out dist
//! apaste-manifest verify --url https://github.com/o/r/releases/download/beta-channel/latest.json \
//!                        --expect-version 0.2.0-beta.2
//! ```
//!
//! `sign` reads the Ed25519 seed (base64, the content of an `nsh keygen` `.secret`) from the
//! environment variable named by `--key-env` (default `NSH_UPDATE_SECRET_KEY`). It refuses to
//! sign unless the seed belongs to the public key the app trusts, then verifies its own output
//! with the function the app uses, so a manifest that clients would reject is never produced.

use apaste_core::error::{CoreError, Result};
use apaste_core::updater::{
    UPDATE_PUBLIC_KEY_B64, UpdateManifest, UpdatePlatformAsset, fetch_manifest, sha256_hex_of_file,
    validate_version, verify_manifest_signature,
};
use base64::Engine as _;
use ed25519_dalek::{Signer, SigningKey};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;
use zeroize::Zeroizing;

const DEFAULT_KEY_ENV: &str = "NSH_UPDATE_SECRET_KEY";
const DEFAULT_PLATFORM: &str = "windows-x86_64";

const USAGE: &str = "\
usage:
  apaste-manifest notes  --changelog FILE --version X.Y.Z[-pre] --out FILE
  apaste-manifest sign   --version X.Y.Z[-pre] --zip FILE --base-url URL --notes FILE --out DIR
                         [--platform windows-x86_64] [--key-env NAME] [--expect-pub BASE64] [--allow-http]
  apaste-manifest verify --url MANIFEST_URL [--expect-version X.Y.Z[-pre]] [--expect-pub BASE64]
  apaste-manifest pubkey [--key-env NAME]
  apaste-manifest keygen --out PATH_WITHOUT_EXTENSION";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(message) => {
            println!("{message}");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<String> {
    let Some((command, rest)) = args.split_first() else {
        return Err(invalid(USAGE.to_owned()));
    };
    match command.as_str() {
        "notes" => cmd_notes(&Flags::parse(rest, &["changelog", "version", "out"], &[])?),
        "sign" => cmd_sign(&Flags::parse(
            rest,
            &[
                "version",
                "zip",
                "base-url",
                "notes",
                "out",
                "platform",
                "key-env",
                "expect-pub",
            ],
            &["allow-http"],
        )?),
        "verify" => cmd_verify(&Flags::parse(
            rest,
            &["url", "expect-version", "expect-pub"],
            &[],
        )?),
        "pubkey" => cmd_pubkey(&Flags::parse(rest, &["key-env"], &[])?),
        "keygen" => cmd_keygen(&Flags::parse(rest, &["out"], &[])?),
        "help" | "--help" | "-h" => Ok(USAGE.to_owned()),
        other => Err(invalid(format!("unknown command {other:?}\n{USAGE}"))),
    }
}

fn invalid(message: String) -> CoreError {
    CoreError::InvalidArgument(message)
}

fn failure(message: impl Into<String>) -> CoreError {
    CoreError::Updater(message.into())
}

struct Flags {
    values: HashMap<String, String>,
    switches: HashSet<String>,
}

impl Flags {
    fn parse(args: &[String], value_flags: &[&str], switch_flags: &[&str]) -> Result<Self> {
        let mut flags = Self {
            values: HashMap::new(),
            switches: HashSet::new(),
        };
        let mut iter = args.iter();
        while let Some(arg) = iter.next() {
            let Some(name) = arg.strip_prefix("--") else {
                return Err(invalid(format!("unexpected argument {arg:?}")));
            };
            if switch_flags.contains(&name) {
                flags.switches.insert(name.to_owned());
            } else if value_flags.contains(&name) {
                let Some(value) = iter.next() else {
                    return Err(invalid(format!("--{name} needs a value")));
                };
                if flags
                    .values
                    .insert(name.to_owned(), value.clone())
                    .is_some()
                {
                    return Err(invalid(format!("--{name} given more than once")));
                }
            } else {
                return Err(invalid(format!("unknown flag --{name}")));
            }
        }
        Ok(flags)
    }

    fn required(&self, name: &str) -> Result<&str> {
        self.optional(name)
            .ok_or_else(|| invalid(format!("--{name} is required")))
    }

    fn optional(&self, name: &str) -> Option<&str> {
        self.values.get(name).map(String::as_str)
    }

    fn switch(&self, name: &str) -> bool {
        self.switches.contains(name)
    }
}

// --- notes -----------------------------------------------------------------------------------

fn cmd_notes(flags: &Flags) -> Result<String> {
    let version = flags.required("version")?;
    validate_version(version)?;
    let changelog = std::fs::read_to_string(flags.required("changelog")?)?;
    let section =
        changelog_section(&changelog, version.trim_start_matches('v')).ok_or_else(|| {
            failure(format!(
                "no non-empty `## [{version}]` section in the changelog"
            ))
        })?;
    std::fs::write(flags.required("out")?, format!("{section}\n"))?;
    Ok(format!(
        "wrote release notes for {version} ({} lines)",
        section.lines().count()
    ))
}

/// The body of the `## [version]` section of a Keep a Changelog file, without its heading.
fn changelog_section(changelog: &str, version: &str) -> Option<String> {
    // The closing bracket keeps `0.2.0-beta.1` from matching `0.2.0-beta.10`.
    let heading = format!("## [{version}]");
    let mut lines = changelog.lines().skip_while(|l| !l.starts_with(&heading));
    lines.next()?;
    let body = lines
        .take_while(|l| !l.starts_with("## ["))
        .collect::<Vec<_>>()
        .join("\n");
    let body = body.trim();
    (!body.is_empty()).then(|| body.to_owned())
}

// --- sign ------------------------------------------------------------------------------------

fn cmd_sign(flags: &Flags) -> Result<String> {
    let version = flags.required("version")?.trim_start_matches('v');
    validate_version(version)?;
    let zip = Path::new(flags.required("zip")?);
    let base_url = flags.required("base-url")?.trim_end_matches('/');
    let notes = std::fs::read_to_string(flags.required("notes")?)?;
    let out_dir = Path::new(flags.required("out")?);
    let platform = flags.optional("platform").unwrap_or(DEFAULT_PLATFORM);
    let key_env = flags.optional("key-env").unwrap_or(DEFAULT_KEY_ENV);
    let expected_pub = flags
        .optional("expect-pub")
        .unwrap_or(UPDATE_PUBLIC_KEY_B64);

    // GitHub Actions passes an unset secret as an empty variable, so treat both the same.
    let secret = std::env::var(key_env)
        .ok()
        .filter(|v| !v.trim().is_empty())
        .map(Zeroizing::new)
        .ok_or_else(|| {
            failure(format!(
                "environment variable {key_env} is not set or empty; refusing to publish a release the app cannot update to"
            ))
        })?;
    let key = signing_key_from_b64(&secret)?;

    let signed = sign_release(&SignRequest {
        key: &key,
        expected_pub,
        version,
        notes: &notes,
        platform,
        zip,
        base_url,
        allow_http: flags.switch("allow-http"),
        out_dir,
    })?;
    Ok(signed)
}

struct SignRequest<'a> {
    key: &'a SigningKey,
    expected_pub: &'a str,
    version: &'a str,
    notes: &'a str,
    platform: &'a str,
    zip: &'a Path,
    base_url: &'a str,
    allow_http: bool,
    out_dir: &'a Path,
}

/// Writes `latest.json` and `latest.json.sig` into `out_dir` and returns a human summary.
fn sign_release(req: &SignRequest<'_>) -> Result<String> {
    ensure_key_matches(req.key, req.expected_pub)?;

    let scheme_ok = req.base_url.starts_with("https://")
        || (req.allow_http && req.base_url.starts_with("http://"));
    if !scheme_ok {
        return Err(invalid(format!(
            "--base-url must be https (got {:?}); the app refuses other download URLs",
            req.base_url
        )));
    }
    let file_name = req
        .zip
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| invalid("--zip has no file name".to_owned()))?;
    let (sha256, size) = sha256_hex_of_file(req.zip)?;

    let manifest = UpdateManifest {
        version: req.version.to_owned(),
        notes: Some(req.notes.trim().to_owned()),
        pub_date: Some(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)),
        platforms: BTreeMap::from([(
            req.platform.to_owned(),
            UpdatePlatformAsset {
                url: format!("{}/{file_name}", req.base_url),
                sha256: Some(sha256.clone()),
                signature: None,
                size: Some(size),
            },
        )]),
    };
    let mut manifest_bytes = serde_json::to_vec_pretty(&manifest)?;
    manifest_bytes.push(b'\n');
    let signature =
        base64::engine::general_purpose::STANDARD.encode(req.key.sign(&manifest_bytes).to_bytes());

    std::fs::create_dir_all(req.out_dir)?;
    let manifest_path = req.out_dir.join("latest.json");
    let sig_path = req.out_dir.join("latest.json.sig");
    std::fs::write(&manifest_path, &manifest_bytes)?;
    std::fs::write(&sig_path, format!("{signature}\n"))?;

    // Verify the bytes that were actually written, with the code the app runs.
    verify_manifest_signature(
        &std::fs::read(&manifest_path)?,
        &std::fs::read_to_string(&sig_path)?,
        req.expected_pub,
    )?;

    Ok(format!(
        "signed {version} for {platform}\n  asset  {url}\n  sha256 {sha256}\n  size   {size} bytes\n  wrote  {manifest}, {sig}",
        version = req.version,
        platform = req.platform,
        url = manifest.platforms[req.platform].url,
        manifest = manifest_path.display(),
        sig = sig_path.display(),
    ))
}

fn signing_key_from_b64(raw: &str) -> Result<SigningKey> {
    // Error messages report lengths only, never any part of the secret.
    let decoded = Zeroizing::new(
        base64::engine::general_purpose::STANDARD
            .decode(raw.trim())
            .map_err(|_| failure("the signing key is not valid base64"))?,
    );
    let seed: Zeroizing<[u8; 32]> =
        Zeroizing::new(decoded.as_slice().try_into().map_err(|_| {
            failure(format!(
                "the signing key must be a 32-byte Ed25519 seed, got {} bytes",
                decoded.len()
            ))
        })?);
    Ok(SigningKey::from_bytes(&seed))
}

fn ensure_key_matches(key: &SigningKey, expected_pub_b64: &str) -> Result<()> {
    let derived = public_key_b64(key);
    let expected = expected_pub_b64.trim();
    if derived == expected {
        return Ok(());
    }
    Err(failure(format!(
        "the signing key belongs to public key {derived}, but the app trusts {expected}; clients would reject this release"
    )))
}

// --- keys ------------------------------------------------------------------------------------

fn public_key_b64(key: &SigningKey) -> String {
    base64::engine::general_purpose::STANDARD.encode(key.verifying_key().to_bytes())
}

/// Prints the public key of the secret in `--key-env` and whether the app trusts it.
fn cmd_pubkey(flags: &Flags) -> Result<String> {
    let key_env = flags.optional("key-env").unwrap_or(DEFAULT_KEY_ENV);
    let secret = std::env::var(key_env)
        .ok()
        .filter(|v| !v.trim().is_empty())
        .map(Zeroizing::new)
        .ok_or_else(|| {
            failure(format!(
                "environment variable {key_env} is not set or empty"
            ))
        })?;
    let derived = public_key_b64(&signing_key_from_b64(&secret)?);
    let verdict = if derived == UPDATE_PUBLIC_KEY_B64 {
        "matches the public key embedded in this build"
    } else {
        "does NOT match the public key embedded in this build"
    };
    Ok(format!("{derived}\n{verdict}"))
}

/// Writes a new `<out>.secret` (base64 seed) and `<out>.pub` pair, never overwriting.
fn cmd_keygen(flags: &Flags) -> Result<String> {
    use rand::RngCore as _;
    use std::io::Write as _;

    let base = flags.required("out")?;
    let secret_path = format!("{base}.secret");
    let pub_path = format!("{base}.pub");
    if Path::new(&secret_path).exists() || Path::new(&pub_path).exists() {
        return Err(invalid(format!(
            "{secret_path} or {pub_path} already exists; refusing to overwrite a signing key"
        )));
    }

    let mut seed = Zeroizing::new([0u8; 32]);
    rand::rngs::OsRng.fill_bytes(&mut seed[..]);
    let key = SigningKey::from_bytes(&seed);
    let secret_b64 = Zeroizing::new(base64::engine::general_purpose::STANDARD.encode(&seed[..]));

    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options
        .open(&secret_path)?
        .write_all(format!("{}\n", secret_b64.as_str()).as_bytes())?;
    let public = public_key_b64(&key);
    std::fs::write(&pub_path, format!("{public}\n"))?;
    Ok(format!(
        "wrote {secret_path} (keep it secret, never commit it) and {pub_path}\npublic key: {public}"
    ))
}

// --- verify ----------------------------------------------------------------------------------

fn cmd_verify(flags: &Flags) -> Result<String> {
    let url = flags.required("url")?;
    let expected_pub = flags
        .optional("expect-pub")
        .unwrap_or(UPDATE_PUBLIC_KEY_B64);
    let manifest = fetch_manifest(url, expected_pub)?;
    validate_version(&manifest.version)?;
    if let Some(expected) = flags.optional("expect-version") {
        let expected = expected.trim_start_matches('v');
        if manifest.version != expected {
            return Err(failure(format!(
                "{url} serves version {} but {expected} was expected",
                manifest.version
            )));
        }
    }

    let mut lines = vec![format!(
        "{url} is signed by the trusted key and describes {}",
        manifest.version
    )];
    for (platform, asset) in &manifest.platforms {
        let published = asset_size(asset)?;
        lines.push(format!("  {platform}: {} ({published} bytes)", asset.url));
    }
    Ok(lines.join("\n"))
}

/// Confirms an asset is downloadable and, if the manifest declares a size, that it matches.
fn asset_size(asset: &UpdatePlatformAsset) -> Result<u64> {
    let sha_ok = asset
        .sha256
        .as_deref()
        .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()));
    if !sha_ok {
        return Err(failure(format!("{} has no valid sha256", asset.url)));
    }
    // A ranged GET: release asset URLs redirect to signed storage URLs that reject HEAD.
    let response = ureq::get(&asset.url)
        .set("Range", "bytes=0-0")
        .set("User-Agent", "aPaste-Release")
        .timeout(Duration::from_secs(30))
        .call()
        .map_err(|e| failure(format!("asset {} is not downloadable: {e}", asset.url)))?;
    let total = response
        .header("Content-Range")
        .and_then(|v| v.rsplit('/').next())
        .and_then(|v| v.parse::<u64>().ok())
        .or_else(|| {
            response
                .header("Content-Length")
                .and_then(|v| v.parse().ok())
        })
        .ok_or_else(|| failure(format!("asset {} did not report its size", asset.url)))?;
    if let Some(declared) = asset.size
        && declared != total
    {
        return Err(failure(format!(
            "asset {} is {total} bytes but the manifest says {declared}",
            asset.url
        )));
    }
    Ok(total)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    const SEED: [u8; 32] = [7u8; 32];

    fn key() -> SigningKey {
        SigningKey::from_bytes(&SEED)
    }

    fn pub_b64() -> String {
        base64::engine::general_purpose::STANDARD.encode(key().verifying_key().to_bytes())
    }

    fn strings(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|s| (*s).to_owned()).collect()
    }

    struct Fixture {
        dir: TempDir,
        zip: std::path::PathBuf,
    }

    fn fixture() -> Fixture {
        let dir = TempDir::new().unwrap();
        let zip = dir.path().join("aPaste-0.2.0-beta.2-windows-x86_64.zip");
        std::fs::write(&zip, b"pretend this is a zip archive").unwrap();
        Fixture { dir, zip }
    }

    fn request<'a>(
        fx: &'a Fixture,
        key: &'a SigningKey,
        expected_pub: &'a str,
        base_url: &'a str,
        out_dir: &'a Path,
    ) -> SignRequest<'a> {
        SignRequest {
            key,
            expected_pub,
            version: "0.2.0-beta.2",
            notes: "### Fixed\n\n- something\n",
            platform: DEFAULT_PLATFORM,
            zip: &fx.zip,
            base_url,
            allow_http: false,
            out_dir,
        }
    }

    #[test]
    fn signed_manifest_verifies_with_the_apps_own_check() {
        let fx = fixture();
        let out = fx.dir.path().join("out");
        let pub_key = pub_b64();
        let k = key();
        let base = "https://github.com/o/r/releases/download/v0.2.0-beta.2";
        sign_release(&request(&fx, &k, &pub_key, base, &out)).unwrap();

        let bytes = std::fs::read(out.join("latest.json")).unwrap();
        let sig = std::fs::read_to_string(out.join("latest.json.sig")).unwrap();
        verify_manifest_signature(&bytes, &sig, &pub_key).unwrap();

        let manifest: UpdateManifest = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(manifest.version, "0.2.0-beta.2");
        assert_eq!(manifest.notes.as_deref(), Some("### Fixed\n\n- something"));
        let asset = &manifest.platforms[DEFAULT_PLATFORM];
        assert_eq!(
            asset.url,
            format!("{base}/aPaste-0.2.0-beta.2-windows-x86_64.zip")
        );
        let (sha, size) = sha256_hex_of_file(&fx.zip).unwrap();
        assert_eq!(asset.sha256.as_deref(), Some(sha.as_str()));
        assert_eq!(asset.size, Some(size));

        // Any change to the published bytes invalidates the signature.
        let mut tampered = bytes.clone();
        tampered.push(b' ');
        assert!(verify_manifest_signature(&tampered, &sig, &pub_key).is_err());
    }

    #[test]
    fn refuses_a_key_that_the_app_does_not_trust() {
        let fx = fixture();
        let out = fx.dir.path().join("out");
        let other = SigningKey::from_bytes(&[9u8; 32]);
        let trusted = pub_b64();
        let err = sign_release(&request(
            &fx,
            &other,
            &trusted,
            "https://example.test/dl",
            &out,
        ))
        .unwrap_err()
        .to_string();
        assert!(err.contains("clients would reject"), "{err}");
        assert!(!out.join("latest.json").exists(), "nothing may be written");
    }

    #[test]
    fn download_urls_must_be_https_unless_explicitly_allowed() {
        let fx = fixture();
        let out = fx.dir.path().join("out");
        let pub_key = pub_b64();
        let k = key();
        let insecure = "http://127.0.0.1:8000";
        assert!(sign_release(&request(&fx, &k, &pub_key, insecure, &out)).is_err());

        let mut req = request(&fx, &k, &pub_key, insecure, &out);
        req.allow_http = true;
        sign_release(&req).unwrap();
    }

    #[test]
    fn signing_key_errors_never_echo_the_secret() {
        let secret = "c2VjcmV0LXNlY3JldC1zZWNyZXQ="; // valid base64, wrong length
        let err = signing_key_from_b64(secret).err().unwrap().to_string();
        assert!(err.contains("32-byte"), "{err}");
        assert!(!err.contains(secret), "{err}");

        let err = signing_key_from_b64("not base64 !!")
            .err()
            .unwrap()
            .to_string();
        assert!(!err.contains("not base64"), "{err}");

        let seed_b64 = base64::engine::general_purpose::STANDARD.encode(SEED);
        assert_eq!(
            signing_key_from_b64(&format!("{seed_b64}\r\n"))
                .unwrap()
                .to_bytes(),
            SEED
        );
    }

    #[test]
    fn extracts_a_changelog_section_in_unix_and_windows_line_endings() {
        let changelog = "# Changelog\n\n## [Unreleased]\n\n## [0.2.0-beta.10] - 2026-12-20\n\nten\n\n## [0.2.0-beta.1] - 2026-12-11\n\n> note\n\n### Fixed\n\n- one\n\n## [0.1.0] - 2026-01-01\n\nold\n";
        let expected = "> note\n\n### Fixed\n\n- one";
        assert_eq!(
            changelog_section(changelog, "0.2.0-beta.1").as_deref(),
            Some(expected)
        );
        assert_eq!(
            changelog_section(&changelog.replace('\n', "\r\n"), "0.2.0-beta.1").as_deref(),
            Some(expected)
        );
        assert_eq!(
            changelog_section(changelog, "0.2.0-beta.10").as_deref(),
            Some("ten")
        );
        assert_eq!(changelog_section(changelog, "9.9.9"), None);
        assert_eq!(
            changelog_section(changelog, "Unreleased"),
            None,
            "an empty section is not release notes"
        );
    }

    #[test]
    fn keygen_writes_a_usable_pair_and_never_overwrites() {
        let dir = TempDir::new().unwrap();
        let base = dir.path().join("update");
        let base = base.to_str().unwrap();
        let flags = Flags::parse(&strings(&["--out", base]), &["out"], &[]).unwrap();

        let message = cmd_keygen(&flags).unwrap();
        let secret = std::fs::read_to_string(format!("{base}.secret")).unwrap();
        let public = std::fs::read_to_string(format!("{base}.pub")).unwrap();
        assert!(
            !message.contains(secret.trim()),
            "the secret is never printed"
        );

        let key = signing_key_from_b64(&secret).unwrap();
        assert_eq!(public_key_b64(&key), public.trim());
        // A key it just made can sign for itself.
        let fx = fixture();
        let out = fx.dir.path().join("out");
        sign_release(&request(
            &fx,
            &key,
            public.trim(),
            "https://example.test/dl",
            &out,
        ))
        .unwrap();

        assert!(
            cmd_keygen(&flags).is_err(),
            "must not overwrite an existing key"
        );
        assert_eq!(
            std::fs::read_to_string(format!("{base}.secret")).unwrap(),
            secret
        );
    }

    #[test]
    fn parses_flags_strictly() {
        let value = ["a", "b"];
        let switch = ["s"];
        let ok = Flags::parse(&strings(&["--a", "1", "--s"]), &value, &switch).unwrap();
        assert_eq!(ok.required("a").unwrap(), "1");
        assert!(ok.switch("s"));
        assert!(ok.required("b").is_err());

        for bad in [
            &["--nope", "1"][..],
            &["--a"][..],
            &["--a", "1", "--a", "2"][..],
            &["positional"][..],
        ] {
            assert!(
                Flags::parse(&strings(bad), &value, &switch).is_err(),
                "{bad:?}"
            );
        }
    }
}

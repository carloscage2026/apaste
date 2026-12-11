//! Replacing the running executable with a downloaded update.
//!
//! This is done in two steps so that quitting only has to rename files. [`stage_update`]
//! extracts the new executable next to the running one while the app is idle, and
//! [`apply_staged`] swaps the names. Windows lets a running executable be renamed but not
//! overwritten or deleted, so the old one is parked as `<exe>.old` and removed on the next start.

use super::{current_platform_key, is_newer_version};
use crate::error::{CoreError, Result};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The only entry extracted from an update archive.
pub const UPDATE_EXE_ENTRY: &str = "aPaste.exe";

/// Upper bound for the extracted executable, against a decompression bomb.
const MAX_EXE_BYTES: u64 = 256 * 1024 * 1024;

fn failure(message: impl Into<String>) -> CoreError {
    CoreError::Updater(message.into())
}

fn sibling(exe_path: &Path, suffix: &str) -> PathBuf {
    let mut name = exe_path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Whether files can be created and renamed next to `exe_path`, which an update needs.
///
/// False for an install in a protected folder, where the update is left to the release page.
pub fn can_replace_exe(exe_path: &Path) -> bool {
    let Some(dir) = exe_path.parent() else {
        return false;
    };
    if !exe_path.is_file() {
        return false;
    }
    let probe = dir.join(format!(".apaste-write-test-{}", std::process::id()));
    match std::fs::File::create(&probe) {
        Ok(file) => {
            drop(file);
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

/// Extract the new executable from the downloaded `archive` to `<exe_path>.new` and return that
/// path. Nothing else in the archive is read, so its other entries cannot reach the disk.
pub fn stage_update(archive: &Path, exe_path: &Path) -> Result<PathBuf> {
    let staged = sibling(exe_path, ".new");
    match extract_exe(archive, &staged) {
        Ok(()) => Ok(staged),
        Err(err) => {
            let _ = std::fs::remove_file(&staged);
            Err(err)
        }
    }
}

fn extract_exe(archive: &Path, out: &Path) -> Result<()> {
    let file = std::fs::File::open(archive)?;
    let mut zip = zip::ZipArchive::new(file)
        .map_err(|e| failure(format!("the update archive is not a valid zip: {e}")))?;
    let mut entry = zip
        .by_name(UPDATE_EXE_ENTRY)
        .map_err(|_| failure(format!("the update archive has no {UPDATE_EXE_ENTRY}")))?;
    if !entry.is_file() {
        return Err(failure(format!(
            "{UPDATE_EXE_ENTRY} in the update is not a file"
        )));
    }
    if entry.size() > MAX_EXE_BYTES {
        return Err(failure(format!(
            "{UPDATE_EXE_ENTRY} in the update is {} bytes, more than the {MAX_EXE_BYTES} allowed",
            entry.size()
        )));
    }

    let mut dest = std::fs::File::create(out)?;
    // Reading to the end makes the zip reader check the entry's CRC.
    let written = std::io::copy(&mut (&mut entry).take(MAX_EXE_BYTES + 1), &mut dest)?;
    if written > MAX_EXE_BYTES {
        return Err(failure(format!(
            "{UPDATE_EXE_ENTRY} in the update expands beyond {MAX_EXE_BYTES} bytes"
        )));
    }
    dest.sync_all()?;
    drop(dest);

    let mut header = [0u8; 2];
    std::fs::File::open(out)?
        .read_exact(&mut header)
        .map_err(|_| failure(format!("{UPDATE_EXE_ENTRY} in the update is empty")))?;
    if &header != b"MZ" {
        return Err(failure(format!(
            "{UPDATE_EXE_ENTRY} in the update is not a Windows executable"
        )));
    }
    Ok(())
}

/// Swap the staged executable in for `exe_path`, which may be the running one.
///
/// The old executable is renamed to `<exe_path>.old` first. If the new one cannot be moved in,
/// the old one is put back, so a failure never leaves the app without an executable.
pub fn apply_staged(staged: &Path, exe_path: &Path) -> Result<()> {
    let old = sibling(exe_path, ".old");
    if old.exists() {
        let _ = std::fs::remove_file(&old);
    }
    retry(|| std::fs::rename(exe_path, &old))
        .map_err(|e| failure(format!("could not move the current executable aside: {e}")))?;
    if let Err(err) = retry(|| std::fs::rename(staged, exe_path)) {
        let restored = match std::fs::rename(&old, exe_path) {
            Ok(()) => String::new(),
            Err(e) => format!("; putting the old executable back also failed: {e}"),
        };
        return Err(failure(format!(
            "could not move the new executable into place: {err}{restored}"
        )));
    }
    Ok(())
}

/// Retry briefly: antivirus scanners often hold a freshly written executable for a moment.
fn retry<T>(mut op: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    const ATTEMPTS: u64 = 10;
    let mut attempt = 1;
    loop {
        match op() {
            Ok(value) => return Ok(value),
            Err(err) if attempt == ATTEMPTS => return Err(err),
            Err(_) => {
                std::thread::sleep(Duration::from_millis(50));
                attempt += 1;
            }
        }
    }
}

/// Remove what an earlier update left beside the executable: the parked old one, and a staged
/// one that was never applied. Call once at startup, after the single-instance lock is held.
pub fn cleanup_leftovers(exe_path: &Path) {
    for suffix in [".old", ".new"] {
        let _ = std::fs::remove_file(sibling(exe_path, suffix));
    }
}

/// Delete everything in the downloads folder except archives of versions newer than
/// `current_version`, which may still be installed. Covers partial downloads and old releases.
pub fn prune_update_downloads(dir: &Path, current_version: &str) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let suffix = format!("-{}.zip", current_platform_key());
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let still_useful = name
            .strip_prefix("aPaste-")
            .and_then(|rest| rest.strip_suffix(&suffix))
            .is_some_and(|version| is_newer_version(current_version, version).unwrap_or(false));
        if !still_useful {
            let _ = std::fs::remove_file(&path);
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use std::io::Write as _;
    use tempfile::TempDir;

    const PAYLOAD: &[u8] = b"MZ pretend this is the new aPaste.exe";

    fn zip_with(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut buffer = std::io::Cursor::new(Vec::new());
        let mut writer = zip::ZipWriter::new(&mut buffer);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, data) in entries {
            writer.start_file(*name, options).unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap();
        buffer.into_inner()
    }

    struct Install {
        dir: TempDir,
        exe: PathBuf,
    }

    fn install() -> Install {
        let dir = TempDir::new().unwrap();
        let exe = dir.path().join("aPaste.exe");
        std::fs::write(&exe, b"MZ the old running executable").unwrap();
        Install { dir, exe }
    }

    fn write_archive(install: &Install, entries: &[(&str, &[u8])]) -> PathBuf {
        let path = install.dir.path().join("update.zip");
        std::fs::write(&path, zip_with(entries)).unwrap();
        path
    }

    #[test]
    fn stages_only_the_executable_entry() {
        let install = install();
        let archive = write_archive(
            &install,
            &[
                ("../escape.txt", b"outside"),
                ("nested/aPaste.exe", b"MZ decoy"),
                ("readme.txt", b"hello"),
                (UPDATE_EXE_ENTRY, PAYLOAD),
            ],
        );

        let staged = stage_update(&archive, &install.exe).unwrap();

        assert_eq!(staged, install.dir.path().join("aPaste.exe.new"));
        assert_eq!(std::fs::read(&staged).unwrap(), PAYLOAD);
        let mut names: Vec<_> = std::fs::read_dir(install.dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["aPaste.exe", "aPaste.exe.new", "update.zip"]);
        assert!(
            !install
                .dir
                .path()
                .parent()
                .unwrap()
                .join("escape.txt")
                .exists()
        );
    }

    #[test]
    fn refuses_archives_without_a_valid_executable() {
        let install = install();
        let cases: Vec<(&str, Vec<u8>)> = vec![
            ("no executable entry", zip_with(&[("other.exe", PAYLOAD)])),
            (
                "not a Windows executable",
                zip_with(&[(UPDATE_EXE_ENTRY, b"#!/bin/sh")]),
            ),
            ("empty executable", zip_with(&[(UPDATE_EXE_ENTRY, b"")])),
            ("not a zip at all", b"this is not a zip".to_vec()),
        ];
        for (label, bytes) in cases {
            let archive = install.dir.path().join("bad.zip");
            std::fs::write(&archive, bytes).unwrap();
            assert!(stage_update(&archive, &install.exe).is_err(), "{label}");
            assert!(
                !install.dir.path().join("aPaste.exe.new").exists(),
                "{label}: a failed stage must not leave a file behind"
            );
        }
        assert_eq!(
            std::fs::read(&install.exe).unwrap(),
            b"MZ the old running executable",
            "the installed executable is untouched"
        );
    }

    #[test]
    fn reads_the_zip_the_release_workflow_builds() {
        // Made by `Compress-Archive -Path dist/portable/*` over a folder holding only aPaste.exe,
        // the command release.yml runs. The payload is "MZ" followed by 40 repeated lines.
        const POWERSHELL_ZIP_B64: &str = "UEsDBBQAAAAIAE1hi12uUYicJQAAAOoDAAAKAAAAYVBhc3RlLmV4ZfONSgxILC5JVShJLS5RKEiszMlPTFHIycxL5RqVGJUYlRg2EgBQSwECFAAUAAAACABNYYtdrlGInCUAAADqAwAACgAAAAAAAAAAAAAAAAAAAAAAYVBhc3RlLmV4ZVBLBQYAAAAAAQABADgAAABNAAAAAAA=";
        use base64::Engine as _;
        let install = install();
        let archive = install.dir.path().join("release.zip");
        std::fs::write(
            &archive,
            base64::engine::general_purpose::STANDARD
                .decode(POWERSHELL_ZIP_B64)
                .unwrap(),
        )
        .unwrap();

        let staged = stage_update(&archive, &install.exe).unwrap();

        let expected = format!("MZ{}", "aPaste test payload line\n".repeat(40));
        assert_eq!(std::fs::read(staged).unwrap(), expected.as_bytes());
    }

    #[test]
    fn swaps_the_executable_and_parks_the_old_one() {
        let install = install();
        let staged = install.dir.path().join("aPaste.exe.new");
        std::fs::write(&staged, PAYLOAD).unwrap();
        // A leftover from an earlier update must not block this one.
        std::fs::write(install.dir.path().join("aPaste.exe.old"), b"stale").unwrap();

        apply_staged(&staged, &install.exe).unwrap();

        assert_eq!(std::fs::read(&install.exe).unwrap(), PAYLOAD);
        assert_eq!(
            std::fs::read(install.dir.path().join("aPaste.exe.old")).unwrap(),
            b"MZ the old running executable"
        );
        assert!(!staged.exists());
    }

    #[test]
    fn puts_the_old_executable_back_when_the_swap_fails() {
        let install = install();
        let missing = install.dir.path().join("aPaste.exe.new");

        let err = apply_staged(&missing, &install.exe)
            .unwrap_err()
            .to_string();

        assert!(err.contains("new executable"), "{err}");
        assert_eq!(
            std::fs::read(&install.exe).unwrap(),
            b"MZ the old running executable",
            "the app must still have an executable"
        );
    }

    #[test]
    fn cleans_up_after_an_update() {
        let install = install();
        for suffix in [".old", ".new"] {
            std::fs::write(sibling(&install.exe, suffix), b"x").unwrap();
        }
        cleanup_leftovers(&install.exe);
        assert!(!sibling(&install.exe, ".old").exists());
        assert!(!sibling(&install.exe, ".new").exists());
        assert!(install.exe.exists());
    }

    #[test]
    fn keeps_only_downloads_of_newer_versions() {
        let dir = TempDir::new().unwrap();
        let platform = current_platform_key();
        let keep = format!("aPaste-0.2.0-beta.10-{platform}.zip");
        let drop_names = [
            format!("aPaste-0.2.0-beta.2-{platform}.zip"),
            format!("aPaste-0.2.0-beta.3-{platform}.zip"),
            format!("aPaste-0.2.0-beta.10-{platform}.zip.part"),
            "download-3cd797b8".to_owned(),
            "notes.txt".to_owned(),
        ];
        for name in std::iter::once(&keep).chain(drop_names.iter()) {
            std::fs::write(dir.path().join(name), b"x").unwrap();
        }
        std::fs::create_dir(dir.path().join("subdir")).unwrap();

        prune_update_downloads(dir.path(), "0.2.0-beta.3");

        assert!(
            dir.path().join(&keep).exists(),
            "beta.10 is newer than beta.3"
        );
        for name in &drop_names {
            assert!(!dir.path().join(name).exists(), "{name} should be removed");
        }
        assert!(dir.path().join("subdir").is_dir(), "folders are left alone");
    }

    #[test]
    fn detects_whether_the_install_folder_is_writable() {
        let install = install();
        assert!(can_replace_exe(&install.exe));
        assert!(!can_replace_exe(&install.dir.path().join("missing.exe")));
        assert!(!can_replace_exe(
            &install.dir.path().join("no-such-dir").join("aPaste.exe")
        ));
    }
}

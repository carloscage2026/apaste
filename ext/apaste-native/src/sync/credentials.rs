//! Credential storage for S3 secret access keys and E2E encryption passphrases.
//!
//! Uses the OS native keyring (`dev.apaste.app`) in production and falls back cleanly
//! to a `0600` JSON file inside `<data_dir>` when the OS keyring is unavailable or
//! when running with an isolated/test `data_dir`.

use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::Write,
    path::PathBuf,
    sync::Mutex,
};

#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

const KEYRING_SERVICE: &str = "dev.apaste.app";
const CREDENTIALS_FILE: &str = "credentials.json";

/// Credential key for the S3 secret access key.
pub const SECRET_ACCESS_KEY: &str = "s3_secret_access_key";
/// Credential key for the E2E encryption passphrase.
pub const ENCRYPTION_PASSPHRASE: &str = "s3_encryption_passphrase";

/// Stores and retrieves sensitive S3 sync credentials without ever logging secrets.
pub struct CredentialStore {
    data_dir: PathBuf,
    use_os_keychain: bool,
    lock: Mutex<()>,
}

impl std::fmt::Debug for CredentialStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CredentialStore")
            .field("data_dir", &self.data_dir)
            .field("use_os_keychain", &self.use_os_keychain)
            .finish()
    }
}

impl CredentialStore {
    /// Creates a credential store bound to `data_dir`.
    ///
    /// When `use_os_keychain` is `false` (e.g. in tests or custom `data_dir` sessions),
    /// credentials stay isolated inside `<data_dir>/credentials.json`.
    #[must_use]
    pub fn new(data_dir: impl Into<PathBuf>, use_os_keychain: bool) -> Self {
        Self {
            data_dir: data_dir.into(),
            use_os_keychain: cfg!(not(test)) && use_os_keychain,
            lock: Mutex::new(()),
        }
    }

    /// Saves a credential value for `key`.
    pub fn set(&self, key: &str, value: &str) -> Result<(), String> {
        let _guard = self
            .lock
            .lock()
            .map_err(|_| "credential store lock poisoned".to_owned())?;

        if self.use_os_keychain {
            match keyring::Entry::new(KEYRING_SERVICE, key) {
                Ok(entry) => match entry.set_password(value) {
                    Ok(()) => {
                        let _ = self.delete_fallback_locked(key);
                        return Ok(());
                    }
                    Err(err) => {
                        log::debug!(
                            "OS keyring unavailable while saving {key} ({err}); falling back to local file"
                        );
                    }
                },
                Err(err) => {
                    log::debug!(
                        "OS keyring entry init failed for {key} ({err}); falling back to local file"
                    );
                }
            }
        }

        self.set_fallback_locked(key, value)
    }

    /// Reads a credential value for `key`, returning `None` if unset.
    pub fn get(&self, key: &str) -> Result<Option<String>, String> {
        let _guard = self
            .lock
            .lock()
            .map_err(|_| "credential store lock poisoned".to_owned())?;

        if self.use_os_keychain
            && let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, key)
        {
            match entry.get_password() {
                Ok(val) if !val.is_empty() => return Ok(Some(val)),
                Ok(_) | Err(keyring::Error::NoEntry) => {}
                Err(err) => {
                    log::debug!("OS keyring read failed for {key} ({err}); checking fallback file");
                }
            }
        }

        self.get_fallback_locked(key)
    }

    /// Deletes a stored credential value for `key`.
    pub fn delete(&self, key: &str) -> Result<(), String> {
        let _guard = self
            .lock
            .lock()
            .map_err(|_| "credential store lock poisoned".to_owned())?;

        if self.use_os_keychain
            && let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, key)
        {
            let _ = entry.delete_credential();
        }

        self.delete_fallback_locked(key)
    }

    /// Returns whether a non-empty credential exists for `key`.
    pub fn has(&self, key: &str) -> Result<bool, String> {
        Ok(self.get(key)?.is_some_and(|v| !v.is_empty()))
    }

    fn fallback_path(&self) -> PathBuf {
        self.data_dir.join(CREDENTIALS_FILE)
    }

    fn read_fallback_map_locked(&self) -> Result<BTreeMap<String, String>, String> {
        let path = self.fallback_path();
        if !path.exists() {
            return Ok(BTreeMap::new());
        }
        let raw = fs::read_to_string(&path)
            .map_err(|e| format!("failed to read credential fallback file: {e}"))?;
        if raw.trim().is_empty() {
            return Ok(BTreeMap::new());
        }
        serde_json::from_str(&raw)
            .map_err(|e| format!("failed to parse credential fallback file: {e}"))
    }

    fn write_fallback_map_locked(&self, map: &BTreeMap<String, String>) -> Result<(), String> {
        let path = self.fallback_path();
        if map.is_empty() {
            if path.exists() {
                fs::remove_file(&path)
                    .map_err(|e| format!("failed to remove empty credential file: {e}"))?;
            }
            return Ok(());
        }

        fs::create_dir_all(&self.data_dir)
            .map_err(|e| format!("failed to create credential dir: {e}"))?;
        let json = serde_json::to_string_pretty(map)
            .map_err(|e| format!("failed to serialize credentials: {e}"))?;
        let tmp_path = self
            .data_dir
            .join(format!(".tmp_creds_{}.json", std::process::id()));

        let mut opts = OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        opts.mode(0o600);

        let mut file = opts
            .open(&tmp_path)
            .map_err(|e| format!("failed to open temp credential file: {e}"))?;
        file.write_all(json.as_bytes())
            .map_err(|e| format!("failed to write credential file: {e}"))?;
        file.sync_all()
            .map_err(|e| format!("failed to flush credential file: {e}"))?;

        #[cfg(unix)]
        {
            let perms = fs::Permissions::from_mode(0o600);
            fs::set_permissions(&tmp_path, perms)
                .map_err(|e| format!("failed to chmod credential file: {e}"))?;
        }

        fs::rename(&tmp_path, &path)
            .map_err(|e| format!("failed to commit credential file: {e}"))?;
        Ok(())
    }

    fn get_fallback_locked(&self, key: &str) -> Result<Option<String>, String> {
        let map = self.read_fallback_map_locked()?;
        Ok(map.get(key).filter(|v| !v.is_empty()).cloned())
    }

    fn set_fallback_locked(&self, key: &str, value: &str) -> Result<(), String> {
        let mut map = self.read_fallback_map_locked()?;
        map.insert(key.to_owned(), value.to_owned());
        self.write_fallback_map_locked(&map)
    }

    fn delete_fallback_locked(&self, key: &str) -> Result<(), String> {
        let mut map = self.read_fallback_map_locked()?;
        if map.remove(key).is_some() {
            self.write_fallback_map_locked(&map)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn stores_reads_and_deletes_isolated_credentials() {
        let dir = tempdir().unwrap();
        let store = CredentialStore::new(dir.path(), true);

        assert!(!store.has(SECRET_ACCESS_KEY).unwrap());
        store.set(SECRET_ACCESS_KEY, "super-secret-key").unwrap();
        store.set(ENCRYPTION_PASSPHRASE, "correct horse").unwrap();

        assert!(store.has(SECRET_ACCESS_KEY).unwrap());
        assert_eq!(
            store.get(SECRET_ACCESS_KEY).unwrap().as_deref(),
            Some("super-secret-key")
        );
        assert_eq!(
            store.get(ENCRYPTION_PASSPHRASE).unwrap().as_deref(),
            Some("correct horse")
        );

        #[cfg(unix)]
        {
            let mode = fs::metadata(dir.path().join(CREDENTIALS_FILE))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }

        store.delete(SECRET_ACCESS_KEY).unwrap();
        assert!(!store.has(SECRET_ACCESS_KEY).unwrap());
        assert!(store.has(ENCRYPTION_PASSPHRASE).unwrap());

        store.delete(ENCRYPTION_PASSPHRASE).unwrap();
        assert!(!dir.path().join(CREDENTIALS_FILE).exists());
    }
}

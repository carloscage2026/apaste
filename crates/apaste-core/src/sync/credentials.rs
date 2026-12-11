use crate::error::{CoreError, Result};
use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use zeroize::Zeroize;

static CRED_TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

const KEYRING_SERVICE: &str = "dev.apaste.app";
pub const SECRET_KEY_NAME: &str = "s3_secret_access_key";
pub const PASSPHRASE_KEY_NAME: &str = "s3_encryption_passphrase";

/// Redacted wrapper for secret strings.
#[derive(Clone, Default)]
pub struct SecretString(String);

impl SecretString {
    pub fn new(value: String) -> Self {
        Self(value)
    }

    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl Drop for SecretString {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretString([REDACTED])")
    }
}

/// Credential store backed by OS keyring with atomic `0o600` file fallback.
#[derive(Debug, Clone)]
pub struct CredentialStore {
    fallback_path: PathBuf,
    use_os_keyring: bool,
}

impl CredentialStore {
    pub fn new(data_dir: &Path, use_os_keyring: bool) -> Self {
        Self {
            fallback_path: data_dir.join("credentials.json"),
            use_os_keyring: use_os_keyring && !cfg!(test),
        }
    }

    pub fn get(&self, key: &str) -> Result<Option<SecretString>> {
        if self.use_os_keyring
            && let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, key)
            && let Ok(val) = entry.get_password()
            && !val.is_empty()
        {
            return Ok(Some(SecretString::new(val)));
        }
        let map = self.read_fallback_map()?;
        Ok(map
            .get(key)
            .filter(|v| !v.is_empty())
            .cloned()
            .map(SecretString::new))
    }

    pub fn has(&self, key: &str) -> bool {
        self.get(key).ok().flatten().is_some()
    }

    pub fn set(&self, key: &str, value: &str) -> Result<()> {
        if value.is_empty() {
            return self.delete(key);
        }
        if self.use_os_keyring
            && let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, key)
            && entry.set_password(value).is_ok()
        {
            let _ = self.delete_from_fallback(key);
            return Ok(());
        }
        let mut map = self.read_fallback_map()?;
        map.insert(key.to_owned(), value.to_owned());
        self.write_fallback_map(&map)
    }

    pub fn delete(&self, key: &str) -> Result<()> {
        if self.use_os_keyring
            && let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, key)
        {
            let _ = entry.delete_credential();
        }
        self.delete_from_fallback(key)
    }

    fn delete_from_fallback(&self, key: &str) -> Result<()> {
        let mut map = self.read_fallback_map()?;
        if map.remove(key).is_some() {
            self.write_fallback_map(&map)?;
        }
        Ok(())
    }

    fn read_fallback_map(&self) -> Result<BTreeMap<String, String>> {
        if !self.fallback_path.exists() {
            return Ok(BTreeMap::new());
        }
        let raw = fs::read_to_string(&self.fallback_path)?;
        let map = serde_json::from_str(&raw).unwrap_or_default();
        Ok(map)
    }

    fn write_fallback_map(&self, map: &BTreeMap<String, String>) -> Result<()> {
        if map.is_empty() {
            if self.fallback_path.exists() {
                let _ = fs::remove_file(&self.fallback_path);
            }
            return Ok(());
        }
        if let Some(parent) = self.fallback_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let payload = serde_json::to_vec_pretty(map)?;
        let seq = CRED_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp = self.fallback_path.with_file_name(format!(
            ".tmp_{}_{}_credentials.json",
            std::process::id(),
            seq
        ));
        #[cfg(unix)]
        {
            use std::io::Write as _;
            use std::os::unix::fs::OpenOptionsExt as _;
            let mut f = fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&tmp)?;
            f.write_all(&payload)?;
        }
        #[cfg(not(unix))]
        {
            fs::write(&tmp, payload)?;
        }
        if let Err(err) = fs::rename(&tmp, &self.fallback_path) {
            let _ = fs::remove_file(&tmp);
            return Err(CoreError::Credential(err.to_string()));
        }
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn stores_and_deletes_fallback_credentials() {
        let tmp = TempDir::new().unwrap();
        let store = CredentialStore::new(tmp.path(), false);
        assert!(!store.has(SECRET_KEY_NAME));
        store.set(SECRET_KEY_NAME, "my-secret").unwrap();
        assert!(store.has(SECRET_KEY_NAME));
        assert_eq!(
            store.get(SECRET_KEY_NAME).unwrap().unwrap().expose(),
            "my-secret"
        );
        store.delete(SECRET_KEY_NAME).unwrap();
        assert!(!store.has(SECRET_KEY_NAME));
        assert!(!tmp.path().join("credentials.json").exists());
    }
}

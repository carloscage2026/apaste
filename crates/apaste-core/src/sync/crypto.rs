use crate::error::{CoreError, Result};
use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use hmac::Hmac;
use pbkdf2::pbkdf2;
use rand::RngCore;
use rand::rngs::OsRng;
use sha2::Sha256;
use zeroize::Zeroize;

const MAGIC: &[u8; 4] = b"APST";
const VERSION: u8 = 1;
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 12;
const TAG_LEN: usize = 16;
const HEADER_LEN: usize = 4 + 1 + SALT_LEN + NONCE_LEN;
const MIN_ENVELOPE_LEN: usize = HEADER_LEN + TAG_LEN;
const PBKDF2_ITERATIONS: u32 = 100_000;

/// Returns true if bytes match the `APST` v1 encrypted binary envelope header.
pub fn is_encrypted_envelope(data: &[u8]) -> bool {
    data.len() >= MIN_ENVELOPE_LEN && data.starts_with(MAGIC) && data[4] == VERSION
}

/// Encrypt arbitrary plaintext bytes into the `APST` v1 envelope:
/// `magic("APST", 4B) || version(1u8) || salt(16B) || nonce(12B) || ciphertext+tag`.
pub fn encrypt_envelope(plaintext: &[u8], passphrase: &str) -> Result<Vec<u8>> {
    if passphrase.is_empty() {
        return Err(CoreError::Crypto(
            "encryption passphrase cannot be empty".to_owned(),
        ));
    }

    let mut salt = [0u8; SALT_LEN];
    let mut nonce_bytes = [0u8; NONCE_LEN];
    OsRng.fill_bytes(&mut salt);
    OsRng.fill_bytes(&mut nonce_bytes);

    let mut key = derive_key(passphrase, &salt)?;
    let cipher = Aes256Gcm::new_from_slice(&key)
        .map_err(|_| CoreError::Crypto("failed to initialize AES-256-GCM cipher".to_owned()))?;
    key.zeroize();

    let nonce = Nonce::from_slice(&nonce_bytes);
    let ciphertext = cipher
        .encrypt(nonce, plaintext)
        .map_err(|_| CoreError::Crypto("encryption failed".to_owned()))?;

    let mut out = Vec::with_capacity(HEADER_LEN + ciphertext.len());
    out.extend_from_slice(MAGIC);
    out.push(VERSION);
    out.extend_from_slice(&salt);
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

/// Decrypt an `APST` v1 envelope using the supplied passphrase.
pub fn decrypt_envelope(envelope: &[u8], passphrase: &str) -> Result<Vec<u8>> {
    if !is_encrypted_envelope(envelope) {
        return Err(CoreError::Crypto(
            "invalid or unsupported encrypted envelope".to_owned(),
        ));
    }
    if passphrase.is_empty() {
        return Err(CoreError::Crypto(
            "encrypted object requires an encryption passphrase".to_owned(),
        ));
    }

    let salt = &envelope[5..5 + SALT_LEN];
    let nonce_bytes = &envelope[5 + SALT_LEN..HEADER_LEN];
    let ciphertext = &envelope[HEADER_LEN..];

    let mut key = derive_key(passphrase, salt)?;
    let cipher = Aes256Gcm::new_from_slice(&key)
        .map_err(|_| CoreError::Crypto("failed to initialize AES-256-GCM cipher".to_owned()))?;
    key.zeroize();

    let nonce = Nonce::from_slice(nonce_bytes);
    cipher.decrypt(nonce, ciphertext).map_err(|_| {
        CoreError::Crypto("decryption failed (wrong passphrase or corrupted payload)".to_owned())
    })
}

fn derive_key(passphrase: &str, salt: &[u8]) -> Result<[u8; 32]> {
    let mut key = [0u8; 32];
    pbkdf2::<Hmac<Sha256>>(passphrase.as_bytes(), salt, PBKDF2_ITERATIONS, &mut key)
        .map_err(|_| CoreError::Crypto("PBKDF2 key derivation failed".to_owned()))?;
    Ok(key)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_apst_v1_envelope() {
        let payload = r#"{"hello":"world","cjk":"剪贴板"}"#.as_bytes();
        let encrypted = encrypt_envelope(payload, "super-secret").unwrap();
        assert!(is_encrypted_envelope(&encrypted));
        assert_ne!(encrypted.as_slice(), payload);

        let decrypted = decrypt_envelope(&encrypted, "super-secret").unwrap();
        assert_eq!(decrypted, payload);

        assert!(decrypt_envelope(&encrypted, "wrong-pass").is_err());
        assert!(decrypt_envelope(&encrypted, "").is_err());
    }
}

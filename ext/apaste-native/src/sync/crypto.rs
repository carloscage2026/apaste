//! Pure-Rust AES-256-GCM + PBKDF2-HMAC-SHA256 end-to-end encryption for synced payloads.
//!
//! Binary envelope format:
//! `magic("APST") || version(1u8) || salt(16 bytes) || nonce(12 bytes) || ciphertext+tag`

use aes_gcm::{
    Aes256Gcm, Nonce,
    aead::{Aead, KeyInit},
};
use pbkdf2::pbkdf2_hmac;
use rand::{RngCore, rngs::OsRng};
use sha2::Sha256;

use super::SyncError;

const MAGIC: &[u8; 4] = b"APST";
const VERSION: u8 = 1;
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 12;
const TAG_LEN: usize = 16;
const HEADER_LEN: usize = 4 + 1 + SALT_LEN + NONCE_LEN;
const PBKDF2_ITERATIONS: u32 = 100_000;

/// Encrypts `plaintext` with a random 16-byte salt and 12-byte nonce using AES-256-GCM
/// and PBKDF2-HMAC-SHA256 (`100_000` iterations).
pub fn encrypt(plaintext: &[u8], passphrase: &str) -> Result<Vec<u8>, SyncError> {
    if passphrase.is_empty() {
        return Err(SyncError::Crypto(
            "encryption passphrase cannot be empty".to_owned(),
        ));
    }

    let mut salt = [0u8; SALT_LEN];
    let mut nonce_bytes = [0u8; NONCE_LEN];
    OsRng.fill_bytes(&mut salt);
    OsRng.fill_bytes(&mut nonce_bytes);

    let mut key = [0u8; 32];
    pbkdf2_hmac::<Sha256>(passphrase.as_bytes(), &salt, PBKDF2_ITERATIONS, &mut key);
    let cipher = Aes256Gcm::new_from_slice(&key)
        .map_err(|e| SyncError::Crypto(format!("invalid AES-256 key: {e}")))?;
    key.fill(0);

    let nonce = Nonce::from_slice(&nonce_bytes);
    let ciphertext = cipher
        .encrypt(nonce, plaintext)
        .map_err(|_| SyncError::Crypto("AES-GCM encryption failed".to_owned()))?;

    let mut out = Vec::with_capacity(HEADER_LEN + ciphertext.len());
    out.extend_from_slice(MAGIC);
    out.push(VERSION);
    out.extend_from_slice(&salt);
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

/// Decrypts an `APST` binary envelope produced by [`encrypt`].
pub fn decrypt(envelope: &[u8], passphrase: &str) -> Result<Vec<u8>, SyncError> {
    if passphrase.is_empty() {
        return Err(SyncError::Crypto(
            "encryption passphrase cannot be empty".to_owned(),
        ));
    }
    if envelope.len() < HEADER_LEN + TAG_LEN || &envelope[..4] != MAGIC {
        return Err(SyncError::Crypto(
            "invalid encrypted payload header".to_owned(),
        ));
    }
    if envelope[4] != VERSION {
        return Err(SyncError::Crypto(format!(
            "unsupported encryption envelope version: {}",
            envelope[4]
        )));
    }

    let salt = &envelope[5..5 + SALT_LEN];
    let nonce_bytes = &envelope[5 + SALT_LEN..HEADER_LEN];
    let ciphertext = &envelope[HEADER_LEN..];

    let mut key = [0u8; 32];
    pbkdf2_hmac::<Sha256>(passphrase.as_bytes(), salt, PBKDF2_ITERATIONS, &mut key);
    let cipher = Aes256Gcm::new_from_slice(&key)
        .map_err(|e| SyncError::Crypto(format!("invalid AES-256 key: {e}")))?;
    key.fill(0);

    let nonce = Nonce::from_slice(nonce_bytes);
    cipher.decrypt(nonce, ciphertext).map_err(|_| {
        SyncError::Crypto("decryption failed (wrong passphrase or corrupted payload)".to_owned())
    })
}

/// Returns `true` when `bytes` begins with a valid `APST` envelope prefix and minimum tag length.
#[must_use]
pub fn is_encrypted_envelope(bytes: &[u8]) -> bool {
    bytes.len() >= HEADER_LEN + TAG_LEN && &bytes[..4] == MAGIC
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_encrypt_and_decrypt() {
        let plaintext = b"hello apaste encrypted payload \x00\x01\xff";
        let env = encrypt(plaintext, "correct-horse-battery-staple").unwrap();
        assert!(is_encrypted_envelope(&env));
        assert_eq!(&env[..4], b"APST");
        assert_eq!(env[4], 1);
        assert_ne!(&env[HEADER_LEN..], plaintext);

        let recovered = decrypt(&env, "correct-horse-battery-staple").unwrap();
        assert_eq!(recovered, plaintext);
    }

    #[test]
    fn rejects_wrong_passphrase_and_corrupted_ciphertext() {
        let plaintext = b"sensitive clipboard secret";
        let mut env = encrypt(plaintext, "right-passphrase").unwrap();

        assert!(decrypt(&env, "wrong-passphrase").is_err());

        // Flip a byte in ciphertext+tag
        let last = env.len() - 1;
        env[last] ^= 0xFF;
        assert!(decrypt(&env, "right-passphrase").is_err());

        // Non-envelope bytes
        assert!(!is_encrypted_envelope(b"{\"id\":\"123\"}"));
        assert!(decrypt(b"{\"id\":\"123\"}", "right-passphrase").is_err());
    }
}

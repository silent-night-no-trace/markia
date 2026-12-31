use std::collections::HashMap;
use std::sync::Mutex;

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    XChaCha20Poly1305, XNonce,
};
use rand::RngCore;
use sha2::{Digest, Sha256};
use zeroize::Zeroize;

use crate::{Result, SyncError};

const MAGIC: &[u8; 4] = b"ONEC";
const ENVELOPE_VERSION: u8 = 0x01;
const NONCE_LEN: usize = 24;
const KEY_CHECK_PLAINTEXT: &[u8] = b"markia-key-check-v1";
const LEGACY_KEY_CHECK_PLAINTEXT: &[u8] = b"opennote-key-check-v1";

/// OWASP-recommended Argon2id mobile-safe default (19 MiB, t=2, p=1) — safe inside
/// iOS 120 MB extensions while resisting GPU cracking.
pub const DEFAULT_ARGON2_MEM_KIB: u32 = 19_456;
pub const DEFAULT_ARGON2_ITERATIONS: u32 = 2;
pub const DEFAULT_ARGON2_PARALLELISM: u32 = 1;

#[derive(Clone)]
pub struct VaultKey([u8; 32]);

impl Drop for VaultKey {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl VaultKey {
    /// Derive a 32-byte master key from user passphrase using Argon2id.
    pub fn derive(
        passphrase: &str,
        salt: &[u8],
        mem_kib: u32,
        iterations: u32,
        parallelism: u32,
    ) -> Result<Self> {
        let params = Params::new(mem_kib, iterations, parallelism, Some(32))
            .map_err(|e| SyncError::Crypto(e.to_string()))?;
        let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
        let mut key = [0u8; 32];
        argon2
            .hash_password_into(passphrase.as_bytes(), salt, &mut key)
            .map_err(|e| SyncError::Crypto(e.to_string()))?;
        Ok(Self(key))
    }

    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// Encrypt payload into `"ONEC" || 0x01 || nonce(24) || ciphertext+tag`.
    pub fn encrypt_envelope(&self, plaintext: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
        let cipher = XChaCha20Poly1305::new((&self.0).into());
        let mut nonce_bytes = [0u8; NONCE_LEN];
        rand::thread_rng().fill_bytes(&mut nonce_bytes);
        let nonce = XNonce::from_slice(&nonce_bytes);

        let ciphertext = cipher
            .encrypt(
                nonce,
                Payload {
                    msg: plaintext,
                    aad,
                },
            )
            .map_err(|e| SyncError::Crypto(e.to_string()))?;

        let mut out = Vec::with_capacity(4 + 1 + NONCE_LEN + ciphertext.len());
        out.extend_from_slice(MAGIC);
        out.push(ENVELOPE_VERSION);
        out.extend_from_slice(&nonce_bytes);
        out.extend_from_slice(&ciphertext);
        Ok(out)
    }

    pub fn decrypt_envelope(&self, envelope: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
        let header_len = 4 + 1 + NONCE_LEN;
        if envelope.len() < header_len + 16 {
            return Err(SyncError::Crypto("envelope truncated".to_string()));
        }
        if &envelope[0..4] != MAGIC {
            return Err(SyncError::Crypto("invalid envelope magic".to_string()));
        }
        if envelope[4] != ENVELOPE_VERSION {
            return Err(SyncError::Crypto(format!(
                "unsupported envelope version: {}",
                envelope[4]
            )));
        }

        let nonce = XNonce::from_slice(&envelope[5..header_len]);
        let ciphertext = &envelope[header_len..];
        let cipher = XChaCha20Poly1305::new((&self.0).into());
        cipher
            .decrypt(
                nonce,
                Payload {
                    msg: ciphertext,
                    aad,
                },
            )
            .map_err(|_| SyncError::Crypto("decryption failed (wrong key or tampered data)".into()))
    }

    pub fn create_key_check(&self, vault_id: &str) -> Result<Vec<u8>> {
        self.encrypt_envelope(KEY_CHECK_PLAINTEXT, vault_id.as_bytes())
    }

    pub fn verify_key_check(&self, vault_id: &str, check_envelope: &[u8]) -> bool {
        self.decrypt_envelope(check_envelope, vault_id.as_bytes())
            .map(|pt| pt == KEY_CHECK_PLAINTEXT || pt == LEGACY_KEY_CHECK_PLAINTEXT)
            .unwrap_or(false)
    }
}

/// In-memory session cache for derived `VaultKey`s so repeated background syncs on
/// desktop/mobile do not re-allocate 19–64 MiB Argon2id memory blocks on every cycle.
#[derive(Default)]
pub struct VaultKeyCache {
    entries: Mutex<HashMap<String, VaultKey>>,
}

impl VaultKeyCache {
    pub fn new() -> Self {
        Self::default()
    }

    fn cache_fingerprint(
        vault_id: &str,
        passphrase: &str,
        salt: &[u8],
        mem_kib: u32,
        iterations: u32,
        parallelism: u32,
    ) -> String {
        let mut hasher = Sha256::new();
        hasher.update(vault_id.as_bytes());
        hasher.update(b":");
        hasher.update(salt);
        hasher.update(b":");
        hasher.update(mem_kib.to_le_bytes());
        hasher.update(iterations.to_le_bytes());
        hasher.update(parallelism.to_le_bytes());
        hasher.update(b":");
        hasher.update(passphrase.as_bytes());
        hex::encode(hasher.finalize())
    }

    pub fn get_or_derive(
        &self,
        vault_id: &str,
        passphrase: &str,
        salt: &[u8],
        mem_kib: u32,
        iterations: u32,
        parallelism: u32,
    ) -> Result<VaultKey> {
        let fp = Self::cache_fingerprint(
            vault_id,
            passphrase,
            salt,
            mem_kib,
            iterations,
            parallelism,
        );
        {
            let guard = self.entries.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(existing) = guard.get(&fp) {
                return Ok(existing.clone());
            }
        }
        let derived = VaultKey::derive(passphrase, salt, mem_kib, iterations, parallelism)?;
        {
            let mut guard = self.entries.lock().unwrap_or_else(|p| p.into_inner());
            if guard.len() >= 16 {
                guard.clear();
            }
            guard.insert(fp, derived.clone());
        }
        Ok(derived)
    }

    pub fn clear(&self) {
        let mut guard = self.entries.lock().unwrap_or_else(|p| p.into_inner());
        guard.clear();
    }
}

pub fn compress_zstd(data: &[u8]) -> Result<Vec<u8>> {
    zstd::encode_all(data, 3).map_err(|e| SyncError::Crypto(e.to_string()))
}

pub fn decompress_zstd(data: &[u8]) -> Result<Vec<u8>> {
    zstd::decode_all(data).map_err(|e| SyncError::Crypto(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypt_decrypt_and_key_cache_roundtrip() {
        let cache = VaultKeyCache::new();
        let key = cache
            .get_or_derive("vault-1", "my-strong-passphrase", b"0123456789abcdef", 8192, 1, 1)
            .unwrap();
        // Second lookup hits cache instantaneously
        let key2 = cache
            .get_or_derive("vault-1", "my-strong-passphrase", b"0123456789abcdef", 8192, 1, 1)
            .unwrap();

        let aad = b"vault-1:notes/hello.md";
        let payload = b"# Secret Note\nHello XChaCha20-Poly1305!";

        let enc = key.encrypt_envelope(payload, aad).unwrap();
        assert_eq!(&enc[0..4], b"ONEC");

        let dec = key2.decrypt_envelope(&enc, aad).unwrap();
        assert_eq!(dec, payload);

        assert!(key.decrypt_envelope(&enc, b"wrong-aad").is_err());

        let check = key.create_key_check("vault-1").unwrap();
        assert!(key.verify_key_check("vault-1", &check));
        assert!(!key.verify_key_check("vault-2", &check));
    }
}

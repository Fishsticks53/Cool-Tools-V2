//! AES-256-GCM with a fresh 96-bit nonce per encryption (FR-KV-002). The
//! associated data binds each ciphertext to its secret's id, version,
//! service and name, so records can't be swapped inside the file.

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use cooltools_core::{AppError, ErrorCode, error::Result};
use zeroize::Zeroizing;

pub const KEY_LEN: usize = 32;
pub const NONCE_LEN: usize = 12;

/// The master key, wiped on drop.
pub struct MasterKey(Zeroizing<[u8; KEY_LEN]>);

impl MasterKey {
    /// A new random key from the operating system's generator.
    pub fn generate() -> Result<Self> {
        let mut k = Zeroizing::new([0u8; KEY_LEN]);
        cooltools_platform::secure::random_bytes(k.as_mut())?;
        Ok(MasterKey(k))
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        if bytes.len() != KEY_LEN {
            return Err(AppError::new(
                ErrorCode::Corrupt,
                "The vault key has the wrong length, so the vault can't be opened.",
            ));
        }
        let mut k = Zeroizing::new([0u8; KEY_LEN]);
        k.copy_from_slice(bytes);
        Ok(MasterKey(k))
    }

    pub fn bytes(&self) -> &[u8] {
        self.0.as_ref()
    }

    fn cipher(&self) -> Aes256Gcm {
        // A 32-byte slice always converts to an AES-256 key.
        let key = Key::<Aes256Gcm>::try_from(&self.0[..]).unwrap_or_default();
        Aes256Gcm::new(&key)
    }
}

impl std::fmt::Debug for MasterKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MasterKey(<redacted>)")
    }
}

/// Associated data: length-prefixed fields so no two records can share it.
pub fn aad(id: &str, version: u32, service: &str, name: &str) -> Vec<u8> {
    let mut v = b"cooltools-vault-v5".to_vec();
    for field in [id, &version.to_string(), service, name] {
        v.extend_from_slice(&(field.len() as u32).to_be_bytes());
        v.extend_from_slice(field.as_bytes());
    }
    v
}

pub fn encrypt_with_nonce(
    key: &MasterKey,
    nonce: &[u8; NONCE_LEN],
    plaintext: &[u8],
    aad: &[u8],
) -> Result<Vec<u8>> {
    let n = Nonce::try_from(&nonce[..]).unwrap_or_default();
    key.cipher()
        .encrypt(
            &n,
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| AppError::new(ErrorCode::Internal, "Encryption failed."))
}

/// Encrypts with a fresh random nonce; returns (nonce, ciphertext+tag).
pub fn encrypt(
    key: &MasterKey,
    plaintext: &[u8],
    aad: &[u8],
) -> Result<([u8; NONCE_LEN], Vec<u8>)> {
    let mut nonce = [0u8; NONCE_LEN];
    cooltools_platform::secure::random_bytes(&mut nonce)?;
    let ct = encrypt_with_nonce(key, &nonce, plaintext, aad)?;
    Ok((nonce, ct))
}

pub fn decrypt(
    key: &MasterKey,
    nonce: &[u8],
    ciphertext: &[u8],
    aad: &[u8],
) -> Result<Zeroizing<Vec<u8>>> {
    let bad = || {
        AppError::new(
            ErrorCode::Corrupt,
            "This secret failed its integrity check. The vault file may have been changed outside Cool Tools.",
        )
    };
    if nonce.len() != NONCE_LEN {
        return Err(bad());
    }
    let n = Nonce::try_from(nonce).map_err(|_| bad())?;
    key.cipher()
        .decrypt(
            &n,
            Payload {
                msg: ciphertext,
                aad,
            },
        )
        .map(Zeroizing::new)
        .map_err(|_| bad())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hex;

    fn zero_key() -> MasterKey {
        MasterKey::from_bytes(&[0u8; 32]).unwrap()
    }

    /// McGrew and Viega, "The Galois/Counter Mode of Operation", test case 13.
    #[test]
    fn vector_empty_plaintext() {
        let ct = encrypt_with_nonce(&zero_key(), &[0u8; 12], b"", b"").unwrap();
        assert_eq!(hex::encode(&ct), "530f8afbc74536b9a963b4f1c4cb738b");
    }

    /// Test case 14: one zero block.
    #[test]
    fn vector_one_block() {
        let ct = encrypt_with_nonce(&zero_key(), &[0u8; 12], &[0u8; 16], b"").unwrap();
        assert_eq!(
            hex::encode(&ct),
            "cea7403d4d606b6e074ec5d3baf39d18d0d1c8a799996bf0265b98b5d48ab919"
        );
    }

    #[test]
    fn round_trip_and_tamper_detection() {
        let key = MasterKey::generate().unwrap();
        let a = aad("id1", 1, "openai", "prod");
        let (nonce, ct) = encrypt(&key, b"sk-123", &a).unwrap();
        assert_eq!(&decrypt(&key, &nonce, &ct, &a).unwrap()[..], b"sk-123");
        // Different associated data: rejected.
        assert!(decrypt(&key, &nonce, &ct, &aad("id1", 1, "openai", "dev")).is_err());
        // Flipped ciphertext bit: rejected.
        let mut bad = ct.clone();
        bad[0] ^= 1;
        assert!(decrypt(&key, &nonce, &bad, &a).is_err());
        // Wrong key: rejected.
        assert!(decrypt(&MasterKey::generate().unwrap(), &nonce, &ct, &a).is_err());
        // Fresh nonce every time.
        let (n2, _) = encrypt(&key, b"sk-123", &a).unwrap();
        assert_ne!(nonce, n2);
    }

    #[test]
    fn aad_fields_cannot_run_together() {
        assert_ne!(aad("i", 1, "a:b", "c"), aad("i", 1, "a", "b:c"));
        assert_ne!(aad("i", 1, "ab", "c"), aad("i", 1, "a", "bc"));
    }

    #[test]
    fn key_debug_is_redacted() {
        assert_eq!(format!("{:?}", zero_key()), "MasterKey(<redacted>)");
        assert!(MasterKey::from_bytes(&[1, 2, 3]).is_err());
    }
}

//! The vault file: JSON with metadata in the clear and each value as
//! AES-GCM ciphertext. Written atomically. The master key lives in a
//! separate DPAPI file next to it.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const VAULT_FILE: &str = "vault.json";
pub const KEY_FILE: &str = "master.key.dpapi";
pub const KIND: &str = "cooltools-vault";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub id: String,
    pub name: String,
    pub service: String,
    #[serde(default)]
    pub tags: Vec<String>,
    pub created: u64,
    pub updated: u64,
    pub version: u32,
    pub nonce: String,
    pub ciphertext: String,
}

/// A known value encrypted under the master key, to tell a wrong or
/// foreign key apart from a damaged secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    pub nonce: String,
    pub ciphertext: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultFile {
    pub kind: String,
    pub schema_version: u32,
    pub check: Check,
    pub secrets: Vec<Record>,
}

pub fn vault_path(dir: &Path) -> PathBuf {
    dir.join(VAULT_FILE)
}

pub fn key_path(dir: &Path) -> PathBuf {
    dir.join(KEY_FILE)
}

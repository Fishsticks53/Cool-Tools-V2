//! API Key Vault (SRS 3.4). Secrets are encrypted one by one with
//! AES-256-GCM under a random master key; the master key is stored wrapped
//! by DPAPI for the current Windows user and held in memory only while the
//! vault is unlocked. Unlocking needs Windows Hello (checked by the app
//! before it calls [`vault::Vault::unlock`]).

pub mod crypto;
pub mod hex;
pub mod secret;
pub mod session;
pub mod store;
pub mod vault;

pub use secret::SecretValue;
pub use vault::{Protector, Vault};

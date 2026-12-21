//! The vault: create, unlock, lock and edit secrets. Every change is
//! written to disk atomically before it takes effect in memory.

use crate::crypto::{self, MasterKey};
use crate::hex;
use crate::secret::SecretValue;
use crate::session::{LockReason, Session};
use crate::store::{self, Check, KIND, Record, VaultFile};
use cooltools_core::{AppError, ErrorCode, error::Result};
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

const CHECK_TEXT: &[u8] = b"cooltools-vault-check";
const MAX_VALUE_BYTES: usize = 64 * 1024;
const MAX_FIELD: usize = 128;
const MAX_TAGS: usize = 10;
const MAX_TAG: usize = 40;

/// Wraps the master key for storage (DPAPI on Windows; a fake in tests).
pub trait Protector {
    fn protect(&self, key: &[u8]) -> Result<Vec<u8>>;
    fn unprotect(&self, blob: &[u8]) -> Result<Zeroizing<Vec<u8>>>;
}

/// DPAPI, current Windows user.
pub struct Dpapi;

impl Protector for Dpapi {
    fn protect(&self, key: &[u8]) -> Result<Vec<u8>> {
        cooltools_platform::secure::protect(key)
    }
    fn unprotect(&self, blob: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
        cooltools_platform::secure::unprotect(blob).map(Zeroizing::new)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    NotCreated,
    Locked,
    Unlocked,
}

/// What the list shows: never the value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Meta {
    pub id: String,
    pub name: String,
    pub service: String,
    pub tags: Vec<String>,
    pub created: u64,
    pub updated: u64,
}

pub struct Vault {
    dir: PathBuf,
    file: Option<VaultFile>,
    key: Option<MasterKey>,
    session: Option<Session>,
}

fn corrupt(msg: &str) -> AppError {
    AppError::new(ErrorCode::Corrupt, msg)
}

fn locked() -> AppError {
    AppError::new(ErrorCode::PermissionDenied, "The vault is locked.")
}

fn new_id() -> Result<String> {
    let mut b = [0u8; 16];
    cooltools_platform::secure::random_bytes(&mut b)?;
    Ok(hex::encode(&b))
}

/// Trims and checks a name, service and tags.
fn clean(name: &str, service: &str, tags: &[String]) -> Result<(String, String, Vec<String>)> {
    let name = name.trim().to_string();
    let service = service.trim().to_string();
    if name.is_empty() || service.is_empty() {
        return Err(AppError::invalid("Give the secret a name and a service."));
    }
    if name.chars().count() > MAX_FIELD || service.chars().count() > MAX_FIELD {
        return Err(AppError::invalid(format!(
            "Names and services can be up to {MAX_FIELD} characters."
        )));
    }
    let mut out: Vec<String> = Vec::new();
    for t in tags {
        let t = t.trim().to_string();
        if t.is_empty() || out.contains(&t) {
            continue;
        }
        if t.chars().count() > MAX_TAG {
            return Err(AppError::invalid(format!(
                "Tags can be up to {MAX_TAG} characters."
            )));
        }
        out.push(t);
    }
    if out.len() > MAX_TAGS {
        return Err(AppError::invalid(format!("Use at most {MAX_TAGS} tags.")));
    }
    out.sort();
    Ok((name, service, out))
}

fn check_value(value: &str) -> Result<()> {
    if value.is_empty() {
        return Err(AppError::invalid("The secret value is empty."));
    }
    if value.len() > MAX_VALUE_BYTES {
        return Err(AppError::invalid("Secrets can be up to 64 KB."));
    }
    Ok(())
}

impl Vault {
    /// Reads the vault file, if any, without decrypting anything.
    pub fn open(dir: &Path) -> Result<Vault> {
        let path = store::vault_path(dir);
        let file = match std::fs::read(&path) {
            Ok(bytes) => {
                let f: VaultFile = serde_json::from_slice(&bytes).map_err(|_| {
                    corrupt("The vault file is damaged and can't be read. It was left as it is.")
                })?;
                if f.kind != KIND || f.schema_version != 1 {
                    return Err(corrupt(
                        "The vault file was made by a different version and can't be read.",
                    ));
                }
                Some(f)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(AppError::io("read the vault", &e)),
        };
        Ok(Vault {
            dir: dir.to_path_buf(),
            file,
            key: None,
            session: None,
        })
    }

    pub fn state(&self) -> State {
        match (&self.file, &self.key) {
            (None, _) => State::NotCreated,
            (Some(_), None) => State::Locked,
            (Some(_), Some(_)) => State::Unlocked,
        }
    }

    fn save(&self, file: &VaultFile) -> Result<()> {
        let text = serde_json::to_vec_pretty(file)
            .map_err(|_| AppError::new(ErrorCode::Internal, "Couldn't write the vault."))?;
        cooltools_core::storage::write_atomic(&store::vault_path(&self.dir), &text)
    }

    /// Creates a new, empty vault and leaves it unlocked.
    pub fn create(&mut self, p: &dyn Protector, now: u64) -> Result<()> {
        let key_path = store::key_path(&self.dir);
        if self.file.is_some() || store::vault_path(&self.dir).exists() {
            return Err(AppError::new(ErrorCode::Busy, "A vault already exists."));
        }
        let key = MasterKey::generate()?;
        let (nonce, ct) = crypto::encrypt(&key, CHECK_TEXT, b"check")?;
        let file = VaultFile {
            kind: KIND.into(),
            schema_version: 1,
            check: Check {
                nonce: hex::encode(&nonce),
                ciphertext: hex::encode(&ct),
            },
            secrets: Vec::new(),
        };
        let blob = p.protect(key.bytes())?;
        cooltools_core::storage::write_atomic(&key_path, &blob)?;
        if let Err(e) = self.save(&file) {
            let _ = std::fs::remove_file(&key_path);
            return Err(e);
        }
        self.file = Some(file);
        self.key = Some(key);
        self.session = Some(Session::start(now));
        Ok(())
    }

    /// Unwraps the master key and checks it against the vault. Call only
    /// after Windows Hello has verified the user.
    pub fn unlock(&mut self, p: &dyn Protector, now: u64) -> Result<()> {
        let file = self
            .file
            .as_ref()
            .ok_or_else(|| AppError::new(ErrorCode::NotFound, "There is no vault yet."))?;
        let blob = match std::fs::read(store::key_path(&self.dir)) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(corrupt(
                    "The vault's key file is missing, so the vault can't be opened.",
                ));
            }
            Err(e) => return Err(AppError::io("read the vault key", &e)),
        };
        let raw = p.unprotect(&blob)?;
        let key = MasterKey::from_bytes(&raw)?;
        let nonce = hex::decode(&file.check.nonce).unwrap_or_default();
        let ct = hex::decode(&file.check.ciphertext).unwrap_or_default();
        match crypto::decrypt(&key, &nonce, &ct, b"check") {
            Ok(v) if &v[..] == CHECK_TEXT => {}
            _ => {
                return Err(corrupt(
                    "The vault key doesn't match this vault, so it can't be opened.",
                ));
            }
        }
        self.key = Some(key);
        self.session = Some(Session::start(now));
        Ok(())
    }

    /// Drops the key from memory.
    pub fn lock(&mut self) {
        self.key = None;
        self.session = None;
    }

    /// Locks if a session limit has passed; returns why.
    pub fn tick(&mut self, now: u64) -> Option<LockReason> {
        let reason = self.session.as_ref()?.expired(now)?;
        self.lock();
        Some(reason)
    }

    pub fn touch(&mut self, now: u64) {
        if let Some(s) = &mut self.session {
            s.touch(now);
        }
    }

    /// Seconds until it locks by itself.
    pub fn remaining(&self, now: u64) -> Option<u64> {
        self.session.as_ref().map(|s| s.remaining(now))
    }

    pub fn list(&self) -> Vec<Meta> {
        let mut v: Vec<Meta> = self
            .file
            .iter()
            .flat_map(|f| f.secrets.iter())
            .map(|r| Meta {
                id: r.id.clone(),
                name: r.name.clone(),
                service: r.service.clone(),
                tags: r.tags.clone(),
                created: r.created,
                updated: r.updated,
            })
            .collect();
        v.sort_by(|a, b| {
            (a.service.to_lowercase(), a.name.to_lowercase())
                .cmp(&(b.service.to_lowercase(), b.name.to_lowercase()))
        });
        v
    }

    fn unlocked(&mut self, now: u64) -> Result<(&MasterKey, &VaultFile)> {
        if self.tick(now).is_some() {
            return Err(locked());
        }
        if let Some(s) = &mut self.session {
            s.touch(now);
        }
        match (&self.key, &self.file) {
            (Some(k), Some(f)) => Ok((k, f)),
            _ => Err(locked()),
        }
    }

    fn duplicate(f: &VaultFile, name: &str, service: &str, except: Option<&str>) -> bool {
        f.secrets.iter().any(|r| {
            Some(r.id.as_str()) != except
                && r.name.eq_ignore_ascii_case(name)
                && r.service.eq_ignore_ascii_case(service)
        })
    }

    pub fn add(
        &mut self,
        name: &str,
        service: &str,
        tags: &[String],
        value: &str,
        now: u64,
    ) -> Result<String> {
        let (name, service, tags) = clean(name, service, tags)?;
        check_value(value)?;
        let (key, file) = self.unlocked(now)?;
        if Self::duplicate(file, &name, &service, None) {
            return Err(AppError::invalid(format!(
                "There is already a secret called {name} for {service}."
            )));
        }
        let id = new_id()?;
        let (nonce, ct) =
            crypto::encrypt(key, value.as_bytes(), &crypto::aad(&id, 1, &service, &name))?;
        let mut next = file.clone();
        next.secrets.push(Record {
            id: id.clone(),
            name,
            service,
            tags,
            created: now,
            updated: now,
            version: 1,
            nonce: hex::encode(&nonce),
            ciphertext: hex::encode(&ct),
        });
        self.save(&next)?;
        self.file = Some(next);
        Ok(id)
    }

    /// Changes a secret. A new value, name or service re-encrypts it under
    /// a new version (the associated data includes all three).
    pub fn update(
        &mut self,
        id: &str,
        name: &str,
        service: &str,
        tags: &[String],
        value: Option<&str>,
        now: u64,
    ) -> Result<()> {
        let (name, service, tags) = clean(name, service, tags)?;
        if let Some(v) = value {
            check_value(v)?;
        }
        let (key, file) = self.unlocked(now)?;
        let i = file
            .secrets
            .iter()
            .position(|r| r.id == id)
            .ok_or_else(|| AppError::new(ErrorCode::NotFound, "That secret no longer exists."))?;
        if Self::duplicate(file, &name, &service, Some(id)) {
            return Err(AppError::invalid(format!(
                "There is already a secret called {name} for {service}."
            )));
        }
        let old = &file.secrets[i];
        let rekey = value.is_some() || old.name != name || old.service != service;
        let mut rec = old.clone();
        if rekey {
            let plain: Zeroizing<Vec<u8>> = match value {
                Some(v) => Zeroizing::new(v.as_bytes().to_vec()),
                None => crypto::decrypt(
                    key,
                    &hex::decode(&old.nonce).unwrap_or_default(),
                    &hex::decode(&old.ciphertext).unwrap_or_default(),
                    &crypto::aad(&old.id, old.version, &old.service, &old.name),
                )?,
            };
            let version = old.version + 1;
            let (nonce, ct) =
                crypto::encrypt(key, &plain, &crypto::aad(id, version, &service, &name))?;
            rec.version = version;
            rec.nonce = hex::encode(&nonce);
            rec.ciphertext = hex::encode(&ct);
        }
        rec.name = name;
        rec.service = service;
        rec.tags = tags;
        rec.updated = now;
        let mut next = file.clone();
        next.secrets[i] = rec;
        self.save(&next)?;
        self.file = Some(next);
        Ok(())
    }

    pub fn delete(&mut self, id: &str, now: u64) -> Result<()> {
        let (_, file) = self.unlocked(now)?;
        let mut next = file.clone();
        let before = next.secrets.len();
        next.secrets.retain(|r| r.id != id);
        if next.secrets.len() == before {
            return Err(AppError::new(
                ErrorCode::NotFound,
                "That secret no longer exists.",
            ));
        }
        self.save(&next)?;
        self.file = Some(next);
        Ok(())
    }

    /// Decrypts one secret for an explicit Reveal or Copy (FR-KV-006).
    pub fn reveal(&mut self, id: &str, now: u64) -> Result<SecretValue> {
        let (key, file) = self.unlocked(now)?;
        let r =
            file.secrets.iter().find(|r| r.id == id).ok_or_else(|| {
                AppError::new(ErrorCode::NotFound, "That secret no longer exists.")
            })?;
        let plain = crypto::decrypt(
            key,
            &hex::decode(&r.nonce).unwrap_or_default(),
            &hex::decode(&r.ciphertext).unwrap_or_default(),
            &crypto::aad(&r.id, r.version, &r.service, &r.name),
        )?;
        let s = String::from_utf8(plain.to_vec())
            .map_err(|_| corrupt("This secret isn't valid text."))?;
        Ok(SecretValue::new(s))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Test-only protector: XOR with a fixed pad. Not secure; DPAPI is used
    /// in the app.
    struct Xor;
    impl Protector for Xor {
        fn protect(&self, key: &[u8]) -> Result<Vec<u8>> {
            Ok(key.iter().map(|b| b ^ 0x5a).collect())
        }
        fn unprotect(&self, blob: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
            Ok(Zeroizing::new(blob.iter().map(|b| b ^ 0x5a).collect()))
        }
    }

    fn tags(t: &[&str]) -> Vec<String> {
        t.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn create_lock_unlock_and_edit() {
        let t = tempfile::tempdir().unwrap();
        let mut v = Vault::open(t.path()).unwrap();
        assert_eq!(v.state(), State::NotCreated);
        v.create(&Xor, 100).unwrap();
        assert_eq!(v.state(), State::Unlocked);
        let id = v
            .add(
                "prod",
                "OpenAI",
                &tags(&["work", " work ", ""]),
                "sk-live-1",
                101,
            )
            .unwrap();
        v.add("dev", "OpenAI", &[], "sk-test-2", 102).unwrap();
        assert!(v.add("PROD", "openai", &[], "x", 103).is_err());
        assert_eq!(v.list()[1].tags, ["work"]);

        // Nothing readable on disk.
        let raw = std::fs::read_to_string(t.path().join(store::VAULT_FILE)).unwrap();
        assert!(!raw.contains("sk-live-1"));
        assert!(raw.contains("OpenAI"));

        v.lock();
        assert_eq!(v.state(), State::Locked);
        assert!(v.reveal(&id, 104).is_err());

        let mut v = Vault::open(t.path()).unwrap();
        assert_eq!(v.state(), State::Locked);
        v.unlock(&Xor, 200).unwrap();
        assert_eq!(v.reveal(&id, 201).unwrap().expose(), "sk-live-1");

        // Rename re-encrypts under a new version and keeps the value.
        v.update(&id, "production", "OpenAI", &[], None, 202)
            .unwrap();
        assert_eq!(v.reveal(&id, 203).unwrap().expose(), "sk-live-1");
        v.update(
            &id,
            "production",
            "OpenAI",
            &tags(&["a"]),
            Some("sk-new"),
            204,
        )
        .unwrap();
        assert_eq!(v.reveal(&id, 205).unwrap().expose(), "sk-new");
        let rec = Vault::open(t.path()).unwrap().file.unwrap().secrets;
        let rec = rec.iter().find(|r| r.id == id).unwrap();
        assert_eq!(rec.version, 3);

        v.delete(&id, 206).unwrap();
        assert_eq!(v.list().len(), 1);
        assert!(v.delete(&id, 207).is_err());
    }

    #[test]
    fn swapped_ciphertext_is_rejected() {
        let t = tempfile::tempdir().unwrap();
        let mut v = Vault::open(t.path()).unwrap();
        v.create(&Xor, 1).unwrap();
        let a = v.add("a", "svc", &[], "value-a", 1).unwrap();
        let b = v.add("b", "svc", &[], "value-b", 1).unwrap();
        // Copy b's ciphertext into a's record on disk.
        let path = t.path().join(store::VAULT_FILE);
        let mut f: VaultFile = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let rb = f.secrets.iter().find(|r| r.id == b).unwrap().clone();
        let ra = f.secrets.iter_mut().find(|r| r.id == a).unwrap();
        ra.nonce = rb.nonce;
        ra.ciphertext = rb.ciphertext;
        std::fs::write(&path, serde_json::to_vec(&f).unwrap()).unwrap();
        let mut v = Vault::open(t.path()).unwrap();
        v.unlock(&Xor, 2).unwrap();
        assert!(v.reveal(&a, 3).is_err());
        assert_eq!(v.reveal(&b, 3).unwrap().expose(), "value-b");
    }

    #[test]
    fn wrong_or_missing_key_is_reported() {
        let t = tempfile::tempdir().unwrap();
        let mut v = Vault::open(t.path()).unwrap();
        v.create(&Xor, 1).unwrap();
        assert!(v.create(&Xor, 1).is_err());
        // Another vault's key.
        let other = tempfile::tempdir().unwrap();
        Vault::open(other.path()).unwrap().create(&Xor, 1).unwrap();
        std::fs::copy(
            other.path().join(store::KEY_FILE),
            t.path().join(store::KEY_FILE),
        )
        .unwrap();
        let mut v = Vault::open(t.path()).unwrap();
        let e = v.unlock(&Xor, 2).unwrap_err();
        assert!(e.message.contains("doesn't match"), "{}", e.message);
        std::fs::remove_file(t.path().join(store::KEY_FILE)).unwrap();
        let e = v.unlock(&Xor, 2).unwrap_err();
        assert!(e.message.contains("missing"));
        assert_eq!(v.state(), State::Locked);
    }

    #[test]
    fn session_limits_lock_the_vault() {
        let t = tempfile::tempdir().unwrap();
        let mut v = Vault::open(t.path()).unwrap();
        v.create(&Xor, 1000).unwrap();
        let id = v.add("a", "s", &[], "x", 1000).unwrap();
        assert!(v.reveal(&id, 1500).is_ok()); // activity at 1500
        assert_eq!(v.tick(2000), None);
        assert_eq!(v.remaining(2000), Some(100));
        assert_eq!(v.tick(2100), Some(LockReason::Idle));
        assert_eq!(v.state(), State::Locked);
        v.unlock(&Xor, 3000).unwrap();
        assert!(v.reveal(&id, 4800).is_err()); // hard limit
        assert_eq!(v.state(), State::Locked);
    }

    #[test]
    fn rejects_bad_input() {
        let t = tempfile::tempdir().unwrap();
        let mut v = Vault::open(t.path()).unwrap();
        v.create(&Xor, 1).unwrap();
        assert!(v.add(" ", "svc", &[], "x", 1).is_err());
        assert!(v.add("n", "svc", &[], "", 1).is_err());
        assert!(v.add("n", "svc", &[], &"x".repeat(70_000), 1).is_err());
        assert!(v.add(&"n".repeat(129), "svc", &[], "x", 1).is_err());
        std::fs::write(t.path().join(store::VAULT_FILE), "{ nope").unwrap();
        assert!(Vault::open(t.path()).is_err());
    }
}

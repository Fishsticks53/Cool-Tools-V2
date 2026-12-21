# ADR-003: Key Vault encryption and unlock

Date: 2026-12-21. Status: accepted. Resolves FR-KV-003's "choose the API in a spike".

## Decision

- **Encryption:** each secret is encrypted with AES-256-GCM (`aes-gcm` crate, approved 2026-12-21) under one random 256-bit master key, with a fresh 96-bit nonce from the operating system's generator (`BCryptGenRandom`) every time. The associated data is a versioned, length-prefixed encoding of the secret's id, version, service and name, so a ciphertext can't be moved to another record or renamed without detection.
- **Key at rest:** the master key is stored in `master.key.dpapi`, wrapped by DPAPI (`CryptProtectData`, current user, `CRYPTPROTECT_UI_FORBIDDEN`). The vault file `vault.json` holds metadata in the clear, the ciphertexts, and an encrypted check value that tells a wrong key apart from a damaged secret. Both files are written atomically.
- **Unlock:** Windows Hello through `UserConsentVerifier`, using `IUserConsentVerifierInterop::RequestVerificationForWindowAsync` so the prompt is attached to the Cool Tools window. The key is unwrapped only after Hello reports `Verified`.
- **In memory:** the key and decrypted values use `zeroize` buffers and are dropped on lock. Debug output of keys and values is redacted.
- **Session:** locks after 600 s without use, 1800 s after unlocking, when Windows is locked (checked every second by trying to switch to the input desktop), and when the app exits.
- **Clipboard:** Copy sets the text plus the `ExcludeClipboardContentFromMonitorProcessing`, `CanIncludeInClipboardHistory = 0` and `CanUploadToCloudClipboard = 0` formats, and clears the clipboard after 30 s only if it still holds the copied value.

## What this protects against, and what it doesn't

- Protects: copying the vault files to another account or PC (DPAPI won't unwrap the key there); someone at an unlocked PC opening the vault without the user's Windows Hello; tampering with or swapping records in `vault.json`; values lingering in clipboard history or cloud clipboard.
- Doesn't protect: malware already running as the same Windows user, which can call DPAPI itself or read the app's memory while the vault is unlocked. Windows Hello here is a user-presence check, not a key that encrypts the vault. This matches the V4 design (WebAuthn gate plus DPAPI key).
- Limits: a revealed value is shown through the UI toolkit's string type, which isn't wiped; it is cleared from the screen after 10 s or when leaving the page.

## Alternatives not chosen

- Windows CNG for AES-GCM (no new crates): encryption tests would run only on Windows.
- WebAuthn passkeys as in V4: needs a browser or a localhost server; not suitable for a native app.
- `KeyCredentialManager` (a Hello-bound key pair that signs a challenge, used to derive the key): stronger binding, but more moving parts and recovery is harder if Hello is reset. Can be added later as a second wrapping layer.

## Open

- Migration from the V4 `vault.db` (FR-KV-009) reads SQLite, which needs a SQLite reader crate that isn't approved yet.

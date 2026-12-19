//! Sensitive-file, binary and size classification (FR-CP-003). The whole
//! eligible file is scanned, not a prefix.

use crate::{Category, Omission};
use regex::Regex;
use std::path::Path;
use std::sync::OnceLock;

const BINARY_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "ico", "webp", "svgz", "bmp", "tiff", "pdf", "zip", "tar", "gz",
    "bz2", "xz", "7z", "rar", "exe", "dll", "so", "dylib", "bin", "iso", "db", "sqlite", "sqlite3",
    "pyc", "pyo", "class", "mp3", "mp4", "wav", "avi", "mov", "mkv", "flac", "woff", "woff2",
    "ttf", "otf", "eot",
];

const SENSITIVE_EXTENSIONS: &[&str] = &["pem", "key", "pkcs12", "pfx", "p12", "crt", "cer"];

const SENSITIVE_NAMES: &[&str] = &[
    "id_rsa",
    "id_ed25519",
    "id_dsa",
    "id_ecdsa",
    "credentials.json",
    ".npmrc",
    ".pypirc",
];

const PRIVATE_KEY_MARKERS: &[&str] = &[
    "-----BEGIN PRIVATE KEY-----",
    "-----BEGIN RSA PRIVATE KEY-----",
    "-----BEGIN OPENSSH PRIVATE KEY-----",
    "-----BEGIN EC PRIVATE KEY-----",
    "-----BEGIN DSA PRIVATE KEY-----",
    "-----BEGIN PGP PRIVATE KEY BLOCK-----",
];

fn credential_patterns() -> &'static [Regex] {
    static P: OnceLock<Vec<Regex>> = OnceLock::new();
    P.get_or_init(|| {
        [
            r"AKIA[0-9A-Z]{16}",                           // AWS access key id
            r"ghp_[a-zA-Z0-9]{36}",                        // GitHub personal token
            r"github_pat_[a-zA-Z0-9]{22}_[a-zA-Z0-9]{59}", // GitHub fine-grained token
            r"xox[baprs]-[0-9a-zA-Z]{10,48}",              // Slack token
        ]
        .iter()
        .filter_map(|p| Regex::new(p).ok())
        .collect()
    })
}

fn extension(rel: &str) -> String {
    Path::new(rel)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn file_name(rel: &str) -> String {
    rel.rsplit('/').next().unwrap_or(rel).to_lowercase()
}

/// True for files that are secrets by their name alone.
pub fn is_sensitive_name(rel: &str) -> bool {
    let name = file_name(rel);
    if name == ".env.example" {
        return false;
    }
    if name == ".env" || name.starts_with(".env.") {
        return true;
    }
    if SENSITIVE_NAMES.contains(&name.as_str()) {
        return true;
    }
    if name.starts_with("service-account") && name.ends_with(".json") {
        return true;
    }
    SENSITIVE_EXTENSIONS.contains(&extension(rel).as_str())
}

pub fn has_binary_extension(rel: &str) -> bool {
    BINARY_EXTENSIONS.contains(&extension(rel).as_str())
}

/// Classifies one file. Returns `Ok(None)` when the file should be
/// included, with its size in bytes.
pub fn classify(rel: &str, abs: &Path, size: u64, max_bytes: u64) -> Option<Omission> {
    let omit = |category, reason: String| {
        Some(Omission {
            path: rel.to_string(),
            category,
            reason,
        })
    };
    if is_sensitive_name(rel) {
        return omit(
            Category::Sensitive,
            "Sensitive or credential file name".into(),
        );
    }
    if size > max_bytes {
        return omit(
            Category::TooLarge,
            format!(
                "{} bytes is over the {} byte limit",
                group(size),
                group(max_bytes)
            ),
        );
    }
    if has_binary_extension(rel) {
        return omit(Category::Binary, "Binary file type".into());
    }
    let bytes = match std::fs::read(abs) {
        Ok(b) => b,
        Err(e) => return omit(Category::Unreadable, format!("Couldn't read the file: {e}")),
    };
    if bytes.len() as u64 > max_bytes {
        return omit(
            Category::TooLarge,
            format!("File is over the {} byte limit", group(max_bytes)),
        );
    }
    if bytes.contains(&0) {
        return omit(Category::Binary, "Binary content detected".into());
    }
    let text = String::from_utf8_lossy(&bytes);
    if PRIVATE_KEY_MARKERS.iter().any(|m| text.contains(m)) {
        return omit(
            Category::Sensitive,
            "Private key block found in the file".into(),
        );
    }
    if credential_patterns().iter().any(|p| p.is_match(&text)) {
        return omit(
            Category::Sensitive,
            "Credential pattern found in the file".into(),
        );
    }
    None
}

/// 1234567 -> "1,234,567"
pub fn group(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sensitive_names() {
        for yes in [
            ".env",
            ".env.local",
            "config/.env.production",
            "id_rsa",
            "x/credentials.json",
            "service-account-prod.json",
            "certs/server.pem",
            "a.PFX",
        ] {
            assert!(is_sensitive_name(yes), "{yes}");
        }
        for no in [
            ".env.example",
            "env.ts",
            "readme.md",
            "keys.ts",
            "service.json",
        ] {
            assert!(!is_sensitive_name(no), "{no}");
        }
    }

    fn write(dir: &Path, name: &str, data: &[u8]) -> std::path::PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, data).unwrap();
        p
    }

    #[test]
    fn content_checks_scan_the_whole_file() {
        let d = tempfile::tempdir().unwrap();
        let mut late_secret = "x".repeat(200_000).into_bytes();
        late_secret.extend_from_slice(b"\nAKIAABCDEFGHIJKLMNOP\n");
        let p = write(d.path(), "late.txt", &late_secret);
        let o = classify("late.txt", &p, late_secret.len() as u64, 1_048_576).unwrap();
        assert_eq!(o.category, Category::Sensitive);

        let mut late_nul = "y".repeat(100_000).into_bytes();
        late_nul.push(0);
        let p = write(d.path(), "late.dat2", &late_nul);
        assert_eq!(
            classify("late.dat2", &p, late_nul.len() as u64, 1_048_576)
                .unwrap()
                .category,
            Category::Binary
        );

        let p = write(
            d.path(),
            "k.txt",
            b"-----BEGIN OPENSSH PRIVATE KEY-----\nabc",
        );
        assert_eq!(
            classify("k.txt", &p, 40, 1_048_576).unwrap().category,
            Category::Sensitive
        );

        let p = write(d.path(), "ok.rs", b"fn main() {}\n");
        assert!(classify("ok.rs", &p, 13, 1_048_576).is_none());
        assert_eq!(
            classify("ok.rs", &p, 13, 5).unwrap().category,
            Category::TooLarge
        );
        assert_eq!(
            classify("logo.png", &p, 13, 1_048_576).unwrap().category,
            Category::Binary
        );
    }

    #[test]
    fn grouping() {
        assert_eq!(group(0), "0");
        assert_eq!(group(1_048_576), "1,048,576");
        assert_eq!(group(999), "999");
    }
}

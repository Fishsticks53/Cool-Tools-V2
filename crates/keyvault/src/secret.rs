//! A decrypted secret: wiped from memory when dropped and never printed by
//! `Debug` (FR-KV-004, FR-KV-008).

use zeroize::Zeroizing;

pub struct SecretValue(Zeroizing<String>);

impl SecretValue {
    pub fn new(s: String) -> Self {
        SecretValue(Zeroizing::new(s))
    }

    /// The plaintext. Keep the borrow short and never log it.
    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn len(&self) -> usize {
        self.0.chars().count()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl std::fmt::Debug for SecretValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretValue(<redacted>)")
    }
}

impl PartialEq for SecretValue {
    fn eq(&self, other: &Self) -> bool {
        // Constant-time enough for local comparison of equal-length strings.
        let (a, b) = (self.0.as_bytes(), other.0.as_bytes());
        a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
    }
}

#[cfg(test)]
mod tests {
    use super::SecretValue;

    #[test]
    fn debug_never_shows_the_value() {
        let s = SecretValue::new("sk-live-123".into());
        assert_eq!(format!("{s:?}"), "SecretValue(<redacted>)");
        assert!(!format!("{:?}", Some(&s)).contains("sk-live"));
        assert_eq!(s.expose(), "sk-live-123");
        assert_eq!(s, SecretValue::new("sk-live-123".into()));
    }
}

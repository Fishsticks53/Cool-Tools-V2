//! PortPilot settings (FR-PP-007): favourite ports and refresh behaviour,
//! stored as JSON in the app's data folder.

use serde::{Deserialize, Serialize};

pub const FILE_NAME: &str = "portpilot.json";
const MAX_FAVORITES: usize = 24;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub schema_version: u32,
    pub favorites: Vec<u16>,
    pub auto_refresh: bool,
    pub refresh_seconds: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            schema_version: 1,
            favorites: vec![3000, 5173, 8000, 8080, 5432],
            auto_refresh: true,
            refresh_seconds: 5,
        }
    }
}

impl Settings {
    /// Fixes values a hand-edited file might hold.
    pub fn normalized(mut self) -> Self {
        self.favorites.retain(|p| *p > 0);
        let mut seen = std::collections::HashSet::new();
        self.favorites.retain(|p| seen.insert(*p));
        self.favorites.truncate(MAX_FAVORITES);
        self.refresh_seconds = self.refresh_seconds.clamp(2, 60);
        self
    }

    pub fn is_favorite(&self, port: u16) -> bool {
        self.favorites.contains(&port)
    }

    /// Adds or removes `port`; returns whether it is now a favourite.
    pub fn toggle_favorite(&mut self, port: u16) -> bool {
        if let Some(i) = self.favorites.iter().position(|p| *p == port) {
            self.favorites.remove(i);
            false
        } else if port > 0 && self.favorites.len() < MAX_FAVORITES {
            self.favorites.push(port);
            true
        } else {
            false
        }
    }
}

/// Reads a port number typed by the user: "5173", " :5173 ", "localhost:5173".
pub fn parse_port(text: &str) -> Option<u16> {
    let t = text.trim();
    let t = t
        .rsplit(':')
        .next()
        .unwrap_or(t)
        .trim()
        .trim_end_matches('/');
    t.parse::<u16>().ok().filter(|p| *p > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn favorites_toggle_and_normalise() {
        let mut s = Settings::default();
        assert!(s.is_favorite(5173));
        assert!(!s.toggle_favorite(5173));
        assert!(!s.is_favorite(5173));
        assert!(s.toggle_favorite(4200));
        let s = Settings {
            favorites: vec![0, 80, 80, 443],
            refresh_seconds: 0,
            ..Settings::default()
        }
        .normalized();
        assert_eq!(s.favorites, [80, 443]);
        assert_eq!(s.refresh_seconds, 2);
        let s: Settings = serde_json::from_str(r#"{"favorites":[1234]}"#).unwrap();
        assert!(s.auto_refresh);
        assert_eq!(s.favorites, [1234]);
    }

    #[test]
    fn reads_typed_ports() {
        assert_eq!(parse_port("5173"), Some(5173));
        assert_eq!(parse_port(" :5173 "), Some(5173));
        assert_eq!(parse_port("localhost:8080/"), Some(8080));
        assert_eq!(parse_port("0"), None);
        assert_eq!(parse_port("70000"), None);
        assert_eq!(parse_port("abc"), None);
    }
}

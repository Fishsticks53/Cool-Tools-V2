//! Plain text, JSON and XML.

use crate::{Failure, md};

/// Decodes UTF-8 (with or without BOM) or UTF-16 with a BOM; anything else
/// is read as Windows-1252-like Latin-1 so no file is refused for its
/// encoding.
pub fn decode(bytes: &[u8]) -> Result<String, Failure> {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return Ok(String::from_utf8_lossy(rest).into_owned());
    }
    let utf16 = |rest: &[u8], le: bool| {
        let units: Vec<u16> = rest
            .chunks(2)
            .filter(|c| c.len() == 2)
            .map(|c| {
                if le {
                    u16::from_le_bytes([c[0], c[1]])
                } else {
                    u16::from_be_bytes([c[0], c[1]])
                }
            })
            .collect();
        String::from_utf16_lossy(&units)
    };
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return Ok(utf16(rest, true));
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return Ok(utf16(rest, false));
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => Ok(s.to_string()),
        Err(_) => Ok(bytes.iter().map(|&b| b as char).collect()),
    }
}

pub fn json(bytes: &[u8]) -> Result<String, Failure> {
    let text = decode(bytes)?;
    let value: serde_json::Value = serde_json::from_str(&text)
        .map_err(|e| Failure::corrupt(&format!("it isn't valid JSON ({e})")))?;
    let pretty = serde_json::to_string_pretty(&value).unwrap_or(text);
    Ok(md::fence("json", &pretty))
}

pub fn xml(bytes: &[u8]) -> Result<String, Failure> {
    let text = decode(bytes)?;
    crate::xml::parse(&text).map_err(|e| Failure::corrupt(&e))?;
    Ok(md::fence("xml", text.trim()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn decodes_common_encodings() {
        assert_eq!(super::decode(b"\xEF\xBB\xBFhi").unwrap(), "hi");
        assert_eq!(
            super::decode(&[0xFF, 0xFE, b'h', 0, b'i', 0]).unwrap(),
            "hi"
        );
        assert_eq!(super::decode(b"caf\xE9").unwrap(), "café");
        assert!(
            super::json(b"{\"a\":[1,2]}")
                .unwrap()
                .starts_with("```json\n{\n  \"a\"")
        );
        assert!(super::json(b"{nope").is_err());
        assert!(
            super::xml(b"<a><b/></a>")
                .unwrap()
                .starts_with("```xml\n<a>")
        );
        assert!(super::xml(b"<a>").is_err());
    }
}

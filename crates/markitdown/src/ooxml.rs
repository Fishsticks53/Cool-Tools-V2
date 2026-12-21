//! Shared reading for Word, Excel and PowerPoint files: ZIP parts and
//! relationship files, with size limits against ZIP bombs.

use crate::Failure;
use crate::xml::{self, Element};
use std::collections::HashMap;
use std::io::{Cursor, Read};

/// Largest single part read (uncompressed).
const MAX_PART: u64 = 64 * 1024 * 1024;

pub struct Package {
    zip: zip::ZipArchive<Cursor<Vec<u8>>>,
}

impl Package {
    pub fn open(bytes: Vec<u8>) -> Result<Package, Failure> {
        let zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| {
            Failure::corrupt("it isn't a valid Office file (the ZIP container can't be read)")
        })?;
        Ok(Package { zip })
    }

    pub fn has(&self, name: &str) -> bool {
        self.zip.index_for_name(name).is_some()
    }

    /// A part's text, or None if it doesn't exist.
    pub fn text(&mut self, name: &str) -> Result<Option<String>, Failure> {
        let Some(i) = self.zip.index_for_name(name) else {
            return Ok(None);
        };
        let mut f = self.zip.by_index(i).map_err(|e| {
            let msg = e.to_string().to_lowercase();
            if msg.contains("password") || msg.contains("encrypt") {
                Failure::encrypted()
            } else {
                Failure::corrupt(&format!("part {name} can't be read"))
            }
        })?;
        if f.size() > MAX_PART {
            return Err(Failure::too_large(&format!("part {name} is too large")));
        }
        let mut s = String::new();
        f.by_ref()
            .take(MAX_PART + 1)
            .read_to_string(&mut s)
            .map_err(|_| Failure::corrupt(&format!("part {name} isn't valid text")))?;
        Ok(Some(s))
    }

    pub fn xml(&mut self, name: &str) -> Result<Option<Element>, Failure> {
        match self.text(name)? {
            Some(t) => xml::parse(&t)
                .map(Some)
                .map_err(|e| Failure::corrupt(&format!("part {name}: {e}"))),
            None => Ok(None),
        }
    }

    /// Relationship id to target path, resolved against the part's folder.
    pub fn rels(&mut self, part: &str) -> Result<HashMap<String, String>, Failure> {
        let (dir, file) = match part.rsplit_once('/') {
            Some((d, f)) => (d.to_string(), f.to_string()),
            None => (String::new(), part.to_string()),
        };
        let rels_name = if dir.is_empty() {
            format!("_rels/{file}.rels")
        } else {
            format!("{dir}/_rels/{file}.rels")
        };
        let mut map = HashMap::new();
        if let Some(root) = self.xml(&rels_name)? {
            for r in root.elements().filter(|e| e.name == "Relationship") {
                let (Some(id), Some(target)) = (r.attr("Id"), r.attr("Target")) else {
                    continue;
                };
                let external = r.attr("TargetMode") == Some("External");
                let path = if external {
                    target.to_string()
                } else {
                    resolve(&dir, target)
                };
                map.insert(id.to_string(), path);
            }
        }
        Ok(map)
    }
}

/// Joins a relative target to a folder inside the package.
pub fn resolve(dir: &str, target: &str) -> String {
    if let Some(abs) = target.strip_prefix('/') {
        return abs.to_string();
    }
    let mut parts: Vec<&str> = if dir.is_empty() {
        Vec::new()
    } else {
        dir.split('/').collect()
    };
    for seg in target.split('/') {
        match seg {
            ".." => {
                parts.pop();
            }
            "." | "" => {}
            s => parts.push(s),
        }
    }
    parts.join("/")
}

#[cfg(test)]
mod tests {
    #[test]
    fn resolves_targets() {
        assert_eq!(
            super::resolve("ppt/slides", "../notesSlides/n1.xml"),
            "ppt/notesSlides/n1.xml"
        );
        assert_eq!(
            super::resolve("word", "media/image1.png"),
            "word/media/image1.png"
        );
        assert_eq!(
            super::resolve("xl", "/xl/worksheets/sheet1.xml"),
            "xl/worksheets/sheet1.xml"
        );
    }
}

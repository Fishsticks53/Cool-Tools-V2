//! Writing results (FR-MD-005): inside the outputs folder only, atomically,
//! with a free name that never overwrites an earlier result.

use cooltools_core::{AppError, error::Result};
use std::path::{Path, PathBuf};

/// A safe file stem from the input name: no path parts, no reserved
/// characters or Windows device names.
pub fn safe_stem(input: &Path) -> String {
    let stem = input
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut s: String = stem
        .chars()
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    s = s.trim().trim_end_matches('.').to_string();
    let upper = s.to_uppercase();
    let reserved = ["CON", "PRN", "AUX", "NUL"].contains(&upper.as_str())
        || ((upper.starts_with("COM") || upper.starts_with("LPT"))
            && upper.len() == 4
            && upper.as_bytes()[3].is_ascii_digit());
    if s.is_empty() || reserved {
        s = format!(
            "document{}",
            if s.is_empty() {
                String::new()
            } else {
                format!("_{s}")
            }
        );
    }
    s.chars().take(120).collect()
}

/// Writes `markdown` for `input` into `root/<sub>`, refusing any path that
/// would leave `root`. Returns where it was written.
pub fn write(root: &Path, sub: &str, input: &Path, markdown: &str) -> Result<PathBuf> {
    std::fs::create_dir_all(root).map_err(|e| AppError::io("create the output folder", &e))?;
    let dir = cooltools_core::paths::contained_join(root, Path::new(sub))?;
    std::fs::create_dir_all(&dir).map_err(|e| AppError::io("create the output folder", &e))?;
    let name =
        cooltools_core::paths::collision_safe_name(&dir, &format!("{}.md", safe_stem(input)));
    let path = cooltools_core::paths::contained_join(root, &Path::new(sub).join(name))?;
    cooltools_core::storage::write_atomic(&path, markdown.as_bytes())?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_safe_and_unique() {
        assert_eq!(safe_stem(Path::new("C:/x/Report: Q1?.docx")), "Report_ Q1_");
        assert_eq!(safe_stem(Path::new("con.txt")), "document_con");
        assert_eq!(
            safe_stem(Path::new(".pdf")),
            ".pdf".trim_end_matches('.').to_string()
        );
        let t = tempfile::tempdir().unwrap();
        let p1 = write(t.path(), "markitdown", Path::new("a.docx"), "x").unwrap();
        let p2 = write(t.path(), "markitdown", Path::new("a.pdf"), "y").unwrap();
        assert!(p1.ends_with("markitdown/a.md"));
        assert!(p2.ends_with("markitdown/a (2).md"));
        assert_eq!(std::fs::read_to_string(&p1).unwrap(), "x");
        assert!(write(t.path(), "../escape", Path::new("a.txt"), "z").is_err());
    }
}

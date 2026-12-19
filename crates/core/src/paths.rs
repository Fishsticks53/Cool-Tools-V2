//! Path containment (SEC-002): outputs may only be written inside a chosen
//! root, and symlink or `..` escapes are rejected.

use crate::error::{AppError, ErrorCode, Result};
use std::path::{Component, Path, PathBuf};

/// Joins `relative` onto `root` and checks the result stays inside `root`.
///
/// `relative` must be a plain relative path: no root, no drive prefix and no
/// `..` components. If the joined path (or its closest existing ancestor)
/// exists, it is canonicalised so a symlink pointing outside is caught too.
pub fn contained_join(root: &Path, relative: &Path) -> Result<PathBuf> {
    for comp in relative.components() {
        match comp {
            Component::Normal(_) | Component::CurDir => {}
            _ => {
                return Err(AppError::new(
                    ErrorCode::PathEscape,
                    format!("The path {} leaves the allowed folder", relative.display()),
                ));
            }
        }
    }
    let root_canon = root
        .canonicalize()
        .map_err(|e| AppError::io("open the folder", &e))?;
    let joined = root_canon.join(relative);

    // Canonicalise the longest existing prefix to resolve symlinks.
    let mut existing = joined.as_path();
    let mut rest: Vec<&std::ffi::OsStr> = Vec::new();
    while !existing.exists() {
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name);
                existing = parent;
            }
            _ => break,
        }
    }
    let mut resolved = existing
        .canonicalize()
        .map_err(|e| AppError::io("check the path", &e))?;
    for name in rest.iter().rev() {
        resolved.push(name);
    }
    if !resolved.starts_with(&root_canon) {
        return Err(AppError::new(
            ErrorCode::PathEscape,
            format!("The path {} leaves the allowed folder", relative.display()),
        ));
    }
    Ok(resolved)
}

/// Returns `name` if no file of that name exists in `dir`, otherwise
/// `stem (2).ext`, `stem (3).ext` and so on.
pub fn collision_safe_name(dir: &Path, name: &str) -> String {
    if !dir.join(name).exists() {
        return name.to_string();
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    (2..)
        .map(|n| format!("{stem} ({n}){ext}"))
        .find(|candidate| !dir.join(candidate).exists())
        .unwrap_or_else(|| name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_relative_paths_are_allowed() {
        let dir = tempfile::tempdir().unwrap();
        let p = contained_join(dir.path(), Path::new("a/b.txt")).unwrap();
        assert!(p.starts_with(dir.path().canonicalize().unwrap()));
        assert!(p.ends_with("a/b.txt"));
    }

    #[test]
    fn parent_and_absolute_components_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        for bad in ["../x", "a/../../x", "/etc/passwd"] {
            let err = contained_join(dir.path(), Path::new(bad)).unwrap_err();
            assert_eq!(err.code, ErrorCode::PathEscape, "{bad}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn symlink_escapes_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), dir.path().join("link")).unwrap();
        let err = contained_join(dir.path(), Path::new("link/file.txt")).unwrap_err();
        assert_eq!(err.code, ErrorCode::PathEscape);
    }

    #[test]
    fn collision_names_count_up() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(collision_safe_name(dir.path(), "out.json"), "out.json");
        std::fs::write(dir.path().join("out.json"), "").unwrap();
        assert_eq!(collision_safe_name(dir.path(), "out.json"), "out (2).json");
        std::fs::write(dir.path().join("out (2).json"), "").unwrap();
        assert_eq!(collision_safe_name(dir.path(), "out.json"), "out (3).json");
        assert_eq!(collision_safe_name(dir.path(), "README"), "README");
    }
}

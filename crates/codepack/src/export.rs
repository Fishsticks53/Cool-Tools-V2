//! Builds the ZIP (FR-CP-004): `route.md`, `bundle_NNN.md`, `manifest.json`,
//! `omitted.md`, in that order, with fixed timestamps and permissions so the
//! bytes depend only on the project.

use crate::scan::{Inspection, check_output_outside};
use crate::{Control, Progress, bundle, git, manifest};
use cooltools_core::paths::collision_safe_name;
use cooltools_core::{AppError, ErrorCode};
use std::io::Write;
use std::path::{Path, PathBuf};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipWriter};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artifact {
    pub path: PathBuf,
    pub size: u64,
    pub bundles: usize,
}

/// Builds the archive bytes in memory.
pub fn build_zip(
    insp: &Inspection,
    target_chars: usize,
    ctl: &Control,
) -> Result<(Vec<u8>, usize), AppError> {
    let bundles = bundle::build(&insp.included, target_chars, ctl)?;
    let git_state = git::capture(&insp.root);
    (ctl.progress)(Progress::Writing);
    let opts = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .last_modified_time(DateTime::default())
        .unix_permissions(0o644);
    let mut zw = ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let zip_err = |e: zip::result::ZipError| {
        AppError::new(ErrorCode::Io, format!("Couldn't build the ZIP: {e}"))
    };
    let io_err =
        |e: std::io::Error| AppError::new(ErrorCode::Io, format!("Couldn't build the ZIP: {e}"));
    let mut add = |name: &str, body: &str| -> Result<(), AppError> {
        zw.start_file(name, opts).map_err(zip_err)?;
        zw.write_all(body.as_bytes()).map_err(io_err)
    };
    add("route.md", &manifest::route_md(&bundles))?;
    for b in &bundles {
        add(&b.name, &b.content)?;
    }
    add(
        "manifest.json",
        &manifest::manifest_json(
            &insp.project_name,
            &bundles,
            insp.included.len(),
            insp.omissions.len(),
            &git_state,
        ),
    )?;
    add("omitted.md", &manifest::omitted_md(&insp.omissions))?;
    let bytes = zw.finish().map_err(zip_err)?.into_inner();
    Ok((bytes, bundles.len()))
}

/// Writes `<project>_llm.zip` into `out_dir` (never inside the project).
pub fn export(
    insp: &Inspection,
    out_dir: &Path,
    target_chars: usize,
    ctl: &Control,
) -> Result<Artifact, AppError> {
    std::fs::create_dir_all(out_dir).map_err(|e| AppError::io("create the outputs folder", &e))?;
    check_output_outside(&insp.root, out_dir)?;
    let (bytes, bundles) = build_zip(insp, target_chars, ctl)?;
    ctl.check()?;
    let name = collision_safe_name(out_dir, &format!("{}_llm.zip", insp.project_name));
    let path = out_dir.join(name);
    cooltools_core::storage::write_atomic(&path, &bytes)?;
    Ok(Artifact {
        path,
        size: bytes.len() as u64,
        bundles,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::{inspect, tests::project};
    use crate::{Options, no_control};

    fn snapshot_of(dir: &Path) -> Vec<(String, Vec<u8>)> {
        let mut v = Vec::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    stack.push(p);
                } else {
                    v.push((p.display().to_string(), std::fs::read(&p).unwrap()));
                }
            }
        }
        v.sort();
        v
    }

    #[test]
    fn output_is_deterministic_and_project_untouched() {
        let d = project();
        let before = snapshot_of(d.path());
        let out = tempfile::tempdir().unwrap();
        let a = no_control(|c| {
            let i = inspect(d.path(), &Options::default(), c)?;
            export(&i, out.path(), 250_000, c)
        })
        .unwrap();
        let b = no_control(|c| {
            let i = inspect(d.path(), &Options::default(), c)?;
            export(&i, out.path(), 250_000, c)
        })
        .unwrap();
        assert_ne!(a.path, b.path, "second run gets a collision-safe name");
        assert_eq!(
            std::fs::read(&a.path).unwrap(),
            std::fs::read(&b.path).unwrap()
        );
        assert_eq!(snapshot_of(d.path()), before, "the project must not change");
    }

    #[test]
    fn zip_has_expected_entries_in_order() {
        let d = project();
        let (bytes, n) = no_control(|c| {
            let i = inspect(d.path(), &Options::default(), c)?;
            build_zip(&i, 250_000, c)
        })
        .unwrap();
        assert_eq!(n, 1);
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let names: Vec<String> = (0..z.len())
            .map(|i| z.by_index(i).unwrap().name().unwrap().to_string())
            .collect();
        assert_eq!(
            names,
            ["route.md", "bundle_001.md", "manifest.json", "omitted.md"]
        );
        let mut bundle = String::new();
        std::io::Read::read_to_string(&mut z.by_name("bundle_001.md").unwrap(), &mut bundle)
            .unwrap();
        assert!(bundle.contains("## FILE: `src/main.rs`"));
        assert!(
            !bundle.contains("TOKEN=1"),
            "secrets never reach the bundle"
        );
    }

    #[test]
    fn refuses_to_write_inside_the_project() {
        let d = project();
        let e = no_control(|c| {
            let i = inspect(d.path(), &Options::default(), c)?;
            export(&i, &d.path().join("out"), 250_000, c)
        })
        .unwrap_err();
        assert_eq!(e.code, ErrorCode::PathEscape);
    }
}

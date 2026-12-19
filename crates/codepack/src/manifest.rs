//! `route.md`, `manifest.json` and `omitted.md`. Deterministic: no wall-clock
//! time is recorded, so the same project state gives byte-identical output
//! (BR-CP-001). The Git commit identifies the snapshot instead.

use crate::bundle::{Bundle, anchor};
use crate::git::GitState;
use crate::{Category, Omission};
use serde::Serialize;

pub const SNAPSHOT_NOTE: &str = "This manifest reflects the project and Git state when the package was made. \
It does not update afterwards. No build, lint, test or type-check commands were run to produce it, so treat \
any claim about build or test status as unverified unless separate evidence comes with this package.";

pub fn route_md(bundles: &[Bundle]) -> String {
    let mut routes: Vec<(&str, String)> = bundles
        .iter()
        .flat_map(|b| {
            b.files
                .iter()
                .map(move |f| (f.as_str(), format!("{}#{}", b.name, anchor(f))))
        })
        .collect();
    routes.sort();
    let lines: Vec<String> = routes
        .iter()
        .map(|(f, t)| format!("- `{f}` -> `{t}`"))
        .collect();
    format!("# Code Routes\n\n{}\n", lines.join("\n"))
}

#[derive(Serialize)]
struct Manifest<'a> {
    format_version: u32,
    project: &'a str,
    snapshot: Snapshot,
    git: &'a GitState,
    files_included: usize,
    files_omitted: usize,
    bundles: Vec<BundleEntry<'a>>,
}

#[derive(Serialize)]
struct Snapshot {
    note: &'static str,
}

#[derive(Serialize)]
struct BundleEntry<'a> {
    name: &'a str,
    files: &'a [String],
}

pub fn manifest_json(
    project: &str,
    bundles: &[Bundle],
    included: usize,
    omitted: usize,
    git: &GitState,
) -> String {
    let m = Manifest {
        format_version: 3,
        project,
        snapshot: Snapshot {
            note: SNAPSHOT_NOTE,
        },
        git,
        files_included: included,
        files_omitted: omitted,
        bundles: bundles
            .iter()
            .map(|b| BundleEntry {
                name: &b.name,
                files: &b.files,
            })
            .collect(),
    };
    let mut s = serde_json::to_string_pretty(&m).unwrap_or_else(|_| "{}".into());
    s.push('\n');
    s
}

pub fn omitted_md(omissions: &[Omission]) -> String {
    let mut out = String::from("# Omitted Files Report\n");
    for (cat, title) in [
        (Category::Sensitive, "Sensitive Files"),
        (Category::Binary, "Binary Files"),
        (Category::TooLarge, "Too Large Files"),
        (Category::Ignored, "Ignored Files and Folders"),
        (Category::Unreadable, "Unreadable Files"),
    ] {
        let mut rows: Vec<&Omission> = omissions.iter().filter(|o| o.category == cat).collect();
        if rows.is_empty() {
            continue;
        }
        rows.sort_by(|a, b| a.path.cmp(&b.path));
        out.push_str(&format!("\n## {title}\n\n"));
        for r in rows {
            out.push_str(&format!("- `{}`: {}\n", r.path, r.reason));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(name: &str, files: &[&str]) -> Bundle {
        Bundle {
            name: name.into(),
            files: files.iter().map(|s| s.to_string()).collect(),
            content: String::new(),
        }
    }

    #[test]
    fn routes_are_sorted_with_anchors() {
        let r = route_md(&[
            b("bundle_002.md", &["z.rs"]),
            b("bundle_001.md", &["a/b.rs"]),
        ]);
        assert_eq!(
            r,
            "# Code Routes\n\n- `a/b.rs` -> `bundle_001.md#file-a-b-rs`\n- `z.rs` -> `bundle_002.md#file-z-rs`\n"
        );
    }

    #[test]
    fn manifest_has_no_clock_time() {
        let m = manifest_json(
            "demo",
            &[b("bundle_001.md", &["a.rs"])],
            1,
            2,
            &GitState::default(),
        );
        let v: serde_json::Value = serde_json::from_str(&m).unwrap();
        assert_eq!(v["project"], "demo");
        assert_eq!(v["git"]["captured"], false);
        assert!(!m.contains("generated_at"));
    }

    #[test]
    fn omitted_groups_by_category() {
        let o = vec![
            Omission {
                path: "b.png".into(),
                category: Category::Binary,
                reason: "Binary file type".into(),
            },
            Omission {
                path: ".env".into(),
                category: Category::Sensitive,
                reason: "x".into(),
            },
        ];
        let md = omitted_md(&o);
        assert!(md.find("Sensitive Files").unwrap() < md.find("Binary Files").unwrap());
        assert!(md.contains("- `b.png`: Binary file type"));
    }
}

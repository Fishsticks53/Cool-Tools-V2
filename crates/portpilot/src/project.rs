//! Project attribution (FR-PP-003): walk up from the working directory,
//! then from paths on the command line, then from the executable, to the
//! nearest project marker. Results are cached per folder.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Checked in this order in each folder; manifests name the project better
/// than `.git`.
pub const MARKERS: [&str; 8] = [
    "package.json",
    "pyproject.toml",
    "Cargo.toml",
    "go.mod",
    "pom.xml",
    "build.gradle",
    "build.gradle.kts",
    ".git",
];

const MAX_DEPTH: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Evidence {
    /// The process's working directory (most reliable).
    WorkingDir,
    /// A path on its command line.
    CommandLine,
    /// The executable's own folder (least reliable).
    Executable,
}

impl Evidence {
    pub fn label(self) -> &'static str {
        match self {
            Evidence::WorkingDir => "working folder",
            Evidence::CommandLine => "command line",
            Evidence::Executable => "program location",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    pub root: PathBuf,
    pub name: String,
    pub marker: &'static str,
    pub evidence: Evidence,
}

/// Folders that are never projects.
fn is_system_dir(p: &Path) -> bool {
    let s = p.to_string_lossy().replace('\\', "/").to_lowercase();
    let s = s.trim_end_matches('/');
    const WINDOWS: [&str; 4] = [
        ":/windows",
        ":/program files",
        ":/program files (x86)",
        ":/programdata",
    ];
    if s.len() >= 2 && s.as_bytes()[1] == b':' {
        let rest = &s[1..];
        return WINDOWS
            .iter()
            .any(|w| rest == *w || rest.starts_with(&format!("{w}/")));
    }
    const UNIX: [&str; 8] = [
        "/usr", "/bin", "/sbin", "/etc", "/var", "/proc", "/snap", "/opt",
    ];
    s.is_empty()
        || UNIX
            .iter()
            .any(|u| s == *u || s.starts_with(&format!("{u}/")))
}

/// Reads the project's name from its manifest, or uses the folder name.
pub fn project_name(root: &Path, marker: &str) -> String {
    let fallback = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| root.display().to_string());
    let text = match std::fs::read_to_string(root.join(marker)) {
        Ok(t) if t.len() < 1_000_000 => t,
        _ => return fallback,
    };
    let found = match marker {
        "package.json" => serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|v| v.get("name")?.as_str().map(str::to_string)),
        "pyproject.toml" | "Cargo.toml" => toml_name(&text),
        "go.mod" => text.lines().find_map(|l| {
            let rest = l.trim().strip_prefix("module")?;
            rest.starts_with(char::is_whitespace)
                .then(|| rest.trim().to_string())
        }),
        "pom.xml" => pom_artifact(&text),
        _ => None,
    };
    found
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty() && n.len() <= 200)
        .unwrap_or(fallback)
}

/// The project's own artifactId, which comes after any `<parent>` block.
fn pom_artifact(text: &str) -> Option<String> {
    let body = match text.find("</parent>") {
        Some(end) => &text[end..],
        None => text,
    };
    let start = body.find("<artifactId>")? + "<artifactId>".len();
    let end = body[start..].find("</artifactId>")? + start;
    Some(body[start..end].trim().to_string())
}

/// `name = "…"` in the `[package]`, `[project]` or `[tool.poetry]` table.
fn toml_name(text: &str) -> Option<String> {
    let mut section = String::new();
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with('[') {
            section = l.trim_matches(|c| c == '[' || c == ']').trim().to_string();
            continue;
        }
        if !matches!(section.as_str(), "package" | "project" | "tool.poetry") {
            continue;
        }
        if let Some(rest) = l.strip_prefix("name") {
            let rest = rest.trim_start();
            if let Some(v) = rest.strip_prefix('=') {
                let v = v.trim();
                let q = v.chars().next()?;
                if q == '"' || q == '\'' {
                    let end = v[1..].find(q)? + 1;
                    return Some(v[1..end].to_string());
                }
            }
        }
    }
    None
}

#[derive(Default)]
pub struct Attributor {
    /// Start folder to (root, marker), or None when no project was found.
    nearest: HashMap<PathBuf, Option<(PathBuf, &'static str)>>,
    names: HashMap<PathBuf, String>,
}

impl Attributor {
    pub fn new() -> Self {
        Self::default()
    }

    fn nearest(&mut self, start: &Path) -> Option<(PathBuf, &'static str)> {
        if let Some(hit) = self.nearest.get(start) {
            return hit.clone();
        }
        let mut found = None;
        if !is_system_dir(start) {
            let mut cur = Some(start);
            for _ in 0..MAX_DEPTH {
                let Some(dir) = cur else { break };
                if is_system_dir(dir) {
                    break;
                }
                if let Some(m) = MARKERS.iter().find(|m| dir.join(m).exists()) {
                    found = Some((dir.to_path_buf(), *m));
                    break;
                }
                cur = dir.parent();
            }
        }
        if self.nearest.len() > 4096 {
            self.nearest.clear();
        }
        self.nearest.insert(start.to_path_buf(), found.clone());
        found
    }

    fn make(&mut self, start: &Path, evidence: Evidence) -> Option<Project> {
        let (root, marker) = self.nearest(start)?;
        let name = self
            .names
            .entry(root.clone())
            .or_insert_with(|| project_name(&root, marker))
            .clone();
        Some(Project {
            root,
            name,
            marker,
            evidence,
        })
    }

    /// Attributes a process from what could be read about it.
    pub fn attribute(
        &mut self,
        cwd: Option<&Path>,
        args: &[String],
        exe: Option<&Path>,
    ) -> Option<Project> {
        if let Some(dir) = cwd.filter(|d| d.is_dir())
            && let Some(p) = self.make(dir, Evidence::WorkingDir)
        {
            return Some(p);
        }
        // Skip the program itself; look at the arguments that are paths.
        for arg in args.iter().skip(1) {
            if arg.starts_with('-') || arg.is_empty() || arg.len() > 1024 {
                continue;
            }
            let p = Path::new(arg);
            let p = if p.is_absolute() {
                p.to_path_buf()
            } else if let Some(c) = cwd {
                c.join(p)
            } else {
                continue;
            };
            let dir = if p.is_dir() {
                p
            } else if p.is_file() {
                match p.parent() {
                    Some(d) => d.to_path_buf(),
                    None => continue,
                }
            } else {
                continue;
            };
            if let Some(found) = self.make(&dir, Evidence::CommandLine) {
                return Some(found);
            }
        }
        let dir = exe?.parent()?;
        self.make(dir, Evidence::Executable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_come_from_manifests() {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        std::fs::write(
            d.join("package.json"),
            r#"{"name": "web-app", "version": "1.0.0"}"#,
        )
        .unwrap();
        assert_eq!(project_name(d, "package.json"), "web-app");
        std::fs::write(
            d.join("Cargo.toml"),
            "[workspace]\nmembers = []\n[package]\nname = \"rusty\"\n[dependencies]\nname = \"x\"\n",
        )
        .unwrap();
        assert_eq!(project_name(d, "Cargo.toml"), "rusty");
        std::fs::write(d.join("pyproject.toml"), "[project]\nname = 'api'\n").unwrap();
        assert_eq!(project_name(d, "pyproject.toml"), "api");
        std::fs::write(d.join("go.mod"), "module example.com/svc\n\ngo 1.22\n").unwrap();
        assert_eq!(project_name(d, "go.mod"), "example.com/svc");
        std::fs::write(
            d.join("pom.xml"),
            "<project><parent><artifactId>parent</artifactId></parent><artifactId>child</artifactId></project>",
        )
        .unwrap();
        assert_eq!(project_name(d, "pom.xml"), "child");
        std::fs::write(d.join("package.json"), "{ broken").unwrap();
        let folder = d.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(project_name(d, "package.json"), folder);
    }

    #[test]
    fn walks_up_from_cwd_then_args_then_exe() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("shop");
        let deep = root.join("src").join("server");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::create_dir(root.join(".git")).unwrap();
        let other = t.path().join("tools");
        std::fs::create_dir_all(other.join("bin")).unwrap();
        std::fs::write(other.join("package.json"), r#"{"name":"tools"}"#).unwrap();
        std::fs::write(other.join("bin").join("run.js"), "").unwrap();

        let mut a = Attributor::new();
        let p = a.attribute(Some(&deep), &[], None).unwrap();
        assert_eq!(p.root, root);
        assert_eq!(p.marker, ".git");
        assert_eq!(p.name, "shop");
        assert_eq!(p.evidence, Evidence::WorkingDir);

        let script = other.join("bin").join("run.js").display().to_string();
        let p = a
            .attribute(None, &["node".into(), "--inspect".into(), script], None)
            .unwrap();
        assert_eq!(p.name, "tools");
        assert_eq!(p.evidence, Evidence::CommandLine);

        let p = a
            .attribute(None, &[], Some(&other.join("bin").join("tool.exe")))
            .unwrap();
        assert_eq!(p.evidence, Evidence::Executable);

        let empty = t.path().join("nothing");
        std::fs::create_dir(&empty).unwrap();
        // tempdir lives under /tmp which has no markers above it.
        assert_eq!(a.attribute(Some(&empty), &[], None), None);
    }

    #[test]
    fn relative_args_need_a_working_dir() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("Cargo.toml"), "[package]\nname=\"svc\"\n").unwrap();
        std::fs::write(t.path().join("main.py"), "").unwrap();
        let mut a = Attributor::new();
        assert_eq!(
            a.attribute(None, &["py".into(), "main.py".into()], None),
            None
        );
    }

    #[test]
    fn system_folders_are_skipped() {
        assert!(is_system_dir(Path::new("C:\\Windows\\System32")));
        assert!(is_system_dir(Path::new("c:/Program Files/nodejs")));
        assert!(is_system_dir(Path::new("/usr/bin")));
        assert!(!is_system_dir(Path::new("C:\\Users\\me\\code\\app")));
        assert!(!is_system_dir(Path::new("/home/me/code")));
        assert!(!is_system_dir(Path::new("C:\\Windowsill")));
    }
}

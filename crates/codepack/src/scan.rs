//! Walks the project top-down, pruning ignored directories before
//! descending (FR-CP-007). Ignore rules: built-in noise, `.gitignore` and
//! `.llmignore` files at any level (gitignore syntax, via the `ignore`
//! crate's matcher). Symbolic links are never followed.

use crate::security::classify;
use crate::{Category, Control, Omission, Options, Progress};
use cooltools_core::{AppError, ErrorCode};
use ignore::Match;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use std::path::{Path, PathBuf};

pub const BUILTIN_NOISE: &[&str] = &[
    ".git/",
    ".hg/",
    ".svn/",
    "node_modules/",
    ".venv/",
    "venv/",
    "env/",
    "ENV/",
    "__pycache__/",
    "*.py[cod]",
    ".pytest_cache/",
    ".mypy_cache/",
    ".ruff_cache/",
    "dist/",
    "build/",
    "target/",
    ".next/",
    ".nuxt/",
    "coverage/",
    "htmlcov/",
    ".idea/",
    ".vscode/",
    ".DS_Store",
    "Thumbs.db",
];

pub const LOCKFILES: &[&str] = &[
    "package-lock.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "bun.lock",
    "bun.lockb",
    "poetry.lock",
    "Pipfile.lock",
    "uv.lock",
    "Cargo.lock",
    "composer.lock",
    "Gemfile.lock",
];

/// A file that passed every check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Included {
    pub rel: String,
    pub abs: PathBuf,
    pub size: u64,
}

/// The result of inspecting a project. Nothing is written anywhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inspection {
    pub root: PathBuf,
    pub project_name: String,
    pub included: Vec<Included>,
    pub omissions: Vec<Omission>,
    pub files_seen: usize,
    pub included_bytes: u64,
}

impl Inspection {
    pub fn count(&self, c: Category) -> usize {
        self.omissions.iter().filter(|o| o.category == c).count()
    }

    /// Ignored directories are pruned whole; this counts them separately.
    pub fn pruned_dirs(&self) -> usize {
        self.omissions
            .iter()
            .filter(|o| o.path.ends_with('/'))
            .count()
    }
}

/// Ignore matchers that apply to one directory level.
struct Level {
    git: Option<Gitignore>,
    llm: Option<Gitignore>,
}

fn load_matcher(dir: &Path, file: &str) -> Option<Gitignore> {
    let path = dir.join(file);
    if !path.is_file() {
        return None;
    }
    let mut b = GitignoreBuilder::new(dir);
    // A malformed line is skipped, like git does; the rest still applies.
    let _ = b.add(&path);
    b.build().ok().filter(|g| !g.is_empty())
}

fn builtin_matcher(root: &Path) -> Gitignore {
    let mut b = GitignoreBuilder::new(root);
    for p in BUILTIN_NOISE {
        let _ = b.add_line(None, p);
    }
    b.build().unwrap_or_else(|_| Gitignore::empty())
}

/// Deepest rule wins, as in git. Returns the source of the rule if ignored.
fn ignored_by(
    levels: &[Level],
    abs: &Path,
    is_dir: bool,
    pick: fn(&Level) -> Option<&Gitignore>,
) -> bool {
    for level in levels.iter().rev() {
        if let Some(g) = pick(level) {
            match g.matched(abs, is_dir) {
                Match::Ignore(_) => return true,
                Match::Whitelist(_) => return false,
                Match::None => {}
            }
        }
    }
    false
}

fn rel_of(root: &Path, abs: &Path) -> String {
    abs.strip_prefix(root)
        .unwrap_or(abs)
        .components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// Checks the chosen folder and returns its canonical path.
pub fn validate_root(path: &Path) -> Result<PathBuf, AppError> {
    let root = path
        .canonicalize()
        .map_err(|e| AppError::io("open the folder", &e))?;
    if !root.is_dir() {
        return Err(AppError::invalid(format!(
            "{} is not a folder",
            path.display()
        )));
    }
    Ok(root)
}

/// Inspects `root`: classifies every file without writing anything.
pub fn inspect(root: &Path, opts: &Options, ctl: &Control) -> Result<Inspection, AppError> {
    let root = validate_root(root)?;
    let project_name = root
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "project".into());
    let builtin = builtin_matcher(&root);
    let mut out = Inspection {
        root: root.clone(),
        project_name,
        included: Vec::new(),
        omissions: Vec::new(),
        files_seen: 0,
        included_bytes: 0,
    };
    let mut levels: Vec<Level> = Vec::new();
    walk(&root, &root, &builtin, &mut levels, opts, ctl, &mut out)?;
    out.included.sort_by(|a, b| a.rel.cmp(&b.rel));
    out.omissions.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

fn walk(
    root: &Path,
    dir: &Path,
    builtin: &Gitignore,
    levels: &mut Vec<Level>,
    opts: &Options,
    ctl: &Control,
    out: &mut Inspection,
) -> Result<(), AppError> {
    ctl.check()?;
    levels.push(Level {
        git: load_matcher(dir, ".gitignore"),
        llm: load_matcher(dir, ".llmignore"),
    });
    let mut entries: Vec<std::fs::DirEntry> = match std::fs::read_dir(dir) {
        Ok(rd) => rd.filter_map(Result::ok).collect(),
        Err(e) => {
            out.omissions.push(Omission {
                path: format!("{}/", rel_of(root, dir)),
                category: Category::Unreadable,
                reason: format!("Couldn't open the folder: {e}"),
            });
            levels.pop();
            return Ok(());
        }
    };
    entries.sort_by_key(|e| e.file_name());

    for entry in entries {
        let abs = entry.path();
        let rel = rel_of(root, &abs);
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_symlink() {
            out.omissions.push(Omission {
                path: rel,
                category: Category::Ignored,
                reason: "Symbolic link (never followed)".into(),
            });
            continue;
        }
        let is_dir = ft.is_dir();
        let reason = if matches!(builtin.matched(&abs, is_dir), Match::Ignore(_)) {
            Some("Built-in rule (dependencies, builds, caches, tools)")
        } else if ignored_by(levels, &abs, is_dir, |l| l.git.as_ref()) {
            Some("Matched .gitignore")
        } else if ignored_by(levels, &abs, is_dir, |l| l.llm.as_ref()) {
            Some("Matched .llmignore")
        } else if !is_dir
            && !opts.include_lockfiles
            && LOCKFILES.contains(&entry.file_name().to_string_lossy().as_ref())
        {
            Some("Lockfile (lockfiles are turned off)")
        } else {
            None
        };
        if let Some(reason) = reason {
            out.omissions.push(Omission {
                path: if is_dir { format!("{rel}/") } else { rel },
                category: Category::Ignored,
                reason: if is_dir {
                    format!("{reason}; folder skipped without reading it")
                } else {
                    reason.into()
                },
            });
            continue;
        }
        if is_dir {
            walk(root, &abs, builtin, levels, opts, ctl, out)?;
            continue;
        }
        if !ft.is_file() {
            continue;
        }
        out.files_seen += 1;
        if out.files_seen.is_multiple_of(200) {
            ctl.check()?;
            (ctl.progress)(Progress::Scanning {
                files_seen: out.files_seen,
            });
        }
        let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
        match classify(&rel, &abs, size, opts.max_file_bytes) {
            Some(o) => out.omissions.push(o),
            None => {
                out.included_bytes += size;
                out.included.push(Included { rel, abs, size });
            }
        }
    }
    levels.pop();
    Ok(())
}

/// The outputs folder must not be inside the project (FR-CP-005).
pub fn check_output_outside(root: &Path, out_dir: &Path) -> Result<(), AppError> {
    let out = out_dir
        .canonicalize()
        .unwrap_or_else(|_| out_dir.to_path_buf());
    if out.starts_with(root) {
        return Err(AppError::new(
            ErrorCode::PathEscape,
            "The outputs folder is inside the project. CodePack never writes into the project; choose another outputs folder in Settings.",
        ));
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::no_control;

    pub fn project() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        let w = |rel: &str, body: &str| {
            let f = p.join(rel);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, body).unwrap();
        };
        w("src/main.rs", "fn main() {}\n");
        w("src/lib/util.py", "def f():\n    return 1\n");
        w("README.md", "# Demo\n");
        w(".gitignore", "secret-dir/\n*.log\n!keep.log\n");
        w(".llmignore", "docs/drafts/\n");
        w("app.log", "noise");
        w("keep.log", "kept");
        w("secret-dir/a.txt", "x");
        w("docs/drafts/d.md", "draft");
        w("docs/guide.md", "guide");
        w("node_modules/pkg/index.js", "x");
        w(".env", "TOKEN=1");
        w(".env.example", "TOKEN=");
        w("Cargo.lock", "# lock");
        w("nested/.gitignore", "local.txt\n");
        w("nested/local.txt", "x");
        w("nested/other.txt", "y");
        d
    }

    #[test]
    fn classifies_and_prunes() {
        let d = project();
        let r = no_control(|c| inspect(d.path(), &Options::default(), c)).unwrap();
        let inc: Vec<&str> = r.included.iter().map(|i| i.rel.as_str()).collect();
        assert_eq!(
            inc,
            [
                ".env.example",
                ".gitignore",
                ".llmignore",
                "Cargo.lock",
                "README.md",
                "docs/guide.md",
                "keep.log",
                "nested/.gitignore",
                "nested/other.txt",
                "src/lib/util.py",
                "src/main.rs"
            ]
        );
        let omitted: Vec<&str> = r.omissions.iter().map(|o| o.path.as_str()).collect();
        for want in [
            ".env",
            "app.log",
            "docs/drafts/",
            "nested/local.txt",
            "node_modules/",
            "secret-dir/",
        ] {
            assert!(omitted.contains(&want), "{want} not in {omitted:?}");
        }
        // Pruned folders are one record each; their files are never listed.
        assert!(!omitted.iter().any(|p| p.starts_with("node_modules/pkg")));
        assert_eq!(r.count(Category::Sensitive), 1);
    }

    #[test]
    fn lockfiles_can_be_excluded() {
        let d = project();
        let opts = Options {
            include_lockfiles: false,
            ..Options::default()
        };
        let r = no_control(|c| inspect(d.path(), &opts, c)).unwrap();
        assert!(!r.included.iter().any(|i| i.rel == "Cargo.lock"));
    }

    #[test]
    fn cancel_stops_the_scan() {
        let d = project();
        let cancel = std::sync::atomic::AtomicBool::new(true);
        let progress = |_p: Progress| {};
        let ctl = Control {
            cancel: &cancel,
            progress: &progress,
        };
        assert_eq!(
            inspect(d.path(), &Options::default(), &ctl)
                .unwrap_err()
                .code,
            ErrorCode::Cancelled
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_are_not_followed() {
        let d = project();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("leak.txt"), "secret").unwrap();
        std::os::unix::fs::symlink(outside.path(), d.path().join("link")).unwrap();
        let r = no_control(|c| inspect(d.path(), &Options::default(), c)).unwrap();
        assert!(!r.included.iter().any(|i| i.rel.starts_with("link")));
        assert!(r.omissions.iter().any(|o| o.path == "link"));
    }

    #[test]
    fn outputs_inside_project_are_refused() {
        let d = project();
        let root = d.path().canonicalize().unwrap();
        assert!(check_output_outside(&root, &root.join("out")).is_err());
        let other = tempfile::tempdir().unwrap();
        assert!(check_output_outside(&root, other.path()).is_ok());
    }
}

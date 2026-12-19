//! Finding repositories under a folder (FR-SP-001) and suggesting
//! after-update commands from lockfiles and compose files (FR-SP-002).

use crate::model::{Command, Repo, Schedule};
use std::path::{Path, PathBuf};

const SKIP: &[&str] = &[
    "node_modules",
    "vendor",
    "dist",
    "build",
    "target",
    ".venv",
    "venv",
    "__pycache__",
];
pub const MAX_DEPTH: usize = 4;
const MAX_REPOS: usize = 500;

/// Git repository roots under `folder` (including `folder` itself), sorted.
pub fn find_repos(folder: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    walk(folder, 0, &mut out);
    out.sort();
    out
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if out.len() >= MAX_REPOS {
        return;
    }
    if dir.join(".git").exists() {
        out.push(dir.to_path_buf());
        return; // don't look for repositories inside repositories
    }
    if depth >= MAX_DEPTH {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut children: Vec<PathBuf> = rd
        .filter_map(Result::ok)
        .filter(|e| {
            e.file_type()
                .map(|t| t.is_dir() && !t.is_symlink())
                .unwrap_or(false)
        })
        .map(|e| e.path())
        .filter(|p| {
            let n = p
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            !n.starts_with('.') && !SKIP.contains(&n.as_str())
        })
        .collect();
    children.sort();
    for c in children {
        walk(&c, depth + 1, out);
    }
}

type Rule = (&'static [&'static str], &'static str, &'static str);

/// One install per group: the first match wins.
const RULES: &[&[Rule]] = &[
    &[
        (&["bun.lock", "bun.lockb"], "bun install", "bun install"),
        (&["pnpm-lock.yaml"], "pnpm install", "pnpm install"),
        (&["yarn.lock"], "yarn install", "yarn install"),
        (&["package-lock.json"], "npm install", "npm install"),
    ],
    &[
        (&["uv.lock"], "uv sync", "uv sync"),
        (
            &["requirements.txt"],
            "pip install",
            "pip install -r requirements.txt",
        ),
    ],
    &[(
        &[
            "docker-compose.yml",
            "docker-compose.yaml",
            "compose.yml",
            "compose.yaml",
        ],
        "docker compose",
        "docker compose up -d --build",
    )],
];

fn suggest_in(folder: &Path, cwd: &str) -> Vec<Command> {
    let mut v = Vec::new();
    for group in RULES {
        if let Some((_, label, line)) = group
            .iter()
            .find(|(files, _, _)| files.iter().any(|f| folder.join(f).is_file()))
        {
            v.push(Command {
                label: if cwd == "." {
                    label.to_string()
                } else {
                    format!("{label} ({cwd})")
                },
                line: line.to_string(),
                cwd: cwd.to_string(),
                enabled: true,
                timeout_s: 900,
            });
        }
    }
    v
}

/// Suggestions from the root and its direct subfolders; Docker steps last.
pub fn suggest_commands(root: &Path) -> Vec<Command> {
    let mut found = suggest_in(root, ".");
    let mut children: Vec<PathBuf> = std::fs::read_dir(root)
        .map(|rd| {
            rd.filter_map(Result::ok)
                .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
                .map(|e| e.path())
                .filter(|p| {
                    let n = p
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_default();
                    !n.starts_with('.') && !SKIP.contains(&n.as_str())
                })
                .collect()
        })
        .unwrap_or_default();
    children.sort();
    for c in children.iter().take(50) {
        let name = c
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        found.extend(suggest_in(c, &name));
    }
    found.sort_by_key(|c| c.line.starts_with("docker"));
    found
}

/// A repository definition with remote, branch and commands pre-filled.
pub fn suggest_repo(root: &Path, existing_ids: &[String]) -> Repo {
    let name = root
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "repository".into());
    let remotes = crate::git::remotes(root);
    let remote = if remotes.is_empty() || remotes.iter().any(|r| r == "origin") {
        "origin".to_string()
    } else {
        remotes[0].clone()
    };
    let branch = crate::git::query(root, &["branch", "--show-current"]).filter(|b| !b.is_empty());
    Repo {
        id: unique_id(&name, existing_ids),
        name,
        root: root.display().to_string(),
        remote,
        branch,
        commands: suggest_commands(root),
        schedule: Schedule::default(),
        enabled: true,
        schedule_since: None,
        last_scheduled: None,
        runs: Vec::new(),
    }
}

pub fn unique_id(name: &str, existing: &[String]) -> String {
    let base: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .trim_matches('-')
        .to_string();
    let base = if base.is_empty() {
        "repository".to_string()
    } else {
        base
    };
    (1..)
        .map(|n| {
            if n == 1 {
                base.clone()
            } else {
                format!("{base}-{n}")
            }
        })
        .find(|id| !existing.contains(id))
        .unwrap_or(base)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_repos_but_not_inside_them_or_in_skipped_folders() {
        let d = tempfile::tempdir().unwrap();
        for p in [
            "a/.git",
            "b/c/.git",
            "a/inner/.git",
            "node_modules/x/.git",
            ".hidden/y/.git",
        ] {
            std::fs::create_dir_all(d.path().join(p)).unwrap();
        }
        let found: Vec<String> = find_repos(d.path())
            .iter()
            .map(|p| {
                p.strip_prefix(d.path())
                    .unwrap()
                    .display()
                    .to_string()
                    .replace('\\', "/")
            })
            .collect();
        assert_eq!(found, ["a", "b/c"]);
    }

    #[test]
    fn suggestions_pick_one_install_per_group_and_docker_last() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        for f in [
            "compose.yaml",
            "bun.lock",
            "package-lock.json",
            "uv.lock",
            "web/pnpm-lock.yaml",
        ] {
            let f = p.join(f);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, "").unwrap();
        }
        let lines: Vec<String> = suggest_commands(p)
            .iter()
            .map(|c| format!("{}@{}", c.line, c.cwd))
            .collect();
        assert_eq!(
            lines,
            [
                "bun install@.",
                "uv sync@.",
                "pnpm install@web",
                "docker compose up -d --build@."
            ]
        );
    }

    #[test]
    fn ids_are_unique() {
        assert_eq!(unique_id("My Repo", &[]), "my-repo");
        assert_eq!(unique_id("My Repo", &["my-repo".into()]), "my-repo-2");
    }
}

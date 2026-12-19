//! Markdown bundles: each file in a language-fenced block with an anchor,
//! packed greedily up to a soft character target, whole files only.

use crate::scan::Included;
use crate::{Control, Progress};
use cooltools_core::AppError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bundle {
    pub name: String,
    pub files: Vec<String>,
    pub content: String,
}

const LANGUAGES: &[(&str, &str, &str)] = &[
    ("py", "python", "Python"),
    ("js", "javascript", "JavaScript"),
    ("mjs", "javascript", "JavaScript"),
    ("cjs", "javascript", "JavaScript"),
    ("jsx", "jsx", "JSX"),
    ("ts", "typescript", "TypeScript"),
    ("tsx", "tsx", "TSX"),
    ("html", "html", "HTML"),
    ("htm", "html", "HTML"),
    ("css", "css", "CSS"),
    ("scss", "scss", "SCSS"),
    ("sass", "sass", "Sass"),
    ("json", "json", "JSON"),
    ("yaml", "yaml", "YAML"),
    ("yml", "yaml", "YAML"),
    ("md", "markdown", "Markdown"),
    ("markdown", "markdown", "Markdown"),
    ("sh", "bash", "Shell"),
    ("bash", "bash", "Shell"),
    ("bat", "batch", "Batch"),
    ("cmd", "batch", "Batch"),
    ("ps1", "powershell", "PowerShell"),
    ("go", "go", "Go"),
    ("rs", "rust", "Rust"),
    ("java", "java", "Java"),
    ("c", "c", "C"),
    ("h", "c", "C Header"),
    ("cpp", "cpp", "C++"),
    ("hpp", "cpp", "C++ Header"),
    ("rb", "ruby", "Ruby"),
    ("php", "php", "PHP"),
    ("sql", "sql", "SQL"),
    ("toml", "toml", "TOML"),
    ("ini", "ini", "INI"),
    ("xml", "xml", "XML"),
    ("svg", "xml", "SVG"),
    ("dockerfile", "dockerfile", "Dockerfile"),
    ("slint", "slint", "Slint"),
    ("cs", "csharp", "C#"),
    ("kt", "kotlin", "Kotlin"),
    ("swift", "swift", "Swift"),
];

/// Stable anchor slug from a relative path: `file-src-main-rs`.
pub fn anchor(rel: &str) -> String {
    let mut slug = String::new();
    let mut dash = false;
    for c in rel.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
            dash = false;
        } else if !dash {
            slug.push('-');
            dash = true;
        }
    }
    format!("file-{}", slug.trim_matches('-'))
}

/// `(fence identifier, display name)` for a path.
pub fn language(rel: &str) -> (&'static str, &'static str) {
    let name = rel.rsplit('/').next().unwrap_or(rel).to_lowercase();
    if name == "dockerfile" {
        return ("dockerfile", "Dockerfile");
    }
    if name == "makefile" {
        return ("makefile", "Makefile");
    }
    let ext = name.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    LANGUAGES
        .iter()
        .find(|(e, _, _)| *e == ext)
        .map(|(_, f, d)| (*f, *d))
        .unwrap_or(("text", "Text"))
}

/// Formats one file. The fence is longer than any backtick run inside the
/// content, so embedded Markdown can't end the block early.
pub fn file_block(rel: &str, content: &str, size: u64) -> String {
    let (fence_lang, display) = language(rel);
    let lines = content.lines().count();
    let longest = content.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat((longest + 1).max(3));
    let body = content.strip_suffix('\n').unwrap_or(content);
    format!(
        "<a id=\"{}\"></a>\n## FILE: `{rel}`\n\n**Language:** {display}\n**Lines:** {lines}\n**Bytes:** {size}\n\n{fence}{fence_lang}\n{body}\n{fence}\n\n---",
        anchor(rel)
    )
}

/// Packs files (already sorted by path) into bundles of about
/// `target_chars` characters each.
pub fn build(
    files: &[Included],
    target_chars: usize,
    ctl: &Control,
) -> Result<Vec<Bundle>, AppError> {
    let mut bundles = Vec::new();
    let mut names: Vec<String> = Vec::new();
    let mut blocks: Vec<String> = Vec::new();
    let mut chars = 0usize;
    let flush = |bundles: &mut Vec<Bundle>, names: &mut Vec<String>, blocks: &mut Vec<String>| {
        let mut content = blocks.join("\n\n");
        content.push('\n');
        bundles.push(Bundle {
            name: format!("bundle_{:03}.md", bundles.len() + 1),
            files: std::mem::take(names),
            content,
        });
        blocks.clear();
    };
    for (i, f) in files.iter().enumerate() {
        if i.is_multiple_of(50) {
            ctl.check()?;
            (ctl.progress)(Progress::Bundling {
                done: i,
                total: files.len(),
            });
        }
        let content = match std::fs::read(&f.abs) {
            Ok(b) => String::from_utf8_lossy(&b).into_owned(),
            Err(e) => format!("[Unreadable file: {e}]"),
        };
        let block = file_block(&f.rel, &content, f.size);
        let len = block.chars().count();
        if !names.is_empty() && chars + len > target_chars {
            flush(&mut bundles, &mut names, &mut blocks);
            chars = 0;
        }
        names.push(f.rel.clone());
        blocks.push(block);
        chars += len;
    }
    if !names.is_empty() {
        flush(&mut bundles, &mut names, &mut blocks);
    }
    Ok(bundles)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anchors_and_languages() {
        assert_eq!(anchor("src/Main.rs"), "file-src-main-rs");
        assert_eq!(anchor("a//b--c.d"), "file-a-b-c-d");
        assert_eq!(language("x/Dockerfile"), ("dockerfile", "Dockerfile"));
        assert_eq!(language("a.TSX"), ("tsx", "TSX"));
        assert_eq!(language("LICENSE"), ("text", "Text"));
    }

    #[test]
    fn fences_outgrow_embedded_backticks() {
        let b = file_block("doc.md", "Example:\n````\ncode\n````\n", 25);
        assert!(b.contains("`````markdown\n"));
        assert!(b.contains("**Lines:** 4"));
        let b = file_block("a.rs", "fn x() {}", 9);
        assert!(b.contains("```rust\nfn x() {}\n```"));
    }

    #[test]
    fn packs_whole_files_greedily() {
        let d = tempfile::tempdir().unwrap();
        let mut files = Vec::new();
        for i in 0..5 {
            let p = d.path().join(format!("f{i}.txt"));
            std::fs::write(&p, "x".repeat(400)).unwrap();
            files.push(Included {
                rel: format!("f{i}.txt"),
                abs: p,
                size: 400,
            });
        }
        let bundles = crate::no_control(|c| build(&files, 1200, c)).unwrap();
        assert_eq!(bundles.len(), 3);
        assert_eq!(bundles[0].name, "bundle_001.md");
        assert_eq!(bundles[0].files, ["f0.txt", "f1.txt"]);
        assert!(bundles.iter().all(|b| b.content.ends_with("---\n")));
    }
}

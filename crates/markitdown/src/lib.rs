//! MarkItDown (SRS 3.6): converts local documents to Markdown with native
//! converters. Each converter states what it keeps and what it drops
//! (FR-MD-001); a file that can't be converted fails with a typed reason
//! and the rest of the batch carries on (FR-MD-003).

pub mod csv;
pub mod docx;
pub mod html;
pub mod md;
pub mod ooxml;
pub mod output;
pub mod pdf;
pub mod pptx;
pub mod text;
pub mod xlsx;
pub mod xml;

use std::path::Path;

/// Largest input accepted.
pub const MAX_INPUT_BYTES: u64 = 100 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureKind {
    Unsupported,
    Encrypted,
    Corrupt,
    TooLarge,
    Io,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub kind: FailureKind,
    pub reason: String,
}

impl Failure {
    pub fn new(kind: FailureKind, reason: impl Into<String>) -> Self {
        Failure {
            kind,
            reason: reason.into(),
        }
    }
    pub fn corrupt(why: &str) -> Self {
        Self::new(
            FailureKind::Corrupt,
            format!("The file can't be read: {why}."),
        )
    }
    pub fn encrypted() -> Self {
        Self::new(
            FailureKind::Encrypted,
            "The file is password-protected. Remove the password and try again.",
        )
    }
    pub fn too_large(why: &str) -> Self {
        Self::new(
            FailureKind::TooLarge,
            format!("The file is too large: {why}."),
        )
    }
}

/// One supported format, as listed in the "Supported formats" panel.
#[derive(Debug, Clone, Copy)]
pub struct Format {
    pub name: &'static str,
    pub extensions: &'static [&'static str],
    pub keeps: &'static str,
    pub drops: &'static str,
}

pub const FORMATS: [Format; 9] = [
    Format {
        name: "Word",
        extensions: &["docx"],
        keeps: "Headings, paragraphs, bold and italic, bulleted and numbered lists, links, tables",
        drops: "Images (only referenced by name), comments, headers and footers, text boxes, colours and fonts",
    },
    Format {
        name: "Excel",
        extensions: &["xlsx"],
        keeps: "Every sheet as a table with its last calculated values",
        drops: "Formulas, number and date formatting, charts, merged-cell layout, and rows after the first 5,000 in a sheet",
    },
    Format {
        name: "PowerPoint",
        extensions: &["pptx"],
        keeps: "Slides in order with titles, text, tables and speaker notes",
        drops: "Images, charts, SmartArt and layout",
    },
    Format {
        name: "PDF",
        extensions: &["pdf"],
        keeps: "The text layer, page by page",
        drops: "Headings, tables and layout become plain text; scanned pages without text give nothing (no OCR)",
    },
    Format {
        name: "Web page",
        extensions: &["html", "htm", "xhtml"],
        keeps: "Headings, paragraphs, emphasis, links, images by reference, lists, code, quotes, tables",
        drops: "Scripts, styles, forms and layout",
    },
    Format {
        name: "CSV",
        extensions: &["csv", "tsv"],
        keeps: "One table; the first row is the header",
        drops: "Rows after the first 10,000",
    },
    Format {
        name: "JSON",
        extensions: &["json"],
        keeps: "The data, pretty-printed in a code block",
        drops: "nothing",
    },
    Format {
        name: "XML",
        extensions: &["xml"],
        keeps: "The document as-is in a code block",
        drops: "nothing",
    },
    Format {
        name: "Text",
        extensions: &["txt", "md", "markdown", "log", "text"],
        keeps: "The text as-is",
        drops: "nothing",
    },
];

/// Images and audio are not supported in this version (BR-MD-002).
const MEDIA: [&str; 14] = [
    "png", "jpg", "jpeg", "gif", "bmp", "webp", "tif", "tiff", "heic", "mp3", "wav", "m4a", "ogg",
    "flac",
];

pub fn extension(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

pub fn is_supported(path: &Path) -> bool {
    let ext = extension(path);
    FORMATS.iter().any(|f| f.extensions.contains(&ext.as_str()))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Converted {
    pub markdown: String,
    pub format: &'static str,
}

/// Converts a file's bytes, choosing the converter by extension.
pub fn convert_bytes(bytes: Vec<u8>, ext: &str) -> Result<Converted, Failure> {
    let format = FORMATS
        .iter()
        .find(|f| f.extensions.contains(&ext))
        .map(|f| f.name);
    let Some(format) = format else {
        let why = if MEDIA.contains(&ext) {
            "Images and audio aren't supported yet.".to_string()
        } else if matches!(ext, "doc" | "xls" | "ppt") {
            format!("Old Office files (.{ext}) aren't supported. Save it as .{ext}x and try again.")
        } else if ext.is_empty() {
            "Files without an extension aren't supported.".to_string()
        } else {
            format!(".{ext} files aren't supported.")
        };
        return Err(Failure::new(FailureKind::Unsupported, why));
    };
    // Converters run on untrusted files; a panic in one fails only that file.
    let result = std::panic::catch_unwind(move || match format {
        "Word" => docx::convert(bytes),
        "Excel" => xlsx::convert(bytes),
        "PowerPoint" => pptx::convert(bytes),
        "PDF" => pdf::convert(&bytes),
        "Web page" => text::decode(&bytes).map(|t| {
            let (body, title) = html::convert(&t);
            match title {
                Some(t) if !body.starts_with("# ") => md::tidy(&format!("# {t}\n\n{body}")),
                _ => body,
            }
        }),
        "CSV" => text::decode(&bytes).map(|t| csv::convert(&t, ext == "tsv")),
        "JSON" => text::json(&bytes),
        "XML" => text::xml(&bytes),
        _ => text::decode(&bytes).map(|t| md::tidy(&t)),
    })
    .unwrap_or_else(|_| {
        Err(Failure::corrupt(
            "the converter stopped on unexpected content",
        ))
    });
    result.map(|markdown| Converted { markdown, format })
}

/// Reads and converts one file.
pub fn convert_file(path: &Path) -> Result<Converted, Failure> {
    let meta = std::fs::metadata(path)
        .map_err(|e| Failure::new(FailureKind::Io, format!("The file can't be opened: {e}.")))?;
    if !meta.is_file() {
        return Err(Failure::new(FailureKind::Unsupported, "It isn't a file."));
    }
    if meta.len() > MAX_INPUT_BYTES {
        return Err(Failure::too_large("files can be up to 100 MB"));
    }
    let ext = extension(path);
    if !is_supported(path) {
        return convert_bytes(Vec::new(), &ext);
    }
    let bytes = std::fs::read(path)
        .map_err(|e| Failure::new(FailureKind::Io, format!("The file can't be read: {e}.")))?;
    convert_bytes(bytes, &ext)
}

#[cfg(test)]
mod tests;

//! PDF text extraction (no OCR), page by page.

use crate::{Failure, md};

pub fn convert(bytes: &[u8]) -> Result<String, Failure> {
    let pages = pdf_extract::extract_text_from_mem_by_pages(bytes).map_err(|e| {
        let msg = e.to_string().to_lowercase();
        if msg.contains("encrypt") || msg.contains("password") || msg.contains("decrypt") {
            Failure::encrypted()
        } else {
            Failure::corrupt(&format!("it isn't a readable PDF ({e})"))
        }
    })?;
    let mut out = String::new();
    let mut any = false;
    for (i, page) in pages.iter().enumerate() {
        let text = page.trim();
        if pages.len() > 1 {
            out.push_str(&format!("## Page {}\n\n", i + 1));
        }
        if text.is_empty() {
            out.push_str("*(no text on this page)*\n\n");
        } else {
            any = true;
            out.push_str(text);
            out.push_str("\n\n");
        }
    }
    if !any {
        return Err(Failure::new(
            crate::FailureKind::Unsupported,
            "The PDF has no text layer (it may be scanned images). Text recognition isn't supported.",
        ));
    }
    Ok(md::tidy(&out))
}

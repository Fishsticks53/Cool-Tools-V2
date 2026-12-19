//! The managed block: text between two HTML comments that Markdown viewers
//! hide. Only this block is ever changed by the app.

pub const BEGIN: &str =
    "<!-- cooltools:agentsync begin (managed by Cool Tools; edit in the app) -->";
pub const END: &str = "<!-- cooltools:agentsync end -->";
const BEGIN_PREFIX: &str = "<!-- cooltools:agentsync begin";

/// What a file contains.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Parsed {
    /// No managed block.
    NoBlock,
    /// One well-formed block; `inner` is its content without the markers.
    Block {
        inner: String,
        start: usize,
        end: usize,
    },
    /// Markers are unbalanced or repeated; the app will not touch the file.
    Malformed(String),
}

pub fn parse(text: &str) -> Parsed {
    let begins: Vec<usize> = text.match_indices(BEGIN_PREFIX).map(|(i, _)| i).collect();
    let ends: Vec<usize> = text.match_indices(END).map(|(i, _)| i).collect();
    match (begins.len(), ends.len()) {
        (0, 0) => Parsed::NoBlock,
        (1, 1) if begins[0] < ends[0] => {
            let b = begins[0];
            let inner_start = text[b..].find('\n').map_or(text.len(), |i| b + i + 1);
            let e = ends[0];
            let inner_end = if inner_start <= e { e } else { inner_start };
            let inner = text[inner_start..inner_end]
                .trim_end_matches(['\n', '\r'])
                .replace("\r\n", "\n");
            Parsed::Block {
                inner,
                start: b,
                end: e + END.len(),
            }
        }
        _ => Parsed::Malformed(format!(
            "The file has {} start and {} end markers for the managed block. Fix it by hand so there is one of each (or none).",
            begins.len(),
            ends.len()
        )),
    }
}

fn uses_crlf(text: &str) -> bool {
    text.contains("\r\n")
}

/// Returns the file text with the managed block set to `inner`. Text
/// outside the block is unchanged; a missing block is appended at the end.
/// The file's line-ending style is kept.
pub fn apply(text: &str, inner: &str) -> Result<String, String> {
    let crlf = uses_crlf(text);
    let body = inner.trim_end_matches(['\n', '\r']).replace("\r\n", "\n");
    let mut block = format!("{BEGIN}\n");
    if !body.is_empty() {
        block.push_str(&body);
        block.push('\n');
    }
    block.push_str(END);
    let out = match parse(text) {
        Parsed::Malformed(m) => return Err(m),
        Parsed::Block { start, end, .. } => {
            let block = if crlf {
                block.replace('\n', "\r\n")
            } else {
                block
            };
            format!("{}{}{}", &text[..start], block, &text[end..])
        }
        Parsed::NoBlock => {
            let nl = if crlf { "\r\n" } else { "\n" };
            let block = if crlf {
                block.replace('\n', "\r\n")
            } else {
                block
            };
            if text.trim().is_empty() {
                format!("{block}{nl}")
            } else {
                let base = text.trim_end_matches(['\n', '\r']);
                format!("{base}{nl}{nl}{block}{nl}")
            }
        }
    };
    Ok(out)
}

/// The hand-written text outside the block (for showing what is kept).
pub fn outside(text: &str) -> String {
    match parse(text) {
        Parsed::Block { start, end, .. } => format!("{}{}", &text[..start], &text[end..])
            .trim()
            .to_string(),
        _ => text.trim().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn append_to_hand_written_file_and_replace_later() {
        let original = "# My notes\n\nKeep this.\n";
        let once = apply(original, "Be brief.").unwrap();
        assert!(once.starts_with("# My notes\n\nKeep this.\n\n<!-- cooltools:agentsync begin"));
        let start = once.find(BEGIN).unwrap();
        assert_eq!(
            parse(&once),
            Parsed::Block {
                inner: "Be brief.".into(),
                start,
                end: once.len() - 1
            }
        );
        let twice = apply(&once, "Be very brief.\nRun tests.").unwrap();
        assert!(twice.contains("Keep this."));
        assert!(twice.contains("Be very brief.\nRun tests.\n<!-- cooltools:agentsync end -->"));
        assert!(!twice.contains("Be brief."));
        assert_eq!(outside(&twice), "# My notes\n\nKeep this.");
    }

    #[test]
    fn text_after_the_block_is_kept() {
        let t = format!("top\n{BEGIN}\nold\n{END}\nbottom\n");
        let out = apply(&t, "new").unwrap();
        assert_eq!(out, format!("top\n{BEGIN}\nnew\n{END}\nbottom\n"));
    }

    #[test]
    fn crlf_files_stay_crlf() {
        let t = "line one\r\nline two\r\n";
        let out = apply(t, "a\nb").unwrap();
        assert!(!out.replace("\r\n", "").contains('\n'), "{out:?}");
        assert!(matches!(parse(&out), Parsed::Block { ref inner, .. } if inner == "a\nb"));
    }

    #[test]
    fn empty_file_gets_just_the_block() {
        assert_eq!(apply("", "x").unwrap(), format!("{BEGIN}\nx\n{END}\n"));
        assert_eq!(apply("", "").unwrap(), format!("{BEGIN}\n{END}\n"));
    }

    #[test]
    fn malformed_markers_are_refused() {
        let t = format!("{BEGIN}\nx\n");
        assert!(matches!(parse(&t), Parsed::Malformed(_)));
        assert!(apply(&t, "y").is_err());
        let t = format!("{END}\n{BEGIN}\n");
        assert!(matches!(parse(&t), Parsed::Malformed(_)));
    }
}

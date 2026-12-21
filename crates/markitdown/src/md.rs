//! Markdown helpers: tables and escaping.

/// Escapes a table cell: pipes, and line breaks as `<br>`.
pub fn cell(s: &str) -> String {
    s.trim()
        .replace('\\', "\\\\")
        .replace('|', "\\|")
        .replace("\r\n", "<br>")
        .replace(['\n', '\r'], "<br>")
}

/// A Markdown table; the first row is the header. Short rows are padded.
pub fn table(rows: &[Vec<String>]) -> String {
    let width = rows.iter().map(|r| r.len()).max().unwrap_or(0);
    if width == 0 {
        return String::new();
    }
    let mut out = String::new();
    for (i, r) in rows.iter().enumerate() {
        out.push('|');
        for c in 0..width {
            out.push(' ');
            out.push_str(&cell(r.get(c).map(String::as_str).unwrap_or("")));
            out.push_str(" |");
        }
        out.push('\n');
        if i == 0 {
            out.push('|');
            for _ in 0..width {
                out.push_str(" --- |");
            }
            out.push('\n');
        }
    }
    out
}

/// A fenced code block whose fence can't be closed by the content.
pub fn fence(lang: &str, body: &str) -> String {
    let mut ticks = 3;
    let mut run = 0;
    for c in body.chars() {
        if c == '`' {
            run += 1;
            ticks = ticks.max(run + 1);
        } else {
            run = 0;
        }
    }
    let f = "`".repeat(ticks);
    format!("{f}{lang}\n{}\n{f}\n", body.trim_end_matches('\n'))
}

/// Collapses runs of three or more newlines to two.
pub fn tidy(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut newlines = 0;
    for c in s.chars() {
        if c == '\n' {
            newlines += 1;
            if newlines > 2 {
                continue;
            }
        } else {
            newlines = 0;
        }
        out.push(c);
    }
    format!("{}\n", out.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_and_fences() {
        let t = table(&[vec!["Name".into(), "Note".into()], vec!["a|b".into()]]);
        assert_eq!(t, "| Name | Note |\n| --- | --- |\n| a\\|b |  |\n");
        assert_eq!(fence("json", "{}"), "```json\n{}\n```\n");
        assert!(fence("", "x ``` y").starts_with("````\n"));
        assert_eq!(tidy("a\n\n\n\nb\n"), "a\n\nb\n");
        assert_eq!(cell("x\ny"), "x<br>y");
    }
}

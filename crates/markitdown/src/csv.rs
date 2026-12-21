//! CSV and TSV (RFC 4180 quoting) to a Markdown table. The delimiter is
//! guessed from the first line for .csv files (comma or semicolon).

use crate::md;

const MAX_ROWS: usize = 10_000;

pub fn parse(text: &str, delim: char) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    field.push('"');
                    chars.next();
                } else {
                    quoted = false;
                }
            } else {
                field.push(c);
            }
            continue;
        }
        match c {
            '"' if field.is_empty() => quoted = true,
            c if c == delim => row.push(std::mem::take(&mut field)),
            '\r' => {}
            '\n' => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            c => field.push(c),
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows
}

pub fn convert(text: &str, tab: bool) -> String {
    let text = text.trim_start_matches('\u{feff}');
    let delim = if tab {
        '\t'
    } else {
        let first = text.lines().next().unwrap_or("");
        if first.matches(';').count() > first.matches(',').count() {
            ';'
        } else {
            ','
        }
    };
    let mut rows = parse(text, delim);
    rows.retain(|r| r.iter().any(|c| !c.trim().is_empty()));
    let truncated = rows.len() > MAX_ROWS + 1;
    rows.truncate(MAX_ROWS + 1);
    let mut out = md::table(&rows);
    if truncated {
        out.push_str(&format!("\n*Only the first {MAX_ROWS} rows are shown.*\n"));
    }
    md::tidy(&out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn quotes_and_delimiters() {
        let rows = super::parse("a,\"b,c\",\"say \"\"hi\"\"\"\r\n1,\"two\nlines\",3\n", ',');
        assert_eq!(
            rows,
            [vec!["a", "b,c", "say \"hi\""], vec!["1", "two\nlines", "3"]]
        );
        let md = super::convert("name;age\nAna;3\n", false);
        assert_eq!(md, "| name | age |\n| --- | --- |\n| Ana | 3 |\n");
        let md = super::convert("x\ty\n1\t2", true);
        assert!(md.contains("| 1 | 2 |"));
    }
}

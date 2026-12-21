//! Excel (.xlsx): each sheet becomes a heading and a table. Cell values are
//! shown as stored (the last calculated value for formulas); number
//! formats such as dates are not applied.

use crate::Failure;
use crate::md;
use crate::ooxml::Package;
use crate::xml::Element;

const MAX_ROWS: usize = 5000;
const MAX_COLS: usize = 200;

/// "BC12" -> zero-based column 54.
fn column(cell_ref: &str) -> Option<usize> {
    let mut col = 0usize;
    let mut any = false;
    for c in cell_ref.chars() {
        if c.is_ascii_alphabetic() {
            col = col * 26 + (c.to_ascii_uppercase() as usize - 'A' as usize + 1);
            any = true;
        } else {
            break;
        }
    }
    any.then(|| col - 1)
}

fn shared_strings(pkg: &mut Package) -> Result<Vec<String>, Failure> {
    let Some(root) = pkg.xml("xl/sharedStrings.xml")? else {
        return Ok(Vec::new());
    };
    Ok(root
        .elements()
        .filter(|e| e.name == "si")
        .map(|si| {
            // Rich text: concatenate the runs' <t>, skipping phonetic hints.
            si.descendants("t")
                .into_iter()
                .map(Element::text)
                .collect::<String>()
        })
        .collect())
}

fn cell_value(c: &Element, strings: &[String]) -> String {
    let v = c.child("v").map(Element::text).unwrap_or_default();
    match c.attr("t") {
        Some("s") => v
            .trim()
            .parse::<usize>()
            .ok()
            .and_then(|i| strings.get(i).cloned())
            .unwrap_or_default(),
        Some("inlineStr") => c
            .child("is")
            .map(|is| is.descendants("t").into_iter().map(Element::text).collect())
            .unwrap_or_default(),
        Some("b") => {
            if v.trim() == "1" {
                "TRUE".into()
            } else {
                "FALSE".into()
            }
        }
        Some("e") => v,
        _ => v,
    }
}

fn sheet_rows(sheet: &Element, strings: &[String]) -> (Vec<Vec<String>>, bool) {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut truncated = false;
    let Some(data) = sheet.child("sheetData") else {
        return (rows, false);
    };
    for row in data.elements().filter(|e| e.name == "row") {
        if rows.len() >= MAX_ROWS {
            truncated = true;
            break;
        }
        let mut cells: Vec<String> = Vec::new();
        for (i, c) in row.elements().filter(|e| e.name == "c").enumerate() {
            let col = c.attr("r").and_then(column).unwrap_or(i);
            if col >= MAX_COLS {
                truncated = true;
                continue;
            }
            if cells.len() <= col {
                cells.resize(col + 1, String::new());
            }
            cells[col] = cell_value(c, strings);
        }
        rows.push(cells);
    }
    // Drop trailing empty rows and columns.
    while rows
        .last()
        .is_some_and(|r| r.iter().all(|c| c.trim().is_empty()))
    {
        rows.pop();
    }
    let width = rows
        .iter()
        .map(|r| {
            r.iter()
                .rposition(|c| !c.trim().is_empty())
                .map_or(0, |p| p + 1)
        })
        .max()
        .unwrap_or(0);
    for r in &mut rows {
        r.truncate(width);
    }
    (rows, truncated)
}

pub fn convert(bytes: Vec<u8>) -> Result<String, Failure> {
    let mut pkg = Package::open(bytes)?;
    let wb = pkg
        .xml("xl/workbook.xml")?
        .ok_or_else(|| Failure::corrupt("it has no workbook (xl/workbook.xml)"))?;
    let rels = pkg.rels("xl/workbook.xml")?;
    let strings = shared_strings(&mut pkg)?;
    let mut out = String::new();
    let sheets = wb
        .child("sheets")
        .map(|s| {
            s.elements()
                .filter(|e| e.name == "sheet")
                .cloned()
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    for s in sheets {
        let name = s.attr("name").unwrap_or("Sheet").to_string();
        let Some(path) = s
            .attrs
            .iter()
            .find(|(k, _)| k.ends_with(":id"))
            .map(|(_, v)| v.as_str())
            .and_then(|id| rels.get(id))
            .cloned()
        else {
            continue;
        };
        let Some(sheet) = pkg.xml(&path)? else {
            continue;
        };
        out.push_str(&format!("## {name}\n\n"));
        let (rows, truncated) = sheet_rows(&sheet, &strings);
        if rows.is_empty() {
            out.push_str("*(empty sheet)*\n\n");
            continue;
        }
        out.push_str(&md::table(&rows));
        if truncated {
            out.push_str(&format!(
                "\n*Only the first {MAX_ROWS} rows and {MAX_COLS} columns are shown.*\n"
            ));
        }
        out.push('\n');
    }
    if out.is_empty() {
        return Err(Failure::corrupt("it has no sheets"));
    }
    Ok(md::tidy(&out))
}

#[cfg(test)]
mod tests {
    #[test]
    fn column_letters() {
        assert_eq!(super::column("A1"), Some(0));
        assert_eq!(super::column("Z9"), Some(25));
        assert_eq!(super::column("AA3"), Some(26));
        assert_eq!(super::column("BC12"), Some(54));
        assert_eq!(super::column("12"), None);
    }
}

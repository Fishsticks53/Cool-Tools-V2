//! Word (.docx): headings, paragraphs with bold and italic, lists, links,
//! tables, and images by reference.

use crate::Failure;
use crate::md;
use crate::ooxml::Package;
use crate::xml::{Element, Node};
use std::collections::HashMap;

struct Ctx {
    rels: HashMap<String, String>,
    /// numId -> (ilvl -> ordered?)
    numbering: HashMap<String, HashMap<String, bool>>,
    /// styleId -> heading level
    heading_styles: HashMap<String, usize>,
}

fn heading_level(style_id: &str, name: &str) -> Option<usize> {
    let n = name.to_lowercase().replace(' ', "");
    let id = style_id.to_lowercase();
    if n == "title" || id == "title" {
        return Some(1);
    }
    for s in [&n, &id] {
        if let Some(rest) = s.strip_prefix("heading")
            && let Ok(level) = rest.parse::<usize>()
            && (1..=6).contains(&level)
        {
            return Some(level);
        }
    }
    None
}

fn run_text(r: &Element, ctx: &Ctx) -> String {
    let mut s = String::new();
    for c in r.elements() {
        match c.name.as_str() {
            "t" => s.push_str(&c.text()),
            "tab" => s.push('\t'),
            "br" | "cr" => s.push_str("  \n"),
            "drawing" | "pict" => {
                for blip in c.descendants("blip") {
                    if let Some(target) = blip.attr("embed").and_then(|id| ctx.rels.get(id)) {
                        let file = target.rsplit('/').next().unwrap_or(target);
                        s.push_str(&format!("![{file}]({target})"));
                    }
                }
            }
            _ => {}
        }
    }
    let props = r.child("rPr");
    let on = |name: &str| {
        props
            .and_then(|p| p.child(name))
            .is_some_and(|b| !matches!(b.attr("val"), Some("0") | Some("false")))
    };
    if s.trim().is_empty() || s.contains("![") {
        return s;
    }
    let (lead, core, trail) = split_ws(&s);
    match (on("b"), on("i")) {
        (true, true) => format!("{lead}***{core}***{trail}"),
        (true, false) => format!("{lead}**{core}**{trail}"),
        (false, true) => format!("{lead}*{core}*{trail}"),
        _ => s,
    }
}

/// Markdown emphasis can't start or end with a space.
fn split_ws(s: &str) -> (&str, &str, &str) {
    let start = s.len() - s.trim_start().len();
    let end = s.trim_end().len();
    (&s[..start], &s[start..end], &s[end..])
}

fn paragraph_text(p: &Element, ctx: &Ctx) -> String {
    let mut s = String::new();
    for c in p.elements() {
        match c.name.as_str() {
            "r" => s.push_str(&run_text(c, ctx)),
            "hyperlink" => {
                let text: String = c
                    .elements()
                    .filter(|e| e.name == "r")
                    .map(|r| run_text(r, ctx))
                    .collect();
                match c.attr("id").and_then(|id| ctx.rels.get(id)) {
                    Some(url) if !text.trim().is_empty() => {
                        s.push_str(&format!("[{}]({url})", text.trim()))
                    }
                    _ => s.push_str(&text),
                }
            }
            "ins" | "smartTag" | "sdt" | "sdtContent" | "fldSimple" => {
                s.push_str(&paragraph_text(c, ctx))
            }
            _ => {}
        }
    }
    s
}

fn paragraph(p: &Element, ctx: &Ctx) -> String {
    let text = paragraph_text(p, ctx);
    let props = p.child("pPr");
    let style = props
        .and_then(|pp| pp.child("pStyle"))
        .and_then(|s| s.attr("val"))
        .unwrap_or("");
    if let Some(level) = ctx
        .heading_styles
        .get(style)
        .copied()
        .or_else(|| heading_level(style, ""))
    {
        let t = text.replace("  \n", " ");
        let t = t.trim().trim_matches('*');
        return if t.is_empty() {
            String::new()
        } else {
            format!("{} {}\n\n", "#".repeat(level), t)
        };
    }
    if let Some(num) = props.and_then(|pp| pp.child("numPr")) {
        let level = num
            .child("ilvl")
            .and_then(|l| l.attr("val"))
            .unwrap_or("0")
            .to_string();
        let id = num.child("numId").and_then(|n| n.attr("val")).unwrap_or("");
        let ordered = ctx
            .numbering
            .get(id)
            .and_then(|m| m.get(&level))
            .copied()
            .unwrap_or(false);
        let indent = "  ".repeat(level.parse::<usize>().unwrap_or(0).min(8));
        let bullet = if ordered { "1." } else { "-" };
        return format!("{indent}{bullet} {}\n", text.trim());
    }
    if text.trim().is_empty() {
        return "\n".into();
    }
    format!("{}\n\n", text.trim_end())
}

fn table(t: &Element, ctx: &Ctx) -> String {
    let rows: Vec<Vec<String>> = t
        .elements()
        .filter(|e| e.name == "tr")
        .map(|tr| {
            tr.elements()
                .filter(|e| e.name == "tc")
                .map(|tc| {
                    tc.elements()
                        .filter(|e| e.name == "p")
                        .map(|p| paragraph_text(p, ctx).trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .collect()
        })
        .collect();
    format!("{}\n", md::table(&rows))
}

fn body(el: &Element, ctx: &Ctx, out: &mut String) {
    for n in &el.children {
        let Node::El(c) = n else { continue };
        let piece = match c.name.as_str() {
            "p" => paragraph(c, ctx),
            "tbl" => table(c, ctx),
            "sdt" | "sdtContent" | "customXml" => {
                body(c, ctx, out);
                continue;
            }
            _ => continue,
        };
        // A blank line ends a list before anything that isn't a list item.
        let is_item = piece.trim_start().starts_with("- ") || piece.trim_start().starts_with("1. ");
        let in_list = out.lines().last().is_some_and(|l| {
            let l = l.trim_start();
            l.starts_with("- ") || l.starts_with("1. ")
        });
        if in_list && !is_item && !piece.trim().is_empty() {
            out.push('\n');
        }
        out.push_str(&piece);
    }
}

pub fn convert(bytes: Vec<u8>) -> Result<String, Failure> {
    let mut pkg = Package::open(bytes)?;
    let doc = pkg
        .xml("word/document.xml")?
        .ok_or_else(|| Failure::corrupt("it has no document body (word/document.xml)"))?;
    let rels = pkg.rels("word/document.xml")?;

    let mut numbering: HashMap<String, HashMap<String, bool>> = HashMap::new();
    if let Some(n) = pkg.xml("word/numbering.xml")? {
        let mut abstract_fmt: HashMap<String, HashMap<String, bool>> = HashMap::new();
        for a in n.elements().filter(|e| e.name == "abstractNum") {
            let id = a.attr("abstractNumId").unwrap_or("").to_string();
            let levels = a
                .elements()
                .filter(|e| e.name == "lvl")
                .map(|l| {
                    let fmt = l.child("numFmt").and_then(|f| f.attr("val")).unwrap_or("");
                    (
                        l.attr("ilvl").unwrap_or("0").to_string(),
                        !matches!(fmt, "bullet" | "none" | ""),
                    )
                })
                .collect();
            abstract_fmt.insert(id, levels);
        }
        for num in n.elements().filter(|e| e.name == "num") {
            let id = num.attr("numId").unwrap_or("").to_string();
            if let Some(levels) = num
                .child("abstractNumId")
                .and_then(|a| a.attr("val"))
                .and_then(|a| abstract_fmt.get(a))
            {
                numbering.insert(id, levels.clone());
            }
        }
    }
    let mut heading_styles = HashMap::new();
    if let Some(st) = pkg.xml("word/styles.xml")? {
        for s in st.elements().filter(|e| e.name == "style") {
            let id = s.attr("styleId").unwrap_or("");
            let name = s.child("name").and_then(|n| n.attr("val")).unwrap_or("");
            if let Some(level) = heading_level(id, name) {
                heading_styles.insert(id.to_string(), level);
            }
        }
    }
    let ctx = Ctx {
        rels,
        numbering,
        heading_styles,
    };
    let mut out = String::new();
    if let Some(b) = doc.child("body") {
        body(b, &ctx, &mut out);
    }
    Ok(md::tidy(&out))
}

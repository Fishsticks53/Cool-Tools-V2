//! PowerPoint (.pptx): one section per slide with its title, text, tables
//! and speaker notes, in presentation order.

use crate::Failure;
use crate::md;
use crate::ooxml::Package;
use crate::xml::Element;

fn paragraphs(el: &Element) -> Vec<String> {
    el.descendants("p")
        .into_iter()
        .filter(|p| p.child("r").is_some() || p.child("fld").is_some() || p.child("br").is_some())
        .map(|p| {
            p.elements()
                .map(|c| match c.name.as_str() {
                    "r" | "fld" => c.child("t").map(Element::text).unwrap_or_default(),
                    "br" => " ".into(),
                    _ => String::new(),
                })
                .collect::<String>()
        })
        .filter(|t| !t.trim().is_empty())
        .collect()
}

fn is_title(sp: &Element) -> bool {
    sp.descendants("ph")
        .first()
        .and_then(|ph| ph.attr("type"))
        .is_some_and(|t| t == "title" || t == "ctrTitle")
}

fn table(graphic: &Element) -> Option<String> {
    let tbl = graphic.descendants("tbl").into_iter().next()?;
    let rows: Vec<Vec<String>> = tbl
        .elements()
        .filter(|e| e.name == "tr")
        .map(|tr| {
            tr.elements()
                .filter(|e| e.name == "tc")
                .map(|tc| paragraphs(tc).join(" "))
                .collect()
        })
        .collect();
    Some(md::table(&rows))
}

pub fn convert(bytes: Vec<u8>) -> Result<String, Failure> {
    let mut pkg = Package::open(bytes)?;
    let pres = pkg
        .xml("ppt/presentation.xml")?
        .ok_or_else(|| Failure::corrupt("it has no presentation (ppt/presentation.xml)"))?;
    let rels = pkg.rels("ppt/presentation.xml")?;
    let rel_ids: Vec<String> = pres
        .child("sldIdLst")
        .map(|l| {
            l.elements()
                .filter(|e| e.name == "sldId")
                // The relationship id is the prefixed one (r:id); the plain
                // `id` is the slide number.
                .filter_map(|e| {
                    e.attrs
                        .iter()
                        .find(|(k, _)| k.ends_with(":id"))
                        .map(|(_, v)| v.clone())
                })
                .collect()
        })
        .unwrap_or_default();
    let mut out = String::new();
    for (n, rid) in rel_ids.iter().enumerate() {
        let Some(path) = rels.get(rid).cloned() else {
            continue;
        };
        let Some(slide) = pkg.xml(&path)? else {
            continue;
        };
        let mut title = String::new();
        let mut body: Vec<String> = Vec::new();
        for sp in slide.descendants("sp") {
            let paras = paragraphs(sp);
            if is_title(sp) && title.is_empty() {
                title = paras.join(" ");
            } else {
                body.extend(paras.into_iter().map(|p| format!("- {}", p.trim())));
            }
        }
        for g in slide.descendants("graphicFrame") {
            if let Some(t) = table(g) {
                body.push(format!("\n{t}"));
            }
        }
        out.push_str(&format!("<!-- Slide {} -->\n", n + 1));
        if title.trim().is_empty() {
            out.push_str(&format!("## Slide {}\n\n", n + 1));
        } else {
            out.push_str(&format!("## {}\n\n", title.trim()));
        }
        if !body.is_empty() {
            out.push_str(&body.join("\n"));
            out.push_str("\n\n");
        }
        let slide_rels = pkg.rels(&path)?;
        if let Some(notes_path) = slide_rels
            .values()
            .find(|p| p.contains("notesSlides/"))
            .cloned()
            && let Some(notes) = pkg.xml(&notes_path)?
        {
            let text: Vec<String> = notes
                .descendants("sp")
                .into_iter()
                .filter(|sp| {
                    sp.descendants("ph")
                        .first()
                        .and_then(|ph| ph.attr("type"))
                        .is_some_and(|t| t == "body")
                })
                .flat_map(paragraphs)
                .collect();
            if !text.is_empty() {
                out.push_str("### Notes\n\n");
                out.push_str(&text.join("\n\n"));
                out.push_str("\n\n");
            }
        }
    }
    if out.is_empty() {
        return Err(Failure::corrupt("it has no slides"));
    }
    Ok(md::tidy(&out))
}

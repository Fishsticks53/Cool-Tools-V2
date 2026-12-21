//! Converter tests on small documents built in memory.

use super::*;
use std::io::Write;

fn package(parts: &[(&str, &str)]) -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut z = zip::ZipWriter::new(&mut buf);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, body) in parts {
            z.start_file(*name, opts).unwrap();
            z.write_all(body.as_bytes()).unwrap();
        }
        z.finish().unwrap();
    }
    buf.into_inner()
}

const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#;

#[test]
fn word_document() {
    let doc = format!(
        r#"<w:document {W}><w:body>
<w:p><w:pPr><w:pStyle w:val="Title"/></w:pPr><w:r><w:t>Quarterly report</w:t></w:r></w:p>
<w:p><w:pPr><w:pStyle w:val="Heading2"/></w:pPr><w:r><w:t>Summary</w:t></w:r></w:p>
<w:p><w:r><w:t xml:space="preserve">Sales were </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>up 12%</w:t></w:r><w:r><w:t xml:space="preserve"> this quarter, see </w:t></w:r><w:hyperlink r:id="rId5"><w:r><w:t>the dashboard</w:t></w:r></w:hyperlink><w:r><w:t>.</w:t></w:r></w:p>
<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>First point</w:t></w:r></w:p>
<w:p><w:pPr><w:numPr><w:ilvl w:val="1"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>Detail</w:t></w:r></w:p>
<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="2"/></w:numPr></w:pPr><w:r><w:t>Step one</w:t></w:r></w:p>
<w:p><w:r><w:t>After the list.</w:t></w:r></w:p>
<w:tbl><w:tr><w:tc><w:p><w:r><w:t>Region</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Total</w:t></w:r></w:p></w:tc></w:tr>
<w:tr><w:tc><w:p><w:r><w:t>North</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>1,200</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
<w:p><w:r><w:drawing><a:blip xmlns:a="x" r:embed="rId9"/></w:drawing></w:r></w:p>
</w:body></w:document>"#
    );
    let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId5" Type="hyperlink" Target="https://example.com/dash" TargetMode="External"/>
<Relationship Id="rId9" Type="image" Target="media/chart.png"/></Relationships>"#;
    let numbering = format!(
        r#"<w:numbering {W}><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/></w:lvl><w:lvl w:ilvl="1"><w:numFmt w:val="bullet"/></w:lvl></w:abstractNum>
<w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:numFmt w:val="decimal"/></w:lvl></w:abstractNum>
<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num><w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num></w:numbering>"#
    );
    let bytes = package(&[
        ("word/document.xml", &doc),
        ("word/_rels/document.xml.rels", rels),
        ("word/numbering.xml", &numbering),
    ]);
    let md = convert_bytes(bytes, "docx").unwrap().markdown;
    assert_eq!(
        md,
        "# Quarterly report\n\n## Summary\n\nSales were **up 12%** this quarter, see [the dashboard](https://example.com/dash).\n\n- First point\n  - Detail\n1. Step one\n\nAfter the list.\n\n| Region | Total |\n| --- | --- |\n| North | 1,200 |\n\n![chart.png](word/media/chart.png)\n"
    );
}

#[test]
fn excel_workbook() {
    let wb = r#"<workbook xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Sales" sheetId="1" r:id="rId1"/><sheet name="Empty" sheetId="2" r:id="rId2"/></sheets></workbook>"#;
    let rels = r#"<Relationships><Relationship Id="rId1" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Target="/xl/worksheets/sheet2.xml"/></Relationships>"#;
    let ss = r#"<sst><si><t>Item</t></si><si><t>Price</t></si><si><r><t>Tea</t></r><r><t> | green</t></r></si></sst>"#;
    let s1 = r#"<worksheet><sheetData>
<row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1" t="s"><v>1</v></c><c r="C1" t="inlineStr"><is><t>Paid</t></is></c></row>
<row r="2"><c r="A2" t="s"><v>2</v></c><c r="B2"><v>3.5</v></c><c r="C2" t="b"><v>1</v></c></row>
<row r="3"><c r="B3"><f>B2*2</f><v>7</v></c></row>
<row r="4"></row></sheetData></worksheet>"#;
    let s2 = r#"<worksheet><sheetData/></worksheet>"#;
    let bytes = package(&[
        ("xl/workbook.xml", wb),
        ("xl/_rels/workbook.xml.rels", rels),
        ("xl/sharedStrings.xml", ss),
        ("xl/worksheets/sheet1.xml", s1),
        ("xl/worksheets/sheet2.xml", s2),
    ]);
    let md = convert_bytes(bytes, "xlsx").unwrap().markdown;
    assert_eq!(
        md,
        "## Sales\n\n| Item | Price | Paid |\n| --- | --- | --- |\n| Tea \\| green | 3.5 | TRUE |\n|  | 7 |  |\n\n## Empty\n\n*(empty sheet)*\n"
    );
}

#[test]
fn powerpoint_deck() {
    let pres = r#"<p:presentation xmlns:p="x" xmlns:r="y"><p:sldIdLst><p:sldId id="257" r:id="rId3"/><p:sldId id="256" r:id="rId2"/></p:sldIdLst></p:presentation>"#;
    let rels = r#"<Relationships><Relationship Id="rId2" Target="slides/slide1.xml"/><Relationship Id="rId3" Target="slides/slide2.xml"/></Relationships>"#;
    let slide = |title: &str, body: &str| {
        format!(
            r#"<p:sld xmlns:p="x" xmlns:a="z"><p:cSld><p:spTree>
<p:sp><p:nvSpPr><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>{title}</a:t></a:r></a:p></p:txBody></p:sp>
<p:sp><p:txBody><a:p><a:r><a:t>{body}</a:t></a:r></a:p><a:p><a:endParaRPr/></a:p></p:txBody></p:sp>
</p:spTree></p:cSld></p:sld>"#
        )
    };
    let s2 = slide("Welcome", "Agenda for today");
    let s1 = slide("Results", "Up and to the right");
    let s2_rels = r#"<Relationships><Relationship Id="rId1" Target="../notesSlides/notesSlide1.xml"/></Relationships>"#;
    let notes = r#"<p:notes xmlns:p="x" xmlns:a="z"><p:cSld><p:spTree><p:sp><p:nvSpPr><p:nvPr><p:ph type="body"/></p:nvPr></p:nvSpPr><p:txBody><a:p><a:r><a:t>Say hello first.</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:notes>"#;
    let bytes = package(&[
        ("ppt/presentation.xml", pres),
        ("ppt/_rels/presentation.xml.rels", rels),
        ("ppt/slides/slide1.xml", &s1),
        ("ppt/slides/slide2.xml", &s2),
        ("ppt/slides/_rels/slide2.xml.rels", s2_rels),
        ("ppt/notesSlides/notesSlide1.xml", notes),
    ]);
    let md = convert_bytes(bytes, "pptx").unwrap().markdown;
    assert_eq!(
        md,
        "<!-- Slide 1 -->\n## Welcome\n\n- Agenda for today\n\n### Notes\n\nSay hello first.\n\n<!-- Slide 2 -->\n## Results\n\n- Up and to the right\n"
    );
}

/// A one-page PDF with a text layer, written by hand with a correct xref.
fn tiny_pdf(text: &str) -> Vec<u8> {
    let stream = format!("BT /F1 18 Tf 72 720 Td ({text}) Tj ET");
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>".to_string(),
        format!("<< /Length {} >>\nstream\n{stream}\nendstream", stream.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_string(),
    ];
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
    );
    for off in offsets {
        out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    out
}

#[test]
fn pdf_text_layer() {
    let md = convert_bytes(tiny_pdf("Hello from a PDF"), "pdf")
        .unwrap()
        .markdown;
    assert!(md.contains("Hello from a PDF"), "{md}");
    let bad = convert_bytes(b"%PDF-1.4 not really".to_vec(), "pdf").unwrap_err();
    assert_eq!(bad.kind, FailureKind::Corrupt);
}

#[test]
fn failures_are_typed() {
    let e = convert_bytes(Vec::new(), "png").unwrap_err();
    assert_eq!(e.kind, FailureKind::Unsupported);
    assert!(e.reason.contains("Images"));
    let e = convert_bytes(Vec::new(), "doc").unwrap_err();
    assert!(e.reason.contains(".docx"));
    let e = convert_bytes(b"not a zip".to_vec(), "docx").unwrap_err();
    assert_eq!(e.kind, FailureKind::Corrupt);
    let e = convert_bytes(package(&[("other.xml", "<a/>")]), "xlsx").unwrap_err();
    assert!(e.reason.contains("workbook"));
}

#[test]
fn html_gets_its_title_as_heading() {
    let md = convert_bytes(
        b"<html><head><title>Notes</title></head><body><p>Hi</p></body></html>".to_vec(),
        "html",
    )
    .unwrap()
    .markdown;
    assert_eq!(md, "# Notes\n\nHi\n");
}

#[test]
fn convert_file_reads_from_disk() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("data.csv");
    std::fs::write(&p, "a,b\n1,2\n").unwrap();
    let c = convert_file(&p).unwrap();
    assert_eq!(c.format, "CSV");
    assert!(c.markdown.contains("| 1 | 2 |"));
    assert!(convert_file(&t.path().join("missing.txt")).is_err());
    assert!(is_supported(Path::new("x.DOCX")));
    assert!(!is_supported(Path::new("x.exe")));
}

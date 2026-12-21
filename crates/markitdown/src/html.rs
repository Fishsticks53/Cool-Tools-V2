//! HTML to Markdown: headings, paragraphs, emphasis, links, images, lists,
//! code blocks, block quotes and tables. Scripts, styles and the page head
//! are dropped. A forgiving tokenizer, not a full HTML5 parser.

use crate::md;

#[derive(Debug, PartialEq)]
enum Tok {
    Open(String, Vec<(String, String)>, bool),
    Close(String),
    Text(String),
}

fn entity(name: &str) -> Option<String> {
    if let Some(num) = name.strip_prefix('#') {
        let n = if let Some(h) = num.strip_prefix(['x', 'X']) {
            u32::from_str_radix(h, 16).ok()?
        } else {
            num.parse().ok()?
        };
        return char::from_u32(n).map(|c| c.to_string());
    }
    Some(
        match name {
            "amp" => "&",
            "lt" => "<",
            "gt" => ">",
            "quot" => "\"",
            "apos" | "#39" => "'",
            "nbsp" => " ",
            "ndash" => "–",
            "mdash" => "—",
            "hellip" => "…",
            "copy" => "©",
            "reg" => "®",
            "trade" => "™",
            "lsquo" => "‘",
            "rsquo" => "’",
            "ldquo" => "“",
            "rdquo" => "”",
            "bull" => "•",
            "middot" => "·",
            "times" => "×",
            "euro" => "€",
            "pound" => "£",
            _ => return None,
        }
        .to_string(),
    )
}

pub fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find(';').filter(|&j| j <= 10) {
            Some(j) => match entity(&after[..j]) {
                Some(rep) => {
                    out.push_str(&rep);
                    rest = &after[j + 1..];
                }
                None => {
                    out.push('&');
                    rest = after;
                }
            },
            None => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn tokenize(html: &str) -> Vec<Tok> {
    let mut toks = Vec::new();
    let b = html.as_bytes();
    let mut i = 0;
    let mut text_start = 0;
    let flush = |toks: &mut Vec<Tok>, from: usize, to: usize| {
        if to > from {
            toks.push(Tok::Text(decode_entities(&html[from..to])));
        }
    };
    while i < b.len() {
        if b[i] != b'<' {
            i += 1;
            continue;
        }
        let rest = &html[i..];
        if rest.starts_with("<!--") {
            flush(&mut toks, text_start, i);
            i += rest.find("-->").map_or(rest.len(), |e| e + 3);
            text_start = i;
            continue;
        }
        if rest.starts_with("<!") || rest.starts_with("<?") {
            flush(&mut toks, text_start, i);
            i += rest.find('>').map_or(rest.len(), |e| e + 1);
            text_start = i;
            continue;
        }
        let closing = rest.starts_with("</");
        let name_start = i + if closing { 2 } else { 1 };
        let name_end = html[name_start..]
            .find(|c: char| !c.is_ascii_alphanumeric())
            .map_or(html.len(), |e| name_start + e);
        if name_end == name_start {
            i += 1;
            continue;
        }
        flush(&mut toks, text_start, i);
        let name = html[name_start..name_end].to_ascii_lowercase();
        // Find the end of the tag, honouring quoted attribute values.
        let mut j = name_end;
        let mut quote: Option<u8> = None;
        while j < b.len() {
            match (quote, b[j]) {
                (None, b'"') | (None, b'\'') => quote = Some(b[j]),
                (Some(q), c) if c == q => quote = None,
                (None, b'>') => break,
                _ => {}
            }
            j += 1;
        }
        let inner = &html[name_end..j.min(html.len())];
        i = (j + 1).min(b.len());
        text_start = i;
        if closing {
            toks.push(Tok::Close(name));
            continue;
        }
        let self_closing = inner.trim_end().ends_with('/');
        toks.push(Tok::Open(name.clone(), attrs(inner), self_closing));
        // Raw text elements: skip to their end tag.
        if matches!(name.as_str(), "script" | "style" | "textarea" | "noscript") {
            let end_tag = format!("</{name}");
            let lower = html[i..].to_ascii_lowercase();
            let end = lower.find(&end_tag).map_or(html.len(), |e| i + e);
            if name == "textarea" {
                flush(&mut toks, i, end);
            }
            i = end;
            text_start = i;
        }
    }
    flush(&mut toks, text_start, b.len());
    toks
}

fn attrs(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = s.trim().trim_end_matches('/');
    while !rest.is_empty() {
        rest = rest.trim_start();
        let key_end = rest
            .find(|c: char| c == '=' || c.is_whitespace())
            .unwrap_or(rest.len());
        let key = rest[..key_end].to_ascii_lowercase();
        rest = rest[key_end..].trim_start();
        let mut value = String::new();
        if let Some(r) = rest.strip_prefix('=') {
            let r = r.trim_start();
            if let Some(q) = r.chars().next().filter(|c| *c == '"' || *c == '\'') {
                let end = r[1..].find(q).map_or(r.len(), |e| e + 1);
                value = r[1..end].to_string();
                rest = r.get(end + 1..).unwrap_or("");
            } else {
                let end = r.find(char::is_whitespace).unwrap_or(r.len());
                value = r[..end].to_string();
                rest = &r[end..];
            }
        }
        if key.is_empty() {
            break;
        }
        out.push((key, decode_entities(&value)));
    }
    out
}

fn attr<'a>(a: &'a [(String, String)], k: &str) -> Option<&'a str> {
    a.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str())
}

fn safe_url(u: &str) -> bool {
    let l = u.trim().to_ascii_lowercase();
    !(l.is_empty()
        || l.starts_with("javascript:")
        || l.starts_with("data:")
        || l.starts_with("vbscript:"))
}

struct Table {
    rows: Vec<Vec<String>>,
    cell: Option<String>,
}

struct Writer {
    out: String,
    lists: Vec<bool>,
    pre: usize,
    links: Vec<Option<String>>,
    tables: Vec<Table>,
    quote: usize,
    skip: usize,
}

impl Writer {
    fn target(&mut self) -> &mut String {
        if let Some(t) = self.tables.last_mut()
            && let Some(c) = t.cell.as_mut()
        {
            return c;
        }
        &mut self.out
    }

    fn text(&mut self, t: &str) {
        if self.skip > 0 {
            return;
        }
        if self.pre > 0 {
            self.target().push_str(t);
            return;
        }
        let mut collapsed = String::new();
        let mut space = false;
        for c in t.chars() {
            if c.is_whitespace() {
                space = true;
            } else {
                if space {
                    collapsed.push(' ');
                }
                space = false;
                collapsed.push(c);
            }
        }
        if space {
            collapsed.push(' ');
        }
        let target = self.target();
        if target.is_empty() || target.ends_with('\n') || target.ends_with(' ') {
            collapsed = collapsed.trim_start().to_string();
        }
        target.push_str(&collapsed);
    }

    fn block(&mut self) {
        if self.tables.last().is_some_and(|t| t.cell.is_some()) {
            self.target().push(' ');
            return;
        }
        let prefix = "> ".repeat(self.quote);
        let o = &mut self.out;
        while o.ends_with(' ') {
            o.pop();
        }
        if !o.is_empty() && !o.ends_with("\n\n") {
            o.push_str(if o.ends_with('\n') { "\n" } else { "\n\n" });
        }
        o.push_str(&prefix);
    }

    fn line(&mut self) {
        let o = &mut self.out;
        while o.ends_with(' ') {
            o.pop();
        }
        if !o.is_empty() && !o.ends_with('\n') {
            o.push('\n');
        }
    }
}

/// Converts HTML; returns the Markdown and the page title, if any.
pub fn convert(html: &str) -> (String, Option<String>) {
    let mut w = Writer {
        out: String::new(),
        lists: Vec::new(),
        pre: 0,
        links: Vec::new(),
        tables: Vec::new(),
        quote: 0,
        skip: 0,
    };
    let mut title: Option<String> = None;
    let mut in_title = false;
    for tok in tokenize(html) {
        match tok {
            Tok::Text(t) => {
                if in_title {
                    title.get_or_insert_with(String::new).push_str(&t);
                } else {
                    w.text(&t);
                }
            }
            Tok::Open(name, a, self_closing) => match name.as_str() {
                "title" => in_title = !self_closing,
                "head" | "script" | "style" | "noscript" | "template" | "svg" if !self_closing => {
                    w.skip += 1
                }
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                    w.block();
                    let level = name[1..].parse::<usize>().unwrap_or(1);
                    w.out.push_str(&"#".repeat(level));
                    w.out.push(' ');
                }
                "p" | "div" | "section" | "article" | "header" | "footer" | "main" | "nav"
                | "aside" | "figure" | "figcaption" | "address" | "dl" | "dt" | "dd" => w.block(),
                "blockquote" => {
                    w.quote += 1;
                    w.block();
                }
                "br" => {
                    let prefix = "> ".repeat(w.quote);
                    let t = w.target();
                    t.push_str("  \n");
                    t.push_str(&prefix);
                }
                "hr" => {
                    w.block();
                    w.out.push_str("---");
                    w.block();
                }
                "ul" | "ol" => {
                    if w.lists.is_empty() {
                        w.block();
                    }
                    w.lists.push(name == "ol");
                }
                "li" => {
                    w.line();
                    let depth = w.lists.len().saturating_sub(1);
                    let ordered = w.lists.last().copied().unwrap_or(false);
                    w.out.push_str(&"  ".repeat(depth));
                    w.out.push_str(if ordered { "1. " } else { "- " });
                }
                "strong" | "b" => w.target().push_str("**"),
                "em" | "i" => w.target().push('*'),
                "code" if w.pre == 0 => w.target().push('`'),
                "pre" => {
                    w.block();
                    w.out.push_str("```\n");
                    w.pre += 1;
                }
                "a" => {
                    let href = attr(&a, "href").filter(|h| safe_url(h)).map(str::to_string);
                    if href.is_some() {
                        w.target().push('[');
                    }
                    w.links.push(href);
                }
                "img" => {
                    if let Some(src) = attr(&a, "src").filter(|s| safe_url(s)) {
                        let alt = attr(&a, "alt").unwrap_or("").replace(['[', ']'], "");
                        let s = format!("![{alt}]({src})");
                        w.target().push_str(&s);
                    }
                }
                "table" => {
                    w.block();
                    w.tables.push(Table {
                        rows: Vec::new(),
                        cell: None,
                    });
                }
                "tr" => {
                    if let Some(t) = w.tables.last_mut() {
                        t.rows.push(Vec::new());
                    }
                }
                "td" | "th" => {
                    if let Some(t) = w.tables.last_mut() {
                        if t.rows.is_empty() {
                            t.rows.push(Vec::new());
                        }
                        t.cell = Some(String::new());
                    }
                }
                _ => {}
            },
            Tok::Close(name) => match name.as_str() {
                "title" => in_title = false,
                "head" | "script" | "style" | "noscript" | "template" | "svg" => {
                    w.skip = w.skip.saturating_sub(1)
                }
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "p" | "div" | "section" | "article"
                | "header" | "footer" | "main" | "nav" | "aside" | "figure" | "figcaption"
                | "address" | "dl" | "dt" | "dd" => w.block(),
                "blockquote" => {
                    w.quote = w.quote.saturating_sub(1);
                    w.block();
                }
                "ul" | "ol" => {
                    w.lists.pop();
                    if w.lists.is_empty() {
                        w.block();
                    }
                }
                "strong" | "b" => w.target().push_str("**"),
                "em" | "i" => w.target().push('*'),
                "code" if w.pre == 0 => w.target().push('`'),
                "pre" => {
                    w.pre = w.pre.saturating_sub(1);
                    w.line();
                    w.out.push_str("```");
                    w.block();
                }
                "a" => {
                    if let Some(Some(href)) = w.links.pop() {
                        let s = format!("]({href})");
                        w.target().push_str(&s);
                    }
                }
                "td" | "th" => {
                    if let Some(t) = w.tables.last_mut()
                        && let Some(c) = t.cell.take()
                        && let Some(row) = t.rows.last_mut()
                    {
                        row.push(c.trim().to_string());
                    }
                }
                "table" => {
                    if let Some(t) = w.tables.pop() {
                        let rows: Vec<Vec<String>> =
                            t.rows.into_iter().filter(|r| !r.is_empty()).collect();
                        let rendered = md::table(&rows);
                        if w.tables.last().is_some_and(|p| p.cell.is_some()) {
                            // A table inside a cell: flatten to text.
                            let flat = rows
                                .iter()
                                .map(|r| r.join(" "))
                                .collect::<Vec<_>>()
                                .join(" ");
                            w.target().push_str(&flat);
                        } else {
                            w.out.push_str(&rendered);
                            w.block();
                        }
                    }
                }
                _ => {}
            },
        }
    }
    let title = title
        .map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|t| !t.is_empty());
    (md::tidy(&w.out), title)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_common_markup() {
        let html = r#"<!doctype html><html><head><title> My  Page </title><style>p{}</style></head>
<body><h1>Hello &amp; welcome</h1><p>Some <b>bold</b> and <em>soft</em> text with
a <a href="https://example.com">link</a>.<br>Next line.</p>
<script>alert("x")</script>
<ul><li>One</li><li>Two<ol><li>Nested</li></ol></li></ul>
<pre><code>let x = 1;
  indented</code></pre>
<table><tr><th>Name</th><th>Age</th></tr><tr><td>Ana</td><td>3|4</td></tr></table>
<p><img src="pic.png" alt="A [pic]"> <a href="javascript:evil()">bad</a></p>
<blockquote>Quoted</blockquote></body></html>"#;
        let (md, title) = convert(html);
        assert_eq!(title.as_deref(), Some("My Page"));
        assert!(md.starts_with("# Hello & welcome\n\n"), "{md}");
        assert!(
            md.contains(
                "Some **bold** and *soft* text with a [link](https://example.com).  \nNext line."
            ),
            "{md}"
        );
        assert!(!md.contains("alert"));
        assert!(md.contains("- One\n- Two\n  1. Nested"), "{md}");
        assert!(md.contains("```\nlet x = 1;\n  indented\n```"), "{md}");
        assert!(
            md.contains("| Name | Age |\n| --- | --- |\n| Ana | 3\\|4 |"),
            "{md}"
        );
        assert!(md.contains("![A pic](pic.png) bad"), "{md}");
        assert!(md.contains("> Quoted"), "{md}");
        assert!(!md.contains("javascript"));
    }

    #[test]
    fn entities() {
        assert_eq!(
            decode_entities("a &lt;b&gt; &#65;&#x42; &unknown; &"),
            "a <b> AB &unknown; &"
        );
    }
}

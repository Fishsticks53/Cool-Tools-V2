//! A small element tree on top of quick-xml, for Office document parts.
//! Names are local (namespace prefixes dropped); entities are resolved.

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    El(Element),
    Text(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Element {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<Node>,
}

impl Element {
    /// An attribute by local name (`id`), or by qualified name (`r:id`)
    /// when the name has a prefix.
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| {
                if name.contains(':') {
                    k == name
                } else {
                    local(k) == name
                }
            })
            .map(|(_, v)| v.as_str())
    }

    /// Direct child elements.
    pub fn elements(&self) -> impl Iterator<Item = &Element> {
        self.children.iter().filter_map(|n| match n {
            Node::El(e) => Some(e),
            Node::Text(_) => None,
        })
    }

    pub fn child(&self, name: &str) -> Option<&Element> {
        self.elements().find(|e| e.name == name)
    }

    /// All descendants with this name, in document order.
    pub fn descendants<'a>(&'a self, name: &'a str) -> Vec<&'a Element> {
        let mut out = Vec::new();
        fn walk<'a>(e: &'a Element, name: &str, out: &mut Vec<&'a Element>) {
            for c in e.elements() {
                if c.name == name {
                    out.push(c);
                }
                walk(c, name, out);
            }
        }
        walk(self, name, &mut out);
        out
    }

    /// All text inside, concatenated.
    pub fn text(&self) -> String {
        let mut s = String::new();
        fn walk(e: &Element, s: &mut String) {
            for c in &e.children {
                match c {
                    Node::Text(t) => s.push_str(t),
                    Node::El(e) => walk(e, s),
                }
            }
        }
        walk(self, &mut s);
        s
    }
}

fn local(name: &str) -> String {
    name.rsplit(':').next().unwrap_or(name).to_string()
}

fn element(e: &BytesStart) -> Element {
    let qn = e.name();
    let raw: &str = qn.as_ref();
    let attrs = e
        .attributes()
        .flatten()
        .map(|a| {
            let k: &str = a.key.as_ref();
            let v = a
                .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                .map(|c| c.into_owned())
                .unwrap_or_default();
            (k.to_string(), v)
        })
        .collect();
    Element {
        name: local(raw),
        attrs,
        children: Vec::new(),
    }
}

fn entity(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        _ => return None,
    })
}

/// Parses a whole document into its root element.
pub fn parse(text: &str) -> Result<Element, String> {
    let mut reader = Reader::from_str(text);
    let mut stack: Vec<Element> = vec![Element::default()];
    loop {
        let ev = reader
            .read_event()
            .map_err(|e| format!("not well-formed XML: {e}"))?;
        match ev {
            Event::Start(e) => {
                if stack.len() > 512 {
                    return Err("the XML nests too deeply".into());
                }
                stack.push(element(&e));
            }
            Event::Empty(e) => {
                let el = element(&e);
                if let Some(top) = stack.last_mut() {
                    top.children.push(Node::El(el));
                }
            }
            Event::End(_) => {
                let done = stack.pop().ok_or("unbalanced XML")?;
                let top = stack.last_mut().ok_or("unbalanced XML")?;
                top.children.push(Node::El(done));
            }
            Event::Text(t) => push_text(&mut stack, &t.xml10_content()),
            Event::CData(c) => push_text(&mut stack, &c.xml10_content()),
            Event::GeneralRef(r) => {
                let ch = match r.resolve_char_ref() {
                    Ok(Some(c)) => Some(c),
                    _ => entity(&r.xml10_content()),
                };
                if let Some(c) = ch {
                    push_text(&mut stack, c.encode_utf8(&mut [0u8; 4]));
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if stack.len() != 1 {
        return Err("the XML ended early".into());
    }
    let doc = stack.pop().unwrap_or_default();
    doc.elements()
        .next()
        .cloned()
        .ok_or_else(|| "the XML is empty".to_string())
}

fn push_text(stack: &mut [Element], t: &str) {
    if t.is_empty() {
        return;
    }
    if let Some(top) = stack.last_mut() {
        if let Some(Node::Text(prev)) = top.children.last_mut() {
            prev.push_str(t);
        } else {
            top.children.push(Node::Text(t.to_string()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_a_tree_with_entities() {
        let root = parse(r#"<?xml version="1.0"?><w:doc xmlns:w="x"><w:p w:id="1 &amp; 2"><w:t>A &amp; B&#x21;</w:t><w:br/></w:p></w:doc>"#).unwrap();
        assert_eq!(root.name, "doc");
        let p = root.child("p").unwrap();
        assert_eq!(p.attr("id"), Some("1 & 2"));
        assert_eq!(p.attr("w:id"), Some("1 & 2"));
        assert_eq!(p.attr("r:id"), None);
        assert_eq!(p.text(), "A & B!");
        assert_eq!(root.descendants("br").len(), 1);
        assert!(parse("<a><b></a>").is_err());
        assert!(parse("").is_err());
    }
}

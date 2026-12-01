//! Minimal XML tree for svn's `--xml` output.
//!
//! svn's documents are small and shallow, so building a tree and walking it
//! keeps each parser short and readable compared with event-driven parsing.

use quick_xml::XmlVersion;
use quick_xml::escape::resolve_predefined_entity;
use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;

use crate::SvnError;

#[derive(Debug, Default)]
pub(crate) struct Element {
    pub name: String,
    attrs: Vec<(String, String)>,
    pub children: Vec<Element>,
    text: String,
}

impl Element {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    pub fn child(&self, name: &str) -> Option<&Element> {
        self.children.iter().find(|c| c.name == name)
    }

    pub fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Element> {
        self.children.iter().filter(move |c| c.name == name)
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Text of a direct child element, e.g. `<url>…</url>`.
    pub fn child_text(&self, name: &str) -> Option<&str> {
        self.child(name).map(|c| c.text.as_str())
    }
}

pub(crate) fn parse(xml: &str) -> Result<Element, SvnError> {
    let mut reader = Reader::from_str(xml);
    // Synthetic root so the document element is `root.children[0]`.
    let mut stack = vec![Element::default()];

    loop {
        match reader.read_event().map_err(xml_err)? {
            Event::Start(e) => stack.push(element_from(&e)?),
            Event::Empty(e) => {
                let el = element_from(&e)?;
                stack.last_mut().expect("root").children.push(el);
            }
            Event::End(_) => {
                let el = stack.pop().expect("balanced");
                stack
                    .last_mut()
                    .ok_or_else(|| SvnError::Parse("unbalanced XML".into()))?
                    .children
                    .push(el);
            }
            Event::Text(t) => stack.last_mut().expect("root").text.push_str(&t.xml_content(XmlVersion::Implicit1_0)),
            Event::CData(t) => stack.last_mut().expect("root").text.push_str(&t.xml_content(XmlVersion::Implicit1_0)),
            Event::GeneralRef(r) => {
                let resolved = if r.is_char_ref() {
                    r.resolve_char_ref().map_err(xml_err)?.map(String::from)
                } else {
                    resolve_predefined_entity(&r.xml_content(XmlVersion::Implicit1_0)).map(String::from)
                };
                let text = resolved.ok_or_else(|| SvnError::Parse("unknown XML entity".into()))?;
                stack.last_mut().expect("root").text.push_str(&text);
            }
            Event::Eof => break,
            _ => {}
        }
    }

    let mut root = stack.pop().filter(|_| stack.is_empty()).ok_or_else(|| SvnError::Parse("unbalanced XML".into()))?;
    root.children.pop().ok_or_else(|| SvnError::Parse("empty XML document".into()))
}

fn element_from(e: &BytesStart<'_>) -> Result<Element, SvnError> {
    let mut attrs = Vec::new();
    for attr in e.attributes() {
        let attr = attr.map_err(xml_err)?;
        let key = attr.key.as_ref().to_owned();
        let value = attr.normalized_value(XmlVersion::Implicit1_0).map_err(xml_err)?.into_owned();
        attrs.push((key, value));
    }
    Ok(Element {
        name: e.name().as_ref().to_owned(),
        attrs,
        ..Default::default()
    })
}

fn xml_err(e: impl std::fmt::Display) -> SvnError {
    SvnError::Parse(format!("invalid XML: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_tree_with_entities() {
        let doc = parse(r#"<?xml version="1.0"?><a x="1 &amp; 2"><b>T &lt;&#54620;&gt;</b><c/></a>"#).unwrap();
        assert_eq!(doc.name, "a");
        assert_eq!(doc.attr("x"), Some("1 & 2"));
        assert_eq!(doc.child_text("b"), Some("T <한>"));
        assert!(doc.child("c").is_some());
    }
}

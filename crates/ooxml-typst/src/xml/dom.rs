use quick_xml::Reader;
use quick_xml::escape::{escape, unescape};
use quick_xml::events::Event;

use crate::error::{Error, Result, Span};

/// Lightweight XML DOM node backed by `quick-xml`, preserving namespaces, attributes,
/// text whitespace, and verbatim compact serialization for lossless OpenXML fallback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XmlNode {
    Element(XmlElement),
    Text(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XmlElement {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<XmlNode>,
}

impl XmlElement {
    pub fn local_name(&self) -> &str {
        self.name
            .split_once(':')
            .map(|(_, local)| local)
            .unwrap_or(&self.name)
    }

    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    pub fn attr_any(&self, exact: &str, local: &str) -> Option<&str> {
        self.attr(exact).or_else(|| {
            self.attrs
                .iter()
                .find(|(k, _)| {
                    k.split_once(':')
                        .map(|(_, l)| l == local)
                        .unwrap_or(k == local)
                })
                .map(|(_, v)| v.as_str())
        })
    }

    pub fn w_attr(&self, local: &str) -> Option<&str> {
        let prefixed = format!("w:{}", local);
        self.attr_any(&prefixed, local)
    }

    pub fn child_elements(&self) -> impl Iterator<Item = &XmlElement> {
        self.children.iter().filter_map(|n| match n {
            XmlNode::Element(e) => Some(e),
            XmlNode::Text(_) => None,
        })
    }

    pub fn find_child_local(&self, local: &str) -> Option<&XmlElement> {
        self.child_elements().find(|e| e.local_name() == local)
    }

    pub fn text_content(&self) -> String {
        let mut out = String::new();
        for ch in &self.children {
            if let XmlNode::Text(t) = ch {
                out.push_str(t);
            }
        }
        out
    }

    pub fn only_attrs_in(&self, allowed_locals: &[&str]) -> bool {
        self.attrs.iter().all(|(k, _)| {
            let local = k.split_once(':').map(|(_, l)| l).unwrap_or(k.as_str());
            allowed_locals.contains(&local)
        })
    }

    pub fn to_xml_compact(&self) -> String {
        let mut out = String::new();
        self.write_compact_into(&mut out);
        out
    }

    fn write_compact_into(&self, out: &mut String) {
        out.push('<');
        out.push_str(&self.name);
        for (k, v) in &self.attrs {
            out.push(' ');
            out.push_str(k);
            out.push_str("=\"");
            out.push_str(&escape_xml_attr(v));
            out.push('"');
        }
        if self.children.is_empty() {
            out.push_str("/>");
            return;
        }
        out.push('>');
        for child in &self.children {
            match child {
                XmlNode::Element(e) => e.write_compact_into(out),
                XmlNode::Text(t) => out.push_str(&escape_xml_text(t)),
            }
        }
        out.push_str("</");
        out.push_str(&self.name);
        out.push('>');
    }
}

pub fn escape_xml_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c => out.push(c),
        }
    }
    out
}

pub fn escape_xml_attr(s: &str) -> String {
    escape(s).into_owned()
}

/// Parse one or more top-level XML elements using `quick-xml`.
pub fn parse_xml_elements(source: &str) -> Result<Vec<XmlElement>> {
    let trimmed_bom = source.strip_prefix('\u{FEFF}').unwrap_or(source);
    let mut reader = Reader::from_str(trimmed_bom);
    reader.config_mut().trim_text(false);
    reader.config_mut().check_end_names = true;

    let mut roots: Vec<XmlElement> = Vec::new();
    let mut stack: Vec<XmlElement> = Vec::new();

    loop {
        let event_pos = reader.buffer_position() as usize;
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                stack.push(build_element(&e, trimmed_bom, event_pos)?);
            }
            Ok(Event::Empty(e)) => {
                let elem = build_element(&e, trimmed_bom, event_pos)?;
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(XmlNode::Element(elem));
                } else {
                    roots.push(elem);
                }
            }
            Ok(Event::End(_)) => {
                if let Some(elem) = stack.pop() {
                    if let Some(parent) = stack.last_mut() {
                        parent.children.push(XmlNode::Element(elem));
                    } else {
                        roots.push(elem);
                    }
                }
            }
            Ok(Event::Text(t)) => {
                let raw: &str = t.as_ref();
                let decoded = unescape(raw).map_err(|e| {
                    Error::xml(
                        format!("XML entity decode error: {}", e),
                        Span::from_offset(trimmed_bom, event_pos),
                        trimmed_bom,
                    )
                })?;
                if let Some(parent) = stack.last_mut() {
                    if !decoded.is_empty() {
                        parent.children.push(XmlNode::Text(decoded.into_owned()));
                    }
                } else if !decoded.trim().is_empty() {
                    return Err(Error::xml(
                        "unexpected text content at top level",
                        Span::from_offset(trimmed_bom, event_pos),
                        trimmed_bom,
                    ));
                }
            }
            Ok(Event::GeneralRef(r)) => {
                let entity = format!("&{};", r.as_ref());
                let decoded = unescape(&entity).map_err(|e| {
                    Error::xml(
                        format!("unknown XML entity '{}': {}", entity, e),
                        Span::from_offset(trimmed_bom, event_pos),
                        trimmed_bom,
                    )
                })?;
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(XmlNode::Text(decoded.into_owned()));
                }
            }
            Ok(Event::CData(c)) => {
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(XmlNode::Text(c.as_ref().to_string()));
                }
            }
            Ok(Event::Decl(_))
            | Ok(Event::Comment(_))
            | Ok(Event::PI(_))
            | Ok(Event::DocType(_)) => {}
            Ok(Event::Eof) => {
                if let Some(unclosed) = stack.pop() {
                    return Err(Error::xml(
                        format!("unclosed element <{}>", unclosed.name),
                        Span::from_offset(trimmed_bom, event_pos),
                        trimmed_bom,
                    ));
                }
                break;
            }
            Err(e) => {
                return Err(Error::xml(
                    e.to_string(),
                    Span::from_offset(trimmed_bom, event_pos),
                    trimmed_bom,
                ));
            }
        }
    }

    Ok(roots)
}

fn build_element(
    e: &quick_xml::events::BytesStart<'_>,
    source: &str,
    pos: usize,
) -> Result<XmlElement> {
    let name = e.name().as_ref().to_string();
    let mut attrs = Vec::new();
    for attr_res in e.attributes() {
        let attr = attr_res.map_err(|err| {
            Error::xml(
                format!("invalid XML attribute: {}", err),
                Span::from_offset(source, pos),
                source,
            )
        })?;
        let key = attr.key.as_ref().to_string();
        let val = unescape(attr.value.as_ref())
            .map_err(|err| {
                Error::xml(
                    format!("invalid attribute value for '{}': {}", key, err),
                    Span::from_offset(source, pos),
                    source,
                )
            })?
            .into_owned();
        attrs.push((key, val));
    }

    Ok(XmlElement {
        name,
        attrs,
        children: Vec::new(),
    })
}

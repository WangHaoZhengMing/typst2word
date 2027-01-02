//! Read the requested package parts in memory. Never extract files or follow
//! external relationship targets.
use super::{Selection, Story, Styles};
use crate::ast::NS_W;
use crate::xml::dom::{XmlElement, XmlNode, parse_xml_elements};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{Read, Seek};
use zip::ZipArchive;

// The converter accepts loose XML fragments and matches local names. In a
// complete DOCX, a:p, m:r etc. must not be mistaken for Word paragraphs/runs.
// Preserve foreign containers so w:txbxContent descendants remain visible.
fn word_names(node: &mut XmlElement, bindings: &mut Vec<(String, bool)>) {
    let size = bindings.len();
    node.attrs.retain(|(key, uri)| {
        let prefix = if key == "xmlns" {
            Some("")
        } else {
            key.strip_prefix("xmlns:")
        };
        if let Some(prefix) = prefix {
            bindings.push((
                prefix.to_owned(),
                uri == NS_W || uri == "http://purl.oclc.org/ooxml/wordprocessingml/main",
            ));
            false
        } else {
            true
        }
    });
    let is_word = |key: &str| {
        let prefix = key.split_once(':').map_or("", |(p, _)| p);
        bindings
            .iter()
            .rev()
            .find(|(p, _)| p == prefix)
            .is_some_and(|(_, w)| *w)
    };
    if !is_word(&node.name) {
        node.name = "_foreign".into();
    }
    node.attrs
        .retain(|(key, _)| key.contains(':') && is_word(key));
    for child in &mut node.children {
        if let XmlNode::Element(e) = child {
            word_names(e, bindings);
        }
    }
    bindings.truncate(size);
}

fn read_xml<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    path: &str,
    word: bool,
) -> Result<XmlElement, String> {
    let mut xml = String::new();
    archive
        .by_name(path)
        .map_err(|e| format!("{path}: {e}"))?
        .read_to_string(&mut xml)
        .map_err(|e| format!("{path}: {e}"))?;
    let mut elements = parse_xml_elements(&xml).map_err(|e| format!("{path}: {e}"))?;
    if elements.len() != 1 {
        return Err(format!("{path}: expected one XML root element"));
    }
    let mut root = elements.remove(0);
    if word {
        word_names(&mut root, &mut vec![]);
    }
    Ok(root)
}

fn target_path(target: &str) -> String {
    let mut path = if target.starts_with('/') {
        vec![]
    } else {
        vec!["word"]
    };
    for part in target.split('/') {
        match part {
            "." | "" => {}
            ".." => {
                path.pop();
            }
            _ => path.push(part),
        }
    }
    path.join("/")
}

fn is_header_footer(path: &str) -> bool {
    path.strip_prefix("word/header")
        .or_else(|| path.strip_prefix("word/footer"))
        .and_then(|s| s.strip_suffix(".xml"))
        .is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
}

/// Resolve a DOCX part (e.g. `document`, `header1`, `footnotes` or `all-hf`) to
/// paragraphs with property origins, override history and warnings.
pub fn inspect_docx<R: Read + Seek>(
    reader: R,
    part: &str,
    select: Selection<'_>,
) -> Result<Value, String> {
    let mut archive = ZipArchive::new(reader).map_err(|e| format!("DOCX: {e}"))?;
    let rels = "word/_rels/document.xml.rels";
    let mut paths = HashMap::new();
    if archive.index_for_name(rels).is_some() {
        let root = read_xml(&mut archive, rels, false)?;
        for r in root.child_elements() {
            if r.attr("TargetMode") != Some("External")
                && let (Some(kind), Some(target)) = (r.attr("Type"), r.attr("Target"))
            {
                paths.insert(
                    kind.rsplit('/').next().unwrap().to_owned(),
                    target_path(target),
                );
            }
        }
    }
    let mut warnings = Vec::new();
    let mut optional = |name: &str, fallback: &str| -> Result<Option<XmlElement>, String> {
        let path = paths.get(name).map(String::as_str).unwrap_or(fallback);
        if archive.index_for_name(path).is_some() {
            return read_xml(&mut archive, path, name != "theme").map(Some);
        }
        if paths.contains_key(name) {
            warnings.push(format!("Missing {name} part {path}"));
        }
        Ok(None)
    };
    let styles = optional("styles", "word/styles.xml")?;
    let numbering = optional("numbering", "word/numbering.xml")?;
    let fonts = optional("fontTable", "word/fontTable.xml")?;
    let theme = optional("theme", "word/theme/theme1.xml")?;
    let settings = optional("settings", "word/settings.xml")?;
    let resolver = Styles::new(
        styles.as_ref(),
        numbering.as_ref(),
        theme.as_ref(),
        settings.as_ref(),
        fonts.as_ref(),
    );
    let parts = if part == "all-hf" {
        let mut names = vec![];
        for name in archive.file_names() {
            let name = name.map_err(|e| e.to_string())?;
            if is_header_footer(&name) {
                names.push(name.into_owned());
            }
        }
        names.sort();
        names
    } else {
        let name = part.strip_prefix("word/").unwrap_or(part);
        vec![format!(
            "word/{}.xml",
            name.strip_suffix(".xml").unwrap_or(name)
        )]
    };
    let mut paragraphs = vec![];
    for path in parts {
        let root = read_xml(&mut archive, &path, true)?;
        Story {
            styles: &resolver,
            part: &path,
            select,
            paragraphs: &mut paragraphs,
            p_index: 0,
            tbl_index: 0,
        }
        .visit(&root, Default::default(), false);
    }
    warnings.extend(resolver.warnings.into_inner());
    let mut report = json!({"warnings": warnings});
    report["paragraphs"] = Value::Array(paragraphs);
    Ok(report)
}

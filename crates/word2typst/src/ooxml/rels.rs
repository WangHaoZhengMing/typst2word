//! OOXML `.rels` relationship parsing and relative part path resolution.

use std::collections::HashMap;

use super::xml::attr;

#[derive(Debug, Clone)]
pub struct Relationship {
    pub id: String,
    pub rel_type: String,
    pub target: String,
    pub external: bool,
}

pub fn parse_rels_xml(part_path: &str, xml: &str) -> HashMap<String, Relationship> {
    let mut map = HashMap::new();
    let Ok(doc) = roxmltree::Document::parse(xml) else {
        return map;
    };
    for node in doc
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "Relationship")
    {
        if let (Some(id), Some(target)) = (attr(node, "Id"), attr(node, "Target")) {
            let external = attr(node, "TargetMode")
                .map(|m| m.eq_ignore_ascii_case("External"))
                .unwrap_or(false);
            let rel_type = attr(node, "Type").unwrap_or("").to_string();
            let resolved_target = if external {
                target.to_string()
            } else {
                resolve_relative_target(part_path, target)
            };
            map.insert(
                id.to_string(),
                Relationship {
                    id: id.to_string(),
                    rel_type,
                    target: resolved_target,
                    external,
                },
            );
        }
    }
    map
}

pub fn rels_path_for(part_path: &str) -> String {
    let norm = normalize_part_path(part_path);
    match norm.rsplit_once('/') {
        Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
        None => format!("_rels/{norm}.rels"),
    }
}

pub fn resolve_relative_target(base_part: &str, target: &str) -> String {
    let cleaned = target.replace('\\', "/");
    if let Some(stripped) = cleaned.strip_prefix('/') {
        return normalize_part_path(stripped);
    }
    let base_dir = match normalize_part_path(base_part).rsplit_once('/') {
        Some((dir, _)) => dir.to_string(),
        None => String::new(),
    };
    let joined = if base_dir.is_empty() {
        cleaned
    } else {
        format!("{base_dir}/{cleaned}")
    };
    normalize_part_path(&joined)
}

pub fn normalize_part_path(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    let mut stack: Vec<&str> = Vec::new();
    for seg in normalized.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                stack.pop();
            }
            s => stack.push(s),
        }
    }
    stack.join("/")
}

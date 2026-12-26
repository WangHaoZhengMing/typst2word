//! OOXML `word/numbering.xml` parser (`abstractNum` + `num` + `lvlOverride`).

use std::collections::HashMap;

use super::package::DocxPackage;
use super::xml::{attr, child};

#[derive(Debug, Clone)]
pub struct NumberingLevel {
    pub ilvl: u8,
    pub num_fmt: String,  // "decimal" | "bullet" | "chineseCounting" | "lowerLetter" | ...
    pub lvl_text: String, // e.g. "%1." or "(%1)" or "第%1章"
    pub start: u32,
}

impl NumberingLevel {
    pub fn is_ordered(&self) -> bool {
        !matches!(self.num_fmt.as_str(), "bullet" | "none")
    }
}

pub fn load_numbering(pkg: &DocxPackage) -> HashMap<String, HashMap<u8, NumberingLevel>> {
    let mut numbering = HashMap::new();
    let Some(xml) = pkg.read_text("word/numbering.xml") else {
        return numbering;
    };
    let Ok(doc) = roxmltree::Document::parse(xml) else {
        return numbering;
    };

    let mut abstract_nums: HashMap<String, HashMap<u8, NumberingLevel>> = HashMap::new();
    for abs in doc
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "abstractNum")
    {
        let Some(abs_id) = attr(abs, "abstractNumId") else {
            continue;
        };
        let mut levels = HashMap::new();
        for lvl in abs
            .children()
            .filter(|n| n.is_element() && n.tag_name().name() == "lvl")
        {
            let ilvl = attr(lvl, "ilvl")
                .and_then(|v| v.parse::<u8>().ok())
                .unwrap_or(0);
            let num_fmt = child(lvl, "numFmt")
                .and_then(|n| attr(n, "val"))
                .unwrap_or("decimal")
                .to_string();
            let lvl_text = child(lvl, "lvlText")
                .and_then(|n| attr(n, "val"))
                .unwrap_or("")
                .to_string();
            let start = child(lvl, "start")
                .and_then(|n| attr(n, "val"))
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(1);
            levels.insert(
                ilvl,
                NumberingLevel {
                    ilvl,
                    num_fmt,
                    lvl_text,
                    start,
                },
            );
        }
        abstract_nums.insert(abs_id.to_string(), levels);
    }

    for num in doc
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "num")
    {
        let Some(num_id) = attr(num, "numId") else {
            continue;
        };
        let Some(abs_id) = child(num, "abstractNumId").and_then(|n| attr(n, "val")) else {
            continue;
        };
        if let Some(base_levels) = abstract_nums.get(abs_id) {
            let mut levels = base_levels.clone();
            for ov in num
                .children()
                .filter(|n| n.is_element() && n.tag_name().name() == "lvlOverride")
            {
                if let Some(ilvl) = attr(ov, "ilvl").and_then(|v| v.parse::<u8>().ok())
                    && let Some(start_ov) = child(ov, "startOverride")
                        .and_then(|n| attr(n, "val"))
                        .and_then(|v| v.parse::<u32>().ok())
                    && let Some(entry) = levels.get_mut(&ilvl)
                {
                    entry.start = start_ov;
                }
            }
            numbering.insert(num_id.to_string(), levels);
        }
    }

    numbering
}

//! Inspect effective Word styles without flattening the source XML or losing
//! the distinction between an inherited setting and an explicit override.
mod package;
mod table;
mod values;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use crate::xml::dom::XmlElement;
use serde_json::{Map, Value, json};

pub use package::inspect_docx;
use table::table_context;
use values::{paragraph_values, run_values};

type Layer<'a> = (String, &'a XmlElement);
type Properties = Map<String, Value>;
const DEFAULT: &str = "implicit";

fn on(raw: &str) -> bool {
    !matches!(
        raw.to_ascii_lowercase().as_str(),
        "false" | "off" | "0" | "no"
    )
}

fn assign(out: &mut Properties, key: &str, value: &str, source: &str) {
    let mut item = json!({"value": value, "source": source});
    if let Some(mut previous) = out.remove(key)
        && previous["source"] != DEFAULT
    {
        let mut history = previous
            .as_object_mut()
            .unwrap()
            .remove("overrides")
            .unwrap_or_else(|| json!([]));
        history.as_array_mut().unwrap().push(previous);
        item["overrides"] = history;
    }
    out.insert(key.to_owned(), item);
}

/// Restrict the returned JSON to a specific paragraph, table or paragraph style.
/// Indices are one based and restart in each part.
#[derive(Default, Debug, Clone, Copy)]
pub struct Selection<'a> {
    pub paragraph: Option<usize>,
    pub table: Option<usize>,
    pub style: Option<&'a str>,
}

fn val<'a>(node: &'a XmlElement, tag: &str) -> Option<&'a str> {
    node.find_child_local(tag)?.w_attr("val")
}

struct Styles<'a> {
    nodes: HashMap<(&'a str, &'a str), &'a XmlElement>,
    defaults: HashMap<&'a str, &'a str>,
    doc_defaults: Option<&'a XmlElement>,
    numbers: HashMap<&'a str, &'a XmlElement>,
    abstracts: HashMap<&'a str, &'a XmlElement>,
    theme: Option<&'a XmlElement>,
    theme_lang: Option<&'a XmlElement>,
    font_table: Option<&'a XmlElement>,
    warnings: RefCell<Vec<String>>,
}

impl<'a> Styles<'a> {
    fn new(
        root: Option<&'a XmlElement>,
        numbering: Option<&'a XmlElement>,
        theme: Option<&'a XmlElement>,
        settings: Option<&'a XmlElement>,
        font_table: Option<&'a XmlElement>,
    ) -> Self {
        let mut styles = Self {
            nodes: HashMap::new(),
            defaults: HashMap::new(),
            doc_defaults: root.and_then(|r| r.find_child_local("docDefaults")),
            numbers: HashMap::new(),
            abstracts: HashMap::new(),
            theme: theme.and_then(|t| {
                t.find_child_local("themeElements")
                    .unwrap_or(t)
                    .find_child_local("fontScheme")
            }),
            theme_lang: settings.and_then(|s| s.find_child_local("themeFontLang")),
            font_table,
            warnings: RefCell::default(),
        };
        if let Some(root) = root {
            for def in root.child_elements().filter(|n| n.local_name() == "style") {
                let Some(id) = def.w_attr("styleId") else {
                    continue;
                };
                let kind = def.w_attr("type").unwrap_or("paragraph");
                styles.nodes.insert((kind, id), def);
                if def.w_attr("default").is_some_and(on) {
                    styles.defaults.insert(kind, id);
                }
            }
        }
        if let Some(numbering) = numbering {
            for node in numbering.child_elements() {
                if node.local_name() == "num"
                    && let Some(id) = node.w_attr("numId")
                {
                    styles.numbers.insert(id, node);
                }
                if node.local_name() == "abstractNum"
                    && let Some(id) = node.w_attr("abstractNumId")
                {
                    styles.abstracts.insert(id, node);
                }
            }
        }
        styles
    }

    fn warn(&self, message: impl Into<String>) {
        let message = message.into();
        let mut warnings = self.warnings.borrow_mut();
        if !warnings.contains(&message) {
            warnings.push(message);
        }
    }

    fn default_layer(&self, tag: &str) -> Option<Layer<'a>> {
        let node = self
            .doc_defaults?
            .find_child_local(&format!("{tag}Default"))?
            .find_child_local(tag)?;
        Some(("docDefaults".into(), node))
    }

    fn chain(&self, kind: &str, id: Option<&str>) -> Vec<Layer<'a>> {
        let mut chain = Vec::new();
        let mut seen = HashSet::new();
        let mut path = Vec::new();
        let mut current = id.filter(|s| !s.is_empty());
        if let Some(sid) = current
            && !self.nodes.contains_key(&(kind, sid))
        {
            self.warn(format!(
                "Missing {kind} style {sid}, using document default if available"
            ));
            current = None;
        }
        current = current.or_else(|| self.defaults.get(kind).copied());
        while let Some(sid) = current {
            if !seen.insert(sid) {
                path.push(sid);
                self.warn(format!("Cyclic {kind} basedOn chain {}", path.join(" -> ")));
                break;
            }
            let Some(&style) = self.nodes.get(&(kind, sid)) else {
                self.warn(format!(
                    "Missing base {kind} style {sid} for {}",
                    path.last().unwrap()
                ));
                break;
            };
            path.push(sid);
            chain.push((format!("{kind} style {sid}"), style));
            current = val(style, "basedOn").filter(|s| !s.is_empty());
        }
        chain.reverse();
        chain
    }

    // List-level rPr styles the label only. Its pPr precedes paragraph styles.
    fn numbering(&self, layers: &[Layer<'_>], style: Option<&str>) -> Vec<Layer<'a>> {
        let mut id = None;
        let mut level = None;
        for (_, pr) in layers {
            if let Some(num) = pr.find_child_local("numPr") {
                id = val(num, "numId").or(id);
                level = val(num, "ilvl").or(level);
            }
        }
        let Some(id) = id.filter(|s| *s != "0" && !s.is_empty()) else {
            return vec![];
        };
        let num = self.numbers.get(id);
        let Some(&abstract_num) = num
            .and_then(|n| val(n, "abstractNumId"))
            .and_then(|a| self.abstracts.get(a))
        else {
            self.warn(format!("Missing numbering definition for numId {id}"));
            return vec![];
        };
        let level = level
            .or_else(|| {
                style.and_then(|s| {
                    abstract_num
                        .child_elements()
                        .find(|n| n.local_name() == "lvl" && val(n, "pStyle") == Some(s))?
                        .w_attr("ilvl")
                })
            })
            .unwrap_or("0");
        let name = format!("numbering {id} level {level}");
        let mut result = vec![];
        for def in abstract_num.child_elements() {
            if def.local_name() == "lvl" && def.w_attr("ilvl") == Some(level) {
                result.push((name.clone(), def));
            }
        }
        for def in num.unwrap().child_elements() {
            if def.local_name() == "lvlOverride"
                && def.w_attr("ilvl") == Some(level)
                && let Some(lvl) = def.find_child_local("lvl")
            {
                result.push((format!("{name} override"), lvl));
            }
        }
        result
    }
}

fn properties<'a>(layers: &[Layer<'a>], key: &str) -> Vec<Layer<'a>> {
    layers
        .iter()
        .filter_map(|(label, node)| Some((label.clone(), node.find_child_local(key)?)))
        .collect()
}

fn labels<'a>(chain: &'a [Layer<'_>]) -> Vec<&'a str> {
    chain.iter().map(|(label, _)| label.as_str()).collect()
}

// Recurse into hyperlinks and content controls. Nested text boxes are separate
// paragraphs, and deleted content must not affect text or run numbering.
fn collect_runs<'a>(node: &'a XmlElement, runs: &mut Vec<&'a XmlElement>) {
    for child in node.child_elements() {
        match child.local_name() {
            "del" | "moveFrom" | "p" => {}
            "r" => runs.push(child),
            _ => collect_runs(child, runs),
        }
    }
}

fn run_text(run: &XmlElement) -> String {
    let mut text = String::new();
    for child in run.child_elements() {
        match child.local_name() {
            "t" => text.push_str(&child.text_content()),
            "tab" => text.push('\t'),
            "br" | "cr" => text.push('\n'),
            "noBreakHyphen" => text.push('\u{2011}'),
            _ => {}
        }
    }
    text
}

impl Styles<'_> {
    fn paragraph(&self, p: &XmlElement, style: Option<&str>, table_layers: &[Layer<'_>]) -> Value {
        let chain = self.chain("paragraph", style);
        let mut layers: Vec<_> = self.default_layer("pPr").into_iter().collect();
        layers.extend(properties(table_layers, "pPr"));
        let base_len = layers.len();
        layers.extend(properties(&chain, "pPr"));
        let direct = p.find_child_local("pPr");
        if let Some(pr) = direct {
            layers.push(("direct pPr".into(), pr));
        }
        let numbering = self.numbering(&layers, style);
        layers.splice(base_len..base_len, properties(&numbering, "pPr"));

        let mut common: Vec<_> = self.default_layer("rPr").into_iter().collect();
        common.extend(properties(table_layers, "rPr"));
        common.extend(properties(&chain, "rPr"));
        let mut runs = Vec::new();
        collect_runs(p, &mut runs);
        let mut values = Vec::with_capacity(runs.len());
        let mut text = String::new();
        for (i, run) in runs.iter().enumerate() {
            let pr = run.find_child_local("rPr");
            let id = pr
                .and_then(|r| val(r, "rStyle"))
                .or_else(|| self.defaults.get("character").copied());
            let chars = self.chain("character", id);
            let mut fmt = common.clone();
            fmt.extend(properties(&chars, "rPr"));
            if let Some(rpr) = pr {
                fmt.push(("direct rPr".into(), rpr));
            }
            let content = run_text(run);
            text.push_str(&content);
            values.push(json!({
                "index": i + 1, "text": content, "style": id,
                "style_chain": labels(&chars), "properties": run_values(self, &fmt)
            }));
        }
        let mut paragraph = json!({
            "text": text, "style": style, "style_chain": labels(&chain),
            "properties": paragraph_values(&layers)
        });
        paragraph["runs"] = Value::Array(values);
        // Paragraph mark formatting affects blank lines, not all the runs.
        let mark = direct.and_then(|pr| pr.find_child_local("rPr"));
        if let Some(rpr) = mark {
            common.push(("direct pPr/rPr".into(), rpr));
        }
        if mark.is_some() || runs.is_empty() {
            paragraph["paragraph_mark"] = Value::Object(run_values(self, &common));
        }
        paragraph
    }
}

#[derive(Clone, Copy, Default)]
struct Cell<'a> {
    table: Option<&'a XmlElement>,
    row: Option<&'a XmlElement>,
    cell: Option<&'a XmlElement>,
    index: usize,
}

struct Story<'a, 'b> {
    styles: &'a Styles<'b>,
    part: &'a str,
    select: Selection<'a>,
    paragraphs: &'a mut Vec<Value>,
    p_index: usize,
    tbl_index: usize,
}

impl Story<'_, '_> {
    fn visit<'n>(&mut self, node: &'n XmlElement, mut cell: Cell<'n>, deleted: bool) {
        let mut deleted = deleted;
        match node.local_name() {
            "del" | "moveFrom" => deleted = true,
            "txbxContent" => cell = Cell::default(),
            "tbl" => {
                self.tbl_index += 1;
                cell = Cell {
                    table: Some(node),
                    index: self.tbl_index,
                    ..Default::default()
                };
            }
            "tr" => cell.row = Some(node),
            "tc" => cell.cell = Some(node),
            "p" => {
                self.p_index += 1;
                let style = node
                    .find_child_local("pPr")
                    .and_then(|pr| val(pr, "pStyle"))
                    .or_else(|| self.styles.defaults.get("paragraph").copied());
                if !deleted
                    && self.select.paragraph.is_none_or(|i| i == self.p_index)
                    && self.select.table.is_none_or(|i| i == cell.index)
                    && self.select.style.is_none_or(|s| Some(s) == style)
                {
                    let (table, layers) = match cell.table {
                        Some(tbl) => {
                            table_context(tbl, cell.row, cell.cell, self.styles, cell.index)
                        }
                        None => (Value::Null, vec![]),
                    };
                    let mut p = self.styles.paragraph(node, style, &layers);
                    p["part"] = self.part.into();
                    p["index"] = self.p_index.into();
                    p["table"] = table;
                    self.paragraphs.push(p);
                }
            }
            _ => {}
        }
        for child in node.child_elements() {
            self.visit(child, cell, deleted);
        }
    }
}

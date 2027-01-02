//! Word table style resolution. Grid tracks are nominal widths and tcW is a
//! preference. Neither describes a measured width after Word's layout pass.

use super::{DEFAULT, Layer, Properties, Styles, assign, on};
use crate::ast::TableWidth;
use crate::xml::dom::XmlElement;
use crate::xml::parser::parse_table_width;
use serde_json::{Value, json};

/// Descend through content controls and revisions, never through nested tables.
fn members<'a>(node: &'a XmlElement, tag: &str) -> Vec<&'a XmlElement> {
    let mut items = Vec::new();
    for child in node.child_elements() {
        match child.local_name() {
            name if name == tag => items.push(child),
            "sdt" | "sdtContent" | "customXml" | "ins" | "moveTo" => {
                items.extend(members(child, tag));
            }
            _ => {}
        }
    }
    items
}

// Two adjacent rows or cells can have exactly the same XML.
fn ordinal(items: &[&XmlElement], target: &XmlElement) -> Option<usize> {
    items
        .iter()
        .position(|&n| std::ptr::eq(n, target))
        .map(|i| i + 1)
}

fn count(pr: Option<&XmlElement>, key: &str, default: usize, styles: &Styles<'_>) -> usize {
    let Some(raw) = pr
        .and_then(|p| p.find_child_local(key))
        .and_then(|e| e.w_attr("val"))
    else {
        return default;
    };
    match raw.parse::<usize>() {
        Ok(n) if n >= default => n,
        _ => {
            styles.warn(format!("Invalid {key} '{raw}', using {default}"));
            default
        }
    }
}

const FIRST_ROW: u16 = 0x20;
const LAST_ROW: u16 = 0x40;
const FIRST_COL: u16 = 0x80;
const LAST_COL: u16 = 0x100;
const NO_H_BAND: u16 = 0x200;
const NO_V_BAND: u16 = 0x400;

struct Look {
    mask: u16,
    row_size: usize,
    col_size: usize,
}

impl Look {
    fn resolve(tbl: &XmlElement, chain: &[Layer<'_>], styles: &Styles<'_>) -> Self {
        let mut mask = 0;
        let mut row_size = 1;
        let mut col_size = 1;
        let nodes = chain
            .iter()
            .map(|(_, node)| *node)
            .chain(std::iter::once(tbl));
        for pr in nodes.filter_map(|n| n.find_child_local("tblPr")) {
            if pr.find_child_local("tblStyleRowBandSize").is_some() {
                row_size = count(Some(pr), "tblStyleRowBandSize", 1, styles);
            }
            if pr.find_child_local("tblStyleColBandSize").is_some() {
                col_size = count(Some(pr), "tblStyleColBandSize", 1, styles);
            }
            let Some(look) = pr.find_child_local("tblLook") else {
                continue;
            };
            if let Some(raw) = look.w_attr("val") {
                match u16::from_str_radix(raw, 16) {
                    Ok(bits) => mask = bits,
                    Err(_) => styles.warn(format!("Invalid tblLook mask '{raw}'")),
                }
            }
            for (key, bit) in [
                ("firstRow", FIRST_ROW),
                ("lastRow", LAST_ROW),
                ("firstColumn", FIRST_COL),
                ("lastColumn", LAST_COL),
                ("noHBand", NO_H_BAND),
                ("noVBand", NO_V_BAND),
            ] {
                if let Some(raw) = look.w_attr(key) {
                    if on(raw) { mask |= bit } else { mask &= !bit }
                }
            }
        }
        Self {
            mask,
            row_size,
            col_size,
        }
    }

    /// Order from lowest to highest priority, independent of XML order.
    fn conditions(
        &self,
        row: Option<usize>,
        nrows: usize,
        columns: Option<(usize, usize)>,
        ncols: usize,
    ) -> Vec<&'static str> {
        let enabled = |bit| self.mask & bit != 0;
        let mut result = vec!["wholeTable"];
        let north = row == Some(1) && enabled(FIRST_ROW);
        let south = row == Some(nrows) && enabled(LAST_ROW);
        let west = columns.is_some_and(|(first, _)| first == 1) && enabled(FIRST_COL);
        let east = columns.is_some_and(|(_, last)| last == ncols) && enabled(LAST_COL);
        if let Some((col, _)) = columns
            && !west
            && !east
            && !enabled(NO_V_BAND)
        {
            let offset = col - 1 - usize::from(enabled(FIRST_COL));
            result.push(["band1Vert", "band2Vert"][offset / self.col_size % 2]);
        }
        if let Some(pos) = row
            && !north
            && !south
            && !enabled(NO_H_BAND)
        {
            let offset = pos - 1 - usize::from(enabled(FIRST_ROW));
            result.push(["band1Horz", "band2Horz"][offset / self.row_size % 2]);
        }
        for (active, key) in [
            (west, "firstCol"),
            (east, "lastCol"),
            (north, "firstRow"),
            (south, "lastRow"),
            (north && west, "nwCell"),
            (north && east, "neCell"),
            (south && west, "swCell"),
            (south && east, "seCell"),
        ] {
            if active {
                result.push(key);
            }
        }
        result
    }
}

fn width(node: &XmlElement) -> Option<String> {
    Some(match parse_table_width(node) {
        Some(TableWidth::Dxa(n)) => format!("{}pt", n as f64 / 20.0),
        Some(TableWidth::Pct(n)) => format!("{}%", n as f64 / 50.0),
        Some(TableWidth::Auto) => "auto".into(),
        Some(TableWidth::Nil) => "nil".into(),
        // Strict OOXML can store a unit-bearing measurement verbatim.
        None => node.w_attr("w")?.to_owned(),
    })
}

fn properties(out: &mut Properties, pr: &XmlElement, source: &str) {
    for item in pr.child_elements() {
        let key = item.local_name();
        let val = item.w_attr("val");
        match key {
            "cantSplit" | "tblHeader" | "noWrap" | "tcFitText" | "hideMark" | "bidiVisual" => {
                assign(
                    out,
                    key,
                    if val.is_none_or(on) { "true" } else { "false" },
                    source,
                );
            }
            "trHeight" => {
                let mut height = item.w_attr("hRule").unwrap_or("auto").to_owned();
                if let Some(raw) = val.filter(|s| !s.is_empty()) {
                    height.push(' ');
                    match raw.parse::<u64>() {
                        Ok(n) => height.push_str(&format!("{}pt", n as f64 / 20.0)),
                        Err(_) => height.push_str(raw),
                    }
                }
                assign(out, "rowHeight", &height, source);
            }
            "tcMar" | "tblCellMar" => {
                for side in item.child_elements() {
                    if let Some(size) = width(side) {
                        let name = format!("margin.{}", side.local_name());
                        assign(out, &name, &size, &format!("{source}/{key}"));
                    }
                }
            }
            "tblW" | "tcW" | "tblCellSpacing" | "tblInd" => {
                let name = match key {
                    "tblW" => "tableWidth",
                    "tcW" => "cellWidth",
                    _ => key,
                };
                if let Some(size) = width(item) {
                    assign(out, name, &size, source);
                }
            }
            "tblBorders" | "tcBorders" => {
                for side in item.child_elements() {
                    let size = side
                        .w_attr("sz")
                        .and_then(|s| s.parse::<u64>().ok())
                        .map(|n| format!("{}pt", n as f64 / 8.0));
                    let desc = [side.w_attr("val"), size.as_deref(), side.w_attr("color")]
                        .into_iter()
                        .flatten()
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join(" ");
                    assign(out, &format!("{key}.{}", side.local_name()), &desc, source);
                }
            }
            _ => {
                let (name, value) = match key {
                    "tblLayout" => ("tableLayout", item.w_attr("type")),
                    "shd" => ("shading", item.w_attr("fill")),
                    "vAlign" | "textDirection" | "jc" | "gridSpan" => (key, val),
                    "vMerge" | "hMerge" => (key, val.or(Some("continue"))),
                    _ => continue,
                };
                if let Some(value) = value {
                    assign(out, name, value, source);
                }
            }
        }
    }
}

fn grid_properties(out: &mut Properties, tracks: &[&XmlElement]) {
    let nominal = tracks
        .iter()
        .map(|t| width(t).unwrap_or_else(|| "?".into()))
        .collect::<Vec<_>>()
        .join(" + ");
    assign(out, "gridCol", &nominal, "tblGrid");
    let twips = tracks.iter().try_fold(0u64, |sum, t| {
        sum.checked_add(t.w_attr("w")?.parse::<u64>().ok()?)
    });
    if let Some(n) = twips {
        assign(
            out,
            "gridWidth",
            &format!("{}pt", n as f64 / 20.0),
            "tblGrid",
        );
    }
}

pub(super) fn table_context<'a>(
    tbl: &XmlElement,
    tr: Option<&XmlElement>,
    tc: Option<&XmlElement>,
    styles: &Styles<'a>,
    table_index: usize,
) -> (Value, Vec<Layer<'a>>) {
    let style_id = tbl
        .find_child_local("tblPr")
        .and_then(|pr| pr.find_child_local("tblStyle"))
        .and_then(|s| s.w_attr("val"));
    let chain = styles.chain("table", style_id);
    let grid = tbl
        .find_child_local("tblGrid")
        .map(|g| members(g, "gridCol"))
        .unwrap_or_default();
    let rows = members(tbl, "tr");
    let cells = tr.map(|r| members(r, "tc")).unwrap_or_default();
    let row = tr.and_then(|r| ordinal(&rows, r));
    let cell = tc.and_then(|c| ordinal(&cells, c));
    if tr.is_some() != row.is_some() || tc.is_some() != cell.is_some() {
        styles.warn(format!(
            "Table {table_index}: cannot locate row or cell in its parent"
        ));
    }
    let span = |c: &XmlElement| count(c.find_child_local("tcPr"), "gridSpan", 1, styles);
    let skipped = |r: &XmlElement, key| count(r.find_child_local("trPr"), key, 0, styles);
    let occupied =
        |cells: &[&XmlElement]| cells.iter().fold(0usize, |n, c| n.saturating_add(span(c)));
    let columns = tr.zip(cell).map(|(r, i)| {
        let first = skipped(r, "gridBefore")
            .saturating_add(occupied(&cells[..i - 1]))
            .saturating_add(1);
        (first, first.saturating_add(span(cells[i - 1]) - 1))
    });
    let ncols = if grid.is_empty() {
        rows.iter()
            .map(|r| {
                skipped(r, "gridBefore")
                    .saturating_add(occupied(&members(r, "tc")))
                    .saturating_add(skipped(r, "gridAfter"))
            })
            .max()
            .unwrap_or(0)
    } else {
        grid.len()
    };

    let conditions = Look::resolve(tbl, &chain, styles).conditions(row, rows.len(), columns, ncols);
    let mut layers = chain.clone();
    // A base firstRow overrides the derived wholeTable, but a derived firstRow wins both.
    for &condition in &conditions {
        for (name, style) in &chain {
            for part in style.child_elements() {
                if part.local_name() == "tblStylePr" && part.w_attr("type") == Some(condition) {
                    layers.push((format!("{name}/{condition}"), part));
                }
            }
        }
    }
    let mut props = Properties::new();
    if row.is_some() {
        assign(&mut props, "cantSplit", "false", DEFAULT);
        assign(&mut props, "rowHeight", "auto", DEFAULT);
    }
    if let Some((col, end)) = columns {
        assign(&mut props, "gridSpan", "1", DEFAULT);
        if !grid.is_empty() {
            if let Some(tracks) = grid.get(col - 1..end) {
                grid_properties(&mut props, tracks);
            } else {
                styles.warn(format!(
                    "Table {table_index} row {}: cell {} extends beyond tblGrid",
                    row.unwrap_or_default(),
                    cell.unwrap_or_default()
                ));
            }
        }
    }

    for (source, layer) in &layers {
        for (key, applies) in [
            ("tblPr", true),
            ("trPr", row.is_some()),
            ("tcPr", cell.is_some()),
        ] {
            if applies && let Some(pr) = layer.find_child_local(key) {
                properties(&mut props, pr, &format!("{source}/{key}"));
            }
        }
    }
    for (node, key) in [
        (Some(tbl), "tblPr"),
        (tr, "tblPrEx"),
        (tr, "trPr"),
        (tc, "tcPr"),
    ] {
        if let Some(pr) = node.and_then(|n| n.find_child_local(key)) {
            properties(&mut props, pr, &format!("direct {key}"));
        }
    }
    let info = json!({
        "index": table_index, "row": row, "cell": cell, "column": columns.map(|(col,_)| col),
        "style_chain": chain.iter().map(|(name, _)| name).collect::<Vec<_>>(),
        "conditions": conditions, "properties": props
    });
    (info, layers)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml::dom::parse_xml_elements;

    fn element(xml: &str) -> XmlElement {
        parse_xml_elements(xml).unwrap().remove(0)
    }

    #[test]
    fn default_style_conditions_and_direct_overrides() {
        let catalog = element(
            r#"<w:styles>
            <w:style w:type="table" w:styleId="Base">
              <w:tblPr><w:tblCellMar><w:left w:w="100"/></w:tblCellMar></w:tblPr>
              <w:trPr><w:cantSplit/></w:trPr>
              <w:tblStylePr w:type="firstRow"><w:rPr><w:b/></w:rPr></w:tblStylePr>
            </w:style>
            <w:style w:type="table" w:default="1" w:styleId="Derived">
              <w:basedOn w:val="Base"/>
              <w:tblStylePr w:type="nwCell"><w:tcPr><w:vAlign w:val="center"/></w:tcPr></w:tblStylePr>
              <w:tblStylePr w:type="wholeTable"><w:tcPr><w:vAlign w:val="bottom"/></w:tcPr></w:tblStylePr>
            </w:style></w:styles>"#,
        );
        let styles = Styles::new(Some(&catalog), None, None, None, None);
        let tbl = element(
            r#"<w:tbl><w:tblPr><w:tblLook w:val="06A0"/></w:tblPr>
            <w:tblGrid><w:gridCol w:w="800"/><w:gridCol w:w="1000"/></w:tblGrid>
            <w:tr><w:trPr><w:trHeight w:val="400" w:hRule="exact"/><w:cantSplit w:val="0"/></w:trPr>
            <w:tc><w:tcPr><w:tcW w:type="pct" w:w="2500"/><w:gridSpan w:val="2"/>
            <w:tcMar><w:right w:w="20"/></w:tcMar></w:tcPr></w:tc></w:tr></w:tbl>"#,
        );
        let row = tbl.find_child_local("tr").unwrap();
        let (info, layers) = table_context(&tbl, Some(row), row.find_child_local("tc"), &styles, 3);
        assert_eq!(
            info["style_chain"],
            json!(["table style Base", "table style Derived"])
        );
        assert_eq!(layers[2].0, "table style Derived/wholeTable");
        assert_eq!(layers[3].0, "table style Base/firstRow");
        let p = &info["properties"];
        assert_eq!(p["cantSplit"]["source"], "direct trPr");
        assert_eq!(p["cantSplit"]["value"], "false");
        assert_eq!(p["cantSplit"]["overrides"][0]["value"], "true");
        for (key, expected) in [
            ("rowHeight", "exact 20pt"),
            ("gridCol", "40pt + 50pt"),
            ("gridWidth", "90pt"),
            ("cellWidth", "50%"),
            ("margin.left", "5pt"),
            ("margin.right", "1pt"),
            ("vAlign", "center"),
        ] {
            assert_eq!(p[key]["value"], expected, "{key}");
        }
    }

    #[test]
    fn bands_use_grid_coordinates_and_ignore_nested_rows() {
        let styles = Styles::new(None, None, None, None, None);
        let row = r#"<w:tr><w:trPr><w:gridBefore w:val="1"/></w:trPr>
            <w:tc><w:tbl><w:tr><w:tc/></w:tr></w:tbl></w:tc><w:tc/></w:tr>"#;
        let tbl = element(&format!(
            r#"<w:tbl><w:tblPr><w:tblLook w:val="0600"
            w:firstRow="1" w:lastRow="1" w:lastColumn="1" w:noHBand="off" w:noVBand="0"/>
            <w:tblStyleRowBandSize w:val="2"/></w:tblPr>
            <w:sdt><w:sdtContent>{}</w:sdtContent></w:sdt></w:tbl>"#,
            row.repeat(5)
        ));
        let rows = members(&tbl, "tr");
        assert_eq!(rows.len(), 5);
        let (mid, _) = table_context(
            &tbl,
            Some(rows[3]),
            rows[3].find_child_local("tc"),
            &styles,
            1,
        );
        assert_eq!(mid["row"], 4);
        assert_eq!(mid["column"], 2);
        assert_eq!(
            mid["conditions"],
            json!(["wholeTable", "band2Vert", "band2Horz"])
        );
        let (end, _) = table_context(
            &tbl,
            Some(rows[4]),
            Some(members(rows[4], "tc")[1]),
            &styles,
            1,
        );
        assert_eq!(
            end["conditions"],
            json!(["wholeTable", "lastCol", "lastRow", "seCell"])
        );
    }
}

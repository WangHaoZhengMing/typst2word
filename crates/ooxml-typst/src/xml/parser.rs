use crate::ast::*;
use crate::error::{Error, Result};
use crate::xml::dom::{XmlElement, parse_xml_elements};

/// Parse an OpenXML string (either a full `<w:document>` or standalone `<w:p>`/`<w:tbl>` fragments) into an `AstRoot`.
pub fn parse_openxml(xml: &str) -> Result<AstRoot> {
    let elements = parse_xml_elements(xml)?;
    if elements.is_empty() {
        return Ok(AstRoot::Fragment(Vec::new()));
    }
    if elements.len() == 1 && elements[0].local_name() == "document" {
        let doc = parse_document(&elements[0])?;
        Ok(AstRoot::Document(doc))
    } else {
        let mut blocks = Vec::with_capacity(elements.len());
        for elem in &elements {
            blocks.push(parse_block(elem)?);
        }
        Ok(AstRoot::Fragment(blocks))
    }
}

fn parse_document(elem: &XmlElement) -> Result<Document> {
    let mut namespaces = Vec::new();
    let mut extra_attrs = Vec::new();
    for (k, v) in &elem.attrs {
        if let Some(prefix) = k.strip_prefix("xmlns:") {
            namespaces.push((prefix.to_string(), v.clone()));
        } else if k == "xmlns" {
            namespaces.push((String::new(), v.clone()));
        } else {
            extra_attrs.push((k.clone(), v.clone()));
        }
    }

    let body = elem
        .find_child_local("body")
        .ok_or_else(|| Error::convert("missing <w:body> inside <w:document>"))?;

    let mut blocks = Vec::new();
    for child in body.child_elements() {
        blocks.push(parse_block(child)?);
    }

    // Normalize minimal standard namespace declarations to empty so DSL `#doc[...]`
    // and parsed OpenXML `<w:document ...>` produce identical ASTs.
    if namespaces == default_namespaces_for_blocks(&blocks) {
        namespaces.clear();
    }

    Ok(Document {
        namespaces,
        extra_attrs,
        blocks,
    })
}

fn parse_block(elem: &XmlElement) -> Result<Block> {
    match elem.local_name() {
        "p" => Ok(Block::Paragraph(parse_paragraph(elem)?)),
        "tbl" => Ok(Block::Table(parse_table(elem)?)),
        "sectPr" => Ok(Block::Section(parse_sect_pr(elem)?)),
        "bookmarkStart" => {
            if let (Some(id), Some(name)) = (elem.w_attr("id"), elem.w_attr("name"))
                && elem.only_attrs_in(&["id", "name"])
                && elem.children.is_empty()
            {
                return Ok(Block::BookmarkStart {
                    id: id.to_string(),
                    name: name.to_string(),
                });
            }
            Ok(Block::RawXml(elem.to_xml_compact()))
        }
        "bookmarkEnd" => {
            if let Some(id) = elem.w_attr("id")
                && elem.only_attrs_in(&["id"])
                && elem.children.is_empty()
            {
                return Ok(Block::BookmarkEnd { id: id.to_string() });
            }
            Ok(Block::RawXml(elem.to_xml_compact()))
        }
        _ => Ok(Block::RawXml(elem.to_xml_compact())),
    }
}

fn parse_paragraph(elem: &XmlElement) -> Result<Paragraph> {
    let mut props = ParagraphProps::default();
    let mut inlines = Vec::new();
    let attrs = elem.attrs.clone();

    for child in elem.child_elements() {
        match child.local_name() {
            "pPr" => props = parse_p_pr(child)?,
            _ => inlines.push(parse_inline(child)?),
        }
    }

    Ok(Paragraph {
        props,
        attrs,
        inlines,
    })
}

pub(crate) fn parse_p_pr(elem: &XmlElement) -> Result<ParagraphProps> {
    let mut props = ParagraphProps::default();

    for child in elem.child_elements() {
        match child.local_name() {
            "pStyle" if child.only_attrs_in(&["val"]) => {
                if let Some(val) = child.w_attr("val") {
                    props.style = Some(val.to_string());
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            "jc" if child.only_attrs_in(&["val"]) => {
                if let Some(val) = child.w_attr("val") {
                    props.align = Some(Alignment::from_ooxml(val));
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            "spacing"
                if child.only_attrs_in(&[
                    "before",
                    "after",
                    "line",
                    "lineRule",
                    "beforeAutospacing",
                    "afterAutospacing",
                ]) =>
            {
                let mut sp = ParagraphSpacing::default();
                let mut ok = true;
                if let Some(v) = child.w_attr("before") {
                    match v.parse::<i64>() {
                        Ok(n) => sp.before = Some(n),
                        Err(_) => ok = false,
                    }
                }
                if let Some(v) = child.w_attr("after") {
                    match v.parse::<i64>() {
                        Ok(n) => sp.after = Some(n),
                        Err(_) => ok = false,
                    }
                }
                if let Some(v) = child.w_attr("line") {
                    match v.parse::<i64>() {
                        Ok(n) => sp.line = Some(n),
                        Err(_) => ok = false,
                    }
                }
                if let Some(v) = child.w_attr("lineRule") {
                    match LineRule::from_ooxml(v) {
                        Some(r) => sp.line_rule = Some(r),
                        None => ok = false,
                    }
                }
                if let Some(v) = child.w_attr("beforeAutospacing") {
                    sp.before_autospacing = parse_bool_val(v);
                }
                if let Some(v) = child.w_attr("afterAutospacing") {
                    sp.after_autospacing = parse_bool_val(v);
                }
                if ok && !sp.is_empty() {
                    props.spacing = Some(sp);
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            "ind" if child.only_attrs_in(&["left", "right", "firstLine", "hanging"]) => {
                let mut ind = ParagraphIndent::default();
                let mut ok = true;
                if let Some(v) = child.w_attr("left") {
                    match v.parse::<i64>() {
                        Ok(n) => ind.left = Some(n),
                        Err(_) => ok = false,
                    }
                }
                if let Some(v) = child.w_attr("right") {
                    match v.parse::<i64>() {
                        Ok(n) => ind.right = Some(n),
                        Err(_) => ok = false,
                    }
                }
                if let Some(v) = child.w_attr("firstLine") {
                    match v.parse::<i64>() {
                        Ok(n) => ind.first_line = Some(n),
                        Err(_) => ok = false,
                    }
                }
                if let Some(v) = child.w_attr("hanging") {
                    match v.parse::<i64>() {
                        Ok(n) => ind.hanging = Some(n),
                        Err(_) => ok = false,
                    }
                }
                if ok && !ind.is_empty() {
                    props.indent = Some(ind);
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            "numPr" => {
                let ilvl = child
                    .find_child_local("ilvl")
                    .and_then(|e| e.w_attr("val"))
                    .and_then(|v| v.parse::<u8>().ok());
                let num_id = child
                    .find_child_local("numId")
                    .and_then(|e| e.w_attr("val"))
                    .and_then(|v| v.parse::<u32>().ok());
                let only_known = child
                    .child_elements()
                    .all(|c| matches!(c.local_name(), "ilvl" | "numId"));
                if only_known {
                    if let (Some(level), Some(num_id)) = (ilvl, num_id) {
                        props.num = Some(Numbering { num_id, level });
                    } else {
                        props.raw.push(child.to_xml_compact());
                    }
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            "outlineLvl" if child.only_attrs_in(&["val"]) => {
                if let Some(v) = child.w_attr("val").and_then(|s| s.parse::<u8>().ok()) {
                    props.outline_lvl = Some(v);
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            "keepNext" if child.only_attrs_in(&["val"]) => {
                props.keep_next = Some(parse_toggle(child));
            }
            "keepLines" if child.only_attrs_in(&["val"]) => {
                props.keep_lines = Some(parse_toggle(child));
            }
            "pageBreakBefore" if child.only_attrs_in(&["val"]) => {
                props.page_break_before = Some(parse_toggle(child));
            }
            "bidi" if child.only_attrs_in(&["val"]) => {
                props.bidi = Some(parse_toggle(child));
            }
            "shd" => {
                if let Some(shd) = parse_shading(child) {
                    props.shading = Some(shd);
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            "pBdr" => {
                if let Some(bdr) = parse_p_borders(child) {
                    props.borders = Some(bdr);
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            "tabs" => {
                let mut tabs = Vec::new();
                let mut ok = true;
                for tc in child.child_elements() {
                    if tc.local_name() == "tab"
                        && tc.only_attrs_in(&["val", "pos", "leader"])
                        && let (Some(val), Some(pos)) = (
                            tc.w_attr("val"),
                            tc.w_attr("pos").and_then(|s| s.parse::<i64>().ok()),
                        )
                    {
                        tabs.push(TabStop {
                            val: val.to_string(),
                            pos,
                            leader: tc.w_attr("leader").map(|s| s.to_string()),
                        });
                        continue;
                    }
                    ok = false;
                    break;
                }
                if ok && !tabs.is_empty() {
                    props.tabs = tabs;
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            "rPr" => {
                props.rpr = Some(Box::new(parse_r_pr(child)?));
            }
            "sectPr" => {
                props.sect = Some(Box::new(parse_sect_pr(child)?));
            }
            _ => props.raw.push(child.to_xml_compact()),
        }
    }

    Ok(props)
}

fn parse_inline(elem: &XmlElement) -> Result<Inline> {
    match elem.local_name() {
        "r" => Ok(Inline::Run(parse_run(elem)?)),
        "hyperlink" => {
            if !elem.only_attrs_in(&["id", "anchor", "tooltip", "history"]) {
                return Ok(Inline::RawXml(elem.to_xml_compact()));
            }
            let id = elem.attr_any("r:id", "id").map(|s| s.to_string());
            let anchor = elem.w_attr("anchor").map(|s| s.to_string());
            let tooltip = elem.w_attr("tooltip").map(|s| s.to_string());
            let history = elem.w_attr("history").and_then(parse_bool_val);
            let mut inlines = Vec::new();
            for ch in elem.child_elements() {
                inlines.push(parse_inline(ch)?);
            }
            Ok(Inline::Hyperlink(Hyperlink {
                id,
                anchor,
                tooltip,
                history,
                inlines,
            }))
        }
        "fldSimple" if elem.only_attrs_in(&["instr"]) => {
            if let Some(instr) = elem.w_attr("instr") {
                let mut inlines = Vec::new();
                for ch in elem.child_elements() {
                    inlines.push(parse_inline(ch)?);
                }
                Ok(Inline::SimpleField {
                    instr: instr.to_string(),
                    inlines,
                })
            } else {
                Ok(Inline::RawXml(elem.to_xml_compact()))
            }
        }
        "bookmarkStart" => {
            if let (Some(id), Some(name)) = (elem.w_attr("id"), elem.w_attr("name"))
                && elem.only_attrs_in(&["id", "name"])
                && elem.children.is_empty()
            {
                return Ok(Inline::BookmarkStart {
                    id: id.to_string(),
                    name: name.to_string(),
                });
            }
            Ok(Inline::RawXml(elem.to_xml_compact()))
        }
        "bookmarkEnd" => {
            if let Some(id) = elem.w_attr("id")
                && elem.only_attrs_in(&["id"])
                && elem.children.is_empty()
            {
                return Ok(Inline::BookmarkEnd { id: id.to_string() });
            }
            Ok(Inline::RawXml(elem.to_xml_compact()))
        }
        _ => Ok(Inline::RawXml(elem.to_xml_compact())),
    }
}

fn parse_run(elem: &XmlElement) -> Result<Run> {
    let mut props = RunProps::default();
    let mut items = Vec::new();
    let attrs = elem.attrs.clone();

    for child in elem.child_elements() {
        match child.local_name() {
            "rPr" => props = parse_r_pr(child)?,
            "t" if child.only_attrs_in(&["space"]) => {
                items.push(RunItem::Text(child.text_content()));
            }
            "br" if child.only_attrs_in(&["type", "clear"]) && child.children.is_empty() => {
                let bt = match child.w_attr("type") {
                    Some(t) => match BreakType::from_ooxml(t) {
                        Some(b) => Some(b),
                        None => {
                            items.push(RunItem::RawXml(child.to_xml_compact()));
                            continue;
                        }
                    },
                    None => None,
                };
                let clear = child.w_attr("clear").map(|s| s.to_string());
                items.push(RunItem::Break {
                    break_type: bt,
                    clear,
                });
            }
            "tab" if child.attrs.is_empty() && child.children.is_empty() => {
                items.push(RunItem::Tab);
            }
            "cr" if child.attrs.is_empty() && child.children.is_empty() => {
                items.push(RunItem::CarriageReturn);
            }
            "noBreakHyphen" if child.attrs.is_empty() && child.children.is_empty() => {
                items.push(RunItem::NoBreakHyphen);
            }
            "softHyphen" if child.attrs.is_empty() && child.children.is_empty() => {
                items.push(RunItem::SoftHyphen);
            }
            "sym" if child.only_attrs_in(&["font", "char"]) && child.children.is_empty() => {
                if let (Some(font), Some(char_code)) = (child.w_attr("font"), child.w_attr("char"))
                {
                    items.push(RunItem::Symbol {
                        font: font.to_string(),
                        char_code: char_code.to_string(),
                    });
                } else {
                    items.push(RunItem::RawXml(child.to_xml_compact()));
                }
            }
            "fldChar"
                if child.only_attrs_in(&["fldCharType", "dirty"]) && child.children.is_empty() =>
            {
                if let Some(t) = child.w_attr("fldCharType") {
                    items.push(RunItem::FieldChar {
                        char_type: t.to_string(),
                        dirty: child.w_attr("dirty").and_then(parse_bool_val),
                    });
                } else {
                    items.push(RunItem::RawXml(child.to_xml_compact()));
                }
            }
            "instrText" if child.only_attrs_in(&["space"]) => {
                items.push(RunItem::InstrText(child.text_content()));
            }
            "footnoteReference" if child.only_attrs_in(&["id"]) && child.children.is_empty() => {
                if let Some(id) = child.w_attr("id") {
                    items.push(RunItem::FootnoteRef { id: id.to_string() });
                } else {
                    items.push(RunItem::RawXml(child.to_xml_compact()));
                }
            }
            "endnoteReference" if child.only_attrs_in(&["id"]) && child.children.is_empty() => {
                if let Some(id) = child.w_attr("id") {
                    items.push(RunItem::EndnoteRef { id: id.to_string() });
                } else {
                    items.push(RunItem::RawXml(child.to_xml_compact()));
                }
            }
            "drawing" => {
                if let Some(img) = try_parse_inline_image(child) {
                    items.push(RunItem::Image(img));
                } else {
                    items.push(RunItem::RawXml(child.to_xml_compact()));
                }
            }
            _ => items.push(RunItem::RawXml(child.to_xml_compact())),
        }
    }

    Ok(Run {
        props,
        attrs,
        items,
    })
}

/// Recognize our canonical simple `<w:drawing><wp:inline>...</wp:inline></w:drawing>` picture.
/// Any richer drawing (anchor, transforms, custom shapes, effects) falls back losslessly to RawXml.
fn try_parse_inline_image(drawing: &XmlElement) -> Option<InlineImage> {
    let children: Vec<&XmlElement> = drawing.child_elements().collect();
    if children.len() != 1 || children[0].local_name() != "inline" {
        return None;
    }
    let inline = children[0];
    if !inline.only_attrs_in(&["distT", "distB", "distL", "distR"]) {
        return None;
    }
    // Check dist attributes are 0 or absent (simple inline)
    for attr in &["distT", "distB", "distL", "distR"] {
        if let Some(v) = inline.attr(attr)
            && v != "0"
        {
            return None;
        }
    }
    let extent = inline.find_child_local("extent")?;
    let width_emu = extent.attr("cx")?.parse::<i64>().ok()?;
    let height_emu = extent.attr("cy")?.parse::<i64>().ok()?;

    let doc_pr = inline.find_child_local("docPr")?;
    let doc_pr_id = doc_pr.attr("id")?.parse::<u32>().ok()?;
    let name = doc_pr.attr("name")?.to_string();
    let descr = doc_pr.attr("descr").map(|s| s.to_string());

    let graphic = inline.find_child_local("graphic")?;
    let graphic_data = graphic.find_child_local("graphicData")?;
    let pic = graphic_data.find_child_local("pic")?;
    let blip_fill = pic.find_child_local("blipFill")?;
    let blip = blip_fill.find_child_local("blip")?;
    let rel_id = blip.attr_any("r:embed", "embed")?.to_string();

    // Only treat as canonical InlineImage if inline contains no extra unknown children beyond
    // extent, effectExtent, docPr, cNvGraphicFramePr, graphic, and blip has no effects/crop.
    let valid_inline_children = inline.child_elements().all(|c| {
        matches!(
            c.local_name(),
            "extent" | "effectExtent" | "docPr" | "cNvGraphicFramePr" | "graphic"
        )
    });
    if !valid_inline_children || !blip.children.is_empty() || !blip.only_attrs_in(&["embed"]) {
        return None;
    }

    Some(InlineImage {
        rel_id,
        width_emu,
        height_emu,
        doc_pr_id,
        name,
        descr,
    })
}

pub(crate) fn parse_r_pr(elem: &XmlElement) -> Result<RunProps> {
    let mut props = RunProps::default();

    for child in elem.child_elements() {
        match child.local_name() {
            "rStyle" if child.only_attrs_in(&["val"]) => {
                if let Some(v) = child.w_attr("val") {
                    props.style = Some(v.to_string());
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            "rFonts" if child.only_attrs_in(&["ascii", "hAnsi", "eastAsia", "cs", "hint"]) => {
                let fonts = RunFonts {
                    ascii: child.w_attr("ascii").map(|s| s.to_string()),
                    h_ansi: child.w_attr("hAnsi").map(|s| s.to_string()),
                    east_asia: child.w_attr("eastAsia").map(|s| s.to_string()),
                    cs: child.w_attr("cs").map(|s| s.to_string()),
                    hint: child.w_attr("hint").map(|s| s.to_string()),
                };
                if !fonts.is_empty() {
                    props.fonts = Some(fonts);
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            "b" if child.only_attrs_in(&["val"]) => props.bold = Some(parse_toggle(child)),
            "bCs" if child.only_attrs_in(&["val"]) => props.bold_cs = Some(parse_toggle(child)),
            "i" if child.only_attrs_in(&["val"]) => props.italic = Some(parse_toggle(child)),
            "iCs" if child.only_attrs_in(&["val"]) => props.italic_cs = Some(parse_toggle(child)),
            "caps" if child.only_attrs_in(&["val"]) => props.caps = Some(parse_toggle(child)),
            "smallCaps" if child.only_attrs_in(&["val"]) => {
                props.small_caps = Some(parse_toggle(child))
            }
            "strike" if child.only_attrs_in(&["val"]) => props.strike = Some(parse_toggle(child)),
            "dstrike" if child.only_attrs_in(&["val"]) => props.dstrike = Some(parse_toggle(child)),
            "vanish" if child.only_attrs_in(&["val"]) => props.vanish = Some(parse_toggle(child)),
            "u" if child.only_attrs_in(&["val", "color"]) => {
                if let Some(val) = child.w_attr("val") {
                    let color = match child.w_attr("color") {
                        Some(c) => Color::from_str_or_hex(c),
                        None => None,
                    };
                    if child.w_attr("color").is_some() && color.is_none() {
                        props.raw.push(child.to_xml_compact());
                    } else {
                        props.underline = Some(Underline {
                            val: val.to_string(),
                            color,
                        });
                    }
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            "color" if child.only_attrs_in(&["val"]) => {
                if let Some(c) = child.w_attr("val").and_then(Color::from_str_or_hex) {
                    props.color = Some(c);
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            "sz" if child.only_attrs_in(&["val"]) => {
                if let Some(v) = child.w_attr("val").and_then(|s| s.parse::<u32>().ok()) {
                    props.size = Some(v);
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            "szCs" if child.only_attrs_in(&["val"]) => {
                if let Some(v) = child.w_attr("val").and_then(|s| s.parse::<u32>().ok()) {
                    props.size_cs = Some(v);
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            "highlight" if child.only_attrs_in(&["val"]) => {
                if let Some(v) = child.w_attr("val") {
                    props.highlight = Some(v.to_string());
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            "shd" => {
                if let Some(shd) = parse_shading(child) {
                    props.shading = Some(shd);
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            "vertAlign" if child.only_attrs_in(&["val"]) => {
                if let Some(va) = child.w_attr("val").and_then(VertAlign::from_ooxml) {
                    props.vert_align = Some(va);
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            "spacing" if child.only_attrs_in(&["val"]) => {
                if let Some(v) = child.w_attr("val").and_then(|s| s.parse::<i64>().ok()) {
                    props.spacing = Some(v);
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            "lang" if child.only_attrs_in(&["val", "eastAsia", "bidi"]) => {
                let lang = RunLang {
                    val: child.w_attr("val").map(|s| s.to_string()),
                    east_asia: child.w_attr("eastAsia").map(|s| s.to_string()),
                    bidi: child.w_attr("bidi").map(|s| s.to_string()),
                };
                if !lang.is_empty() {
                    props.lang = Some(lang);
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            _ => props.raw.push(child.to_xml_compact()),
        }
    }

    Ok(props)
}

// ============================================================================
// Tables
// ============================================================================

fn parse_table(elem: &XmlElement) -> Result<Table> {
    let mut table = Table::default();

    for child in elem.child_elements() {
        match child.local_name() {
            "tblPr" => table.props = parse_tbl_pr(child)?,
            "tblGrid" => {
                for gc in child.child_elements() {
                    if gc.local_name() == "gridCol"
                        && let Some(w) = gc.w_attr("w").and_then(|s| s.parse::<i64>().ok())
                    {
                        table.grid_cols.push(w);
                    }
                }
            }
            "tr" => table.rows.push(parse_table_row(child)?),
            _ => table.props.raw.push(child.to_xml_compact()),
        }
    }

    Ok(table)
}

fn parse_tbl_pr(elem: &XmlElement) -> Result<TableProps> {
    let mut props = TableProps::default();

    for child in elem.child_elements() {
        match child.local_name() {
            "tblStyle" if child.only_attrs_in(&["val"]) => {
                if let Some(v) = child.w_attr("val") {
                    props.style = Some(v.to_string());
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            "tblW" => {
                if let Some(w) = parse_table_width(child) {
                    props.width = Some(w);
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            "jc" if child.only_attrs_in(&["val"]) => {
                if let Some(v) = child.w_attr("val") {
                    props.align = Some(Alignment::from_ooxml(v));
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            "tblInd" => {
                if let Some(w) = parse_table_width(child) {
                    props.indent = Some(w);
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            "tblLayout" if child.only_attrs_in(&["type"]) => {
                if let Some(t) = child.w_attr("type") {
                    props.layout = Some(t.to_string());
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            "tblBorders" => {
                if let Some(b) = parse_tbl_borders(child) {
                    props.borders = Some(b);
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            "shd" => {
                if let Some(shd) = parse_shading(child) {
                    props.shading = Some(shd);
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            "tblCellMar" => {
                if let Some(m) = parse_cell_margins(child) {
                    props.cell_margins = Some(m);
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            _ => props.raw.push(child.to_xml_compact()),
        }
    }

    Ok(props)
}

fn parse_table_row(elem: &XmlElement) -> Result<TableRow> {
    let mut row = TableRow::default();
    for child in elem.child_elements() {
        match child.local_name() {
            "trPr" => row.props = parse_tr_pr(child)?,
            "tc" => row.cells.push(parse_table_cell(child)?),
            _ => row.props.raw.push(child.to_xml_compact()),
        }
    }
    Ok(row)
}

fn parse_tr_pr(elem: &XmlElement) -> Result<TableRowProps> {
    let mut props = TableRowProps::default();
    for child in elem.child_elements() {
        match child.local_name() {
            "trHeight" if child.only_attrs_in(&["val", "hRule"]) => {
                if let Some(v) = child.w_attr("val").and_then(|s| s.parse::<i64>().ok()) {
                    props.height = Some(v);
                    props.height_rule = child.w_attr("hRule").map(|s| s.to_string());
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            "tblHeader" if child.only_attrs_in(&["val"]) => {
                props.header = Some(parse_toggle(child));
            }
            "cantSplit" if child.only_attrs_in(&["val"]) => {
                props.cant_split = Some(parse_toggle(child));
            }
            _ => props.raw.push(child.to_xml_compact()),
        }
    }
    Ok(props)
}

fn parse_table_cell(elem: &XmlElement) -> Result<TableCell> {
    let mut cell = TableCell::default();
    for child in elem.child_elements() {
        match child.local_name() {
            "tcPr" => cell.props = parse_tc_pr(child)?,
            _ => cell.blocks.push(parse_block(child)?),
        }
    }
    Ok(cell)
}

fn parse_tc_pr(elem: &XmlElement) -> Result<TableCellProps> {
    let mut props = TableCellProps::default();
    for child in elem.child_elements() {
        match child.local_name() {
            "tcW" => {
                if let Some(w) = parse_table_width(child) {
                    props.width = Some(w);
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            "gridSpan" if child.only_attrs_in(&["val"]) => {
                if let Some(v) = child.w_attr("val").and_then(|s| s.parse::<u32>().ok()) {
                    props.grid_span = Some(v);
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            "vMerge" if child.only_attrs_in(&["val"]) => match child.w_attr("val") {
                Some("restart") => props.v_merge = Some(VMerge::Restart),
                None | Some("continue") => props.v_merge = Some(VMerge::Continue),
                _ => props.raw.push(child.to_xml_compact()),
            },
            "vAlign" if child.only_attrs_in(&["val"]) => {
                if let Some(v) = child.w_attr("val") {
                    props.valign = Some(v.to_string());
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            "shd" => {
                if let Some(shd) = parse_shading(child) {
                    props.shading = Some(shd);
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            "tcBorders" => {
                if let Some(b) = parse_cell_borders(child) {
                    props.borders = Some(b);
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            "tcMar" => {
                if let Some(m) = parse_cell_margins(child) {
                    props.margins = Some(m);
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            "noWrap" if child.only_attrs_in(&["val"]) => {
                props.no_wrap = Some(parse_toggle(child));
            }
            "textDirection" if child.only_attrs_in(&["val"]) => {
                if let Some(v) = child.w_attr("val") {
                    props.text_dir = Some(v.to_string());
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            _ => props.raw.push(child.to_xml_compact()),
        }
    }
    Ok(props)
}

// ============================================================================
// Sections
// ============================================================================

fn parse_sect_pr(elem: &XmlElement) -> Result<SectionProps> {
    let mut props = SectionProps::default();
    for child in elem.child_elements() {
        match child.local_name() {
            "pgSz" if child.only_attrs_in(&["w", "h", "orient"]) => {
                let w = child.w_attr("w").and_then(|s| s.parse::<i64>().ok());
                let h = child.w_attr("h").and_then(|s| s.parse::<i64>().ok());
                let orient = child.w_attr("orient").map(|s| s.to_string());
                if (child.w_attr("w").is_some() && w.is_none())
                    || (child.w_attr("h").is_some() && h.is_none())
                {
                    props.raw.push(child.to_xml_compact());
                } else {
                    props.page_width = w;
                    props.page_height = h;
                    props.orient = orient;
                }
            }
            "pgMar"
                if child.only_attrs_in(&[
                    "top", "right", "bottom", "left", "header", "footer", "gutter",
                ]) =>
            {
                let mut m = PageMargins::default();
                let mut ok = true;
                for (name, slot) in [
                    ("top", &mut m.top),
                    ("right", &mut m.right),
                    ("bottom", &mut m.bottom),
                    ("left", &mut m.left),
                    ("header", &mut m.header),
                    ("footer", &mut m.footer),
                    ("gutter", &mut m.gutter),
                ] {
                    if let Some(raw_v) = child.w_attr(name) {
                        match raw_v.parse::<i64>() {
                            Ok(n) => *slot = Some(n),
                            Err(_) => ok = false,
                        }
                    }
                }
                if ok && !m.is_empty() {
                    props.margins = Some(m);
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            "cols"
                if child.only_attrs_in(&["num", "space", "sep"]) && child.children.is_empty() =>
            {
                let cols = SectionCols {
                    num: child.w_attr("num").and_then(|s| s.parse::<u32>().ok()),
                    space: child.w_attr("space").and_then(|s| s.parse::<i64>().ok()),
                    sep: child.w_attr("sep").and_then(parse_bool_val),
                };
                props.cols = Some(cols);
            }
            "type" if child.only_attrs_in(&["val"]) => {
                if let Some(v) = child.w_attr("val") {
                    props.section_type = Some(v.to_string());
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            "titlePg" if child.only_attrs_in(&["val"]) => {
                props.title_page = Some(parse_toggle(child));
            }
            "headerReference" if child.only_attrs_in(&["type", "id"]) => {
                if let (Some(t), Some(id)) = (child.w_attr("type"), child.attr_any("r:id", "id")) {
                    props.header_refs.push(HeaderFooterRef {
                        ref_type: t.to_string(),
                        rel_id: id.to_string(),
                    });
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            "footerReference" if child.only_attrs_in(&["type", "id"]) => {
                if let (Some(t), Some(id)) = (child.w_attr("type"), child.attr_any("r:id", "id")) {
                    props.footer_refs.push(HeaderFooterRef {
                        ref_type: t.to_string(),
                        rel_id: id.to_string(),
                    });
                } else {
                    props.raw.push(child.to_xml_compact());
                }
            }
            _ => props.raw.push(child.to_xml_compact()),
        }
    }
    Ok(props)
}

// ============================================================================
// Shared Property Helpers
// ============================================================================

fn parse_toggle(elem: &XmlElement) -> bool {
    match elem.w_attr("val") {
        None => true,
        Some(v) => parse_bool_val(v).unwrap_or(true),
    }
}

fn parse_bool_val(v: &str) -> Option<bool> {
    match v.to_ascii_lowercase().as_str() {
        "1" | "true" | "on" => Some(true),
        "0" | "false" | "off" => Some(false),
        _ => None,
    }
}

pub(crate) fn parse_table_width(elem: &XmlElement) -> Option<TableWidth> {
    if !elem.only_attrs_in(&["w", "type"]) {
        return None;
    }
    let ty = elem.w_attr("type").unwrap_or("dxa");
    match ty {
        "auto" => Some(TableWidth::Auto),
        "nil" => Some(TableWidth::Nil),
        "pct" => {
            let v = elem.w_attr("w")?.parse::<i64>().ok()?;
            Some(TableWidth::Pct(v))
        }
        "dxa" => {
            let v = elem.w_attr("w")?.parse::<i64>().ok()?;
            Some(TableWidth::Dxa(v))
        }
        _ => None,
    }
}

fn parse_border(elem: &XmlElement) -> Option<Border> {
    if !elem.only_attrs_in(&["val", "sz", "space", "color"]) {
        return None;
    }
    let style = elem.w_attr("val")?.to_string();
    let size = match elem.w_attr("sz") {
        Some(s) => Some(s.parse::<u32>().ok()?),
        None => None,
    };
    let space = match elem.w_attr("space") {
        Some(s) => Some(s.parse::<u32>().ok()?),
        None => None,
    };
    let color = match elem.w_attr("color") {
        Some(c) => Some(Color::from_str_or_hex(c)?),
        None => None,
    };
    Some(Border {
        style,
        size,
        space,
        color,
    })
}

fn parse_p_borders(elem: &XmlElement) -> Option<ParagraphBorders> {
    let mut b = ParagraphBorders::default();
    for child in elem.child_elements() {
        let parsed = parse_border(child)?;
        match child.local_name() {
            "top" => b.top = Some(parsed),
            "bottom" => b.bottom = Some(parsed),
            "left" => b.left = Some(parsed),
            "right" => b.right = Some(parsed),
            "between" => b.between = Some(parsed),
            "bar" => b.bar = Some(parsed),
            _ => return None,
        }
    }
    if b.is_empty() { None } else { Some(b) }
}

fn parse_tbl_borders(elem: &XmlElement) -> Option<TableBorders> {
    let mut b = TableBorders::default();
    for child in elem.child_elements() {
        let parsed = parse_border(child)?;
        match child.local_name() {
            "top" => b.top = Some(parsed),
            "bottom" => b.bottom = Some(parsed),
            "left" => b.left = Some(parsed),
            "right" => b.right = Some(parsed),
            "insideH" => b.inside_h = Some(parsed),
            "insideV" => b.inside_v = Some(parsed),
            _ => return None,
        }
    }
    if b.is_empty() { None } else { Some(b) }
}

fn parse_cell_borders(elem: &XmlElement) -> Option<CellBorders> {
    let mut b = CellBorders::default();
    for child in elem.child_elements() {
        let parsed = parse_border(child)?;
        match child.local_name() {
            "top" => b.top = Some(parsed),
            "bottom" => b.bottom = Some(parsed),
            "left" => b.left = Some(parsed),
            "right" => b.right = Some(parsed),
            "tl2br" => b.tl2br = Some(parsed),
            "tr2bl" => b.tr2bl = Some(parsed),
            _ => return None,
        }
    }
    if b.is_empty() { None } else { Some(b) }
}

fn parse_cell_margins(elem: &XmlElement) -> Option<CellMargins> {
    let mut m = CellMargins::default();
    for child in elem.child_elements() {
        if !child.only_attrs_in(&["w", "type"]) {
            return None;
        }
        if let Some(ty) = child.w_attr("type")
            && ty != "dxa"
        {
            return None;
        }
        let val = child.w_attr("w")?.parse::<i64>().ok()?;
        match child.local_name() {
            "top" => m.top = Some(val),
            "bottom" => m.bottom = Some(val),
            "left" | "start" => m.left = Some(val),
            "right" | "end" => m.right = Some(val),
            _ => return None,
        }
    }
    if m.is_empty() { None } else { Some(m) }
}

fn parse_shading(elem: &XmlElement) -> Option<Shading> {
    if !elem.only_attrs_in(&["val", "color", "fill"]) {
        return None;
    }
    let val = elem.w_attr("val")?.to_string();
    let color = match elem.w_attr("color") {
        Some(c) => Some(Color::from_str_or_hex(c)?),
        None => None,
    };
    let fill = match elem.w_attr("fill") {
        Some(c) => Some(Color::from_str_or_hex(c)?),
        None => None,
    };
    Some(Shading { val, color, fill })
}

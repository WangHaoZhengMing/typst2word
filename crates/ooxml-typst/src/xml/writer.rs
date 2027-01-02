use serde::{Deserialize, Serialize};

use crate::ast::*;
use crate::xml::dom::{escape_xml_attr, escape_xml_text};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct XmlWriteOptions {
    pub pretty: bool,
    pub indent: usize,
    pub xml_declaration: bool,
}

impl Default for XmlWriteOptions {
    fn default() -> Self {
        Self {
            pretty: true,
            indent: 2,
            xml_declaration: true,
        }
    }
}

/// Serialize an `AstRoot` into OpenXML (`word/document.xml` or fragment XML).
pub fn write_openxml(root: &AstRoot, opts: &XmlWriteOptions) -> String {
    let mut w = XmlWriter::new(opts);
    match root {
        AstRoot::Document(doc) => w.write_document(doc),
        AstRoot::Fragment(blocks) => {
            for block in blocks {
                w.write_block(block, 0);
            }
        }
    }
    w.finish()
}

struct XmlWriter<'a> {
    opts: &'a XmlWriteOptions,
    out: String,
}

impl<'a> XmlWriter<'a> {
    fn new(opts: &'a XmlWriteOptions) -> Self {
        Self {
            opts,
            out: String::new(),
        }
    }

    fn finish(mut self) -> String {
        if self.opts.pretty && self.out.ends_with('\n') {
            self.out.pop();
        }
        self.out
    }

    fn push_indent(&mut self, depth: usize) {
        if self.opts.pretty {
            for _ in 0..(depth * self.opts.indent) {
                self.out.push(' ');
            }
        }
    }

    fn push_nl(&mut self) {
        if self.opts.pretty {
            self.out.push('\n');
        }
    }

    fn open_tag(&mut self, depth: usize, name: &str, attrs: &[(&str, String)]) {
        self.push_indent(depth);
        self.out.push('<');
        self.out.push_str(name);
        for (k, v) in attrs {
            self.out.push(' ');
            self.out.push_str(k);
            self.out.push_str("=\"");
            self.out.push_str(&escape_xml_attr(v));
            self.out.push('"');
        }
        self.out.push('>');
        self.push_nl();
    }

    fn close_tag(&mut self, depth: usize, name: &str) {
        self.push_indent(depth);
        self.out.push_str("</");
        self.out.push_str(name);
        self.out.push('>');
        self.push_nl();
    }

    fn empty_tag(&mut self, depth: usize, name: &str, attrs: &[(&str, String)]) {
        self.push_indent(depth);
        self.out.push('<');
        self.out.push_str(name);
        for (k, v) in attrs {
            self.out.push(' ');
            self.out.push_str(k);
            self.out.push_str("=\"");
            self.out.push_str(&escape_xml_attr(v));
            self.out.push('"');
        }
        self.out.push_str("/>");
        self.push_nl();
    }

    fn text_tag(&mut self, depth: usize, name: &str, attrs: &[(&str, String)], text: &str) {
        self.push_indent(depth);
        self.out.push('<');
        self.out.push_str(name);
        for (k, v) in attrs {
            self.out.push(' ');
            self.out.push_str(k);
            self.out.push_str("=\"");
            self.out.push_str(&escape_xml_attr(v));
            self.out.push('"');
        }
        self.out.push('>');
        self.out.push_str(&escape_xml_text(text));
        self.out.push_str("</");
        self.out.push_str(name);
        self.out.push('>');
        self.push_nl();
    }

    fn raw_line(&mut self, depth: usize, raw: &str) {
        self.push_indent(depth);
        self.out.push_str(raw);
        self.push_nl();
    }

    fn write_toggle(&mut self, depth: usize, name: &str, val: Option<bool>) {
        match val {
            Some(true) => self.empty_tag(depth, name, &[]),
            Some(false) => self.empty_tag(depth, name, &[("w:val", "0".to_string())]),
            None => {}
        }
    }

    // ------------------------------------------------------------------------
    // Document & Blocks
    // ------------------------------------------------------------------------

    fn write_document(&mut self, doc: &Document) {
        if self.opts.xml_declaration {
            self.out
                .push_str("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>");
            self.push_nl();
        }

        let mut attrs: Vec<(String, String)> = Vec::new();
        let ns_list = if doc.namespaces.is_empty() {
            default_namespaces_for_blocks(&doc.blocks)
        } else {
            doc.namespaces.clone()
        };
        for (prefix, uri) in &ns_list {
            if prefix.is_empty() {
                attrs.push(("xmlns".to_string(), uri.clone()));
            } else {
                attrs.push((format!("xmlns:{}", prefix), uri.clone()));
            }
        }
        for (k, v) in &doc.extra_attrs {
            attrs.push((k.clone(), v.clone()));
        }

        let attr_refs: Vec<(&str, String)> =
            attrs.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        self.open_tag(0, "w:document", &attr_refs);
        if doc.blocks.is_empty() {
            self.empty_tag(1, "w:body", &[]);
        } else {
            self.open_tag(1, "w:body", &[]);
            for block in &doc.blocks {
                self.write_block(block, 2);
            }
            self.close_tag(1, "w:body");
        }
        self.close_tag(0, "w:document");
    }

    fn write_block(&mut self, block: &Block, depth: usize) {
        match block {
            Block::Paragraph(p) => self.write_paragraph(p, depth),
            Block::Table(t) => self.write_table(t, depth),
            Block::Section(s) => self.write_sect_pr(s, depth),
            Block::BookmarkStart { id, name } => {
                self.empty_tag(
                    depth,
                    "w:bookmarkStart",
                    &[("w:id", id.clone()), ("w:name", name.clone())],
                );
            }
            Block::BookmarkEnd { id } => {
                self.empty_tag(depth, "w:bookmarkEnd", &[("w:id", id.clone())]);
            }
            Block::RawXml(raw) => self.raw_line(depth, raw),
        }
    }

    // ------------------------------------------------------------------------
    // Paragraph
    // ------------------------------------------------------------------------

    fn write_paragraph(&mut self, p: &Paragraph, depth: usize) {
        let attrs: Vec<(&str, String)> = p
            .attrs
            .iter()
            .map(|(k, v)| (k.as_str(), v.clone()))
            .collect();
        if p.props.is_empty() && p.inlines.is_empty() {
            self.empty_tag(depth, "w:p", &attrs);
            return;
        }
        self.open_tag(depth, "w:p", &attrs);
        if !p.props.is_empty() {
            self.write_p_pr(&p.props, depth + 1);
        }
        for inline in &p.inlines {
            self.write_inline(inline, depth + 1);
        }
        self.close_tag(depth, "w:p");
    }

    fn write_p_pr(&mut self, props: &ParagraphProps, depth: usize) {
        self.open_tag(depth, "w:pPr", &[]);
        let d = depth + 1;

        if let Some(ref style) = props.style {
            self.empty_tag(d, "w:pStyle", &[("w:val", style.clone())]);
        }
        self.write_toggle(d, "w:keepNext", props.keep_next);
        self.write_toggle(d, "w:keepLines", props.keep_lines);
        self.write_toggle(d, "w:pageBreakBefore", props.page_break_before);
        if let Some(ref num) = props.num {
            self.open_tag(d, "w:numPr", &[]);
            self.empty_tag(d + 1, "w:ilvl", &[("w:val", num.level.to_string())]);
            self.empty_tag(d + 1, "w:numId", &[("w:val", num.num_id.to_string())]);
            self.close_tag(d, "w:numPr");
        }
        if let Some(ref bdr) = props.borders
            && !bdr.is_empty()
        {
            self.open_tag(d, "w:pBdr", &[]);
            if let Some(ref b) = bdr.top {
                self.write_border(d + 1, "w:top", b);
            }
            if let Some(ref b) = bdr.left {
                self.write_border(d + 1, "w:left", b);
            }
            if let Some(ref b) = bdr.bottom {
                self.write_border(d + 1, "w:bottom", b);
            }
            if let Some(ref b) = bdr.right {
                self.write_border(d + 1, "w:right", b);
            }
            if let Some(ref b) = bdr.between {
                self.write_border(d + 1, "w:between", b);
            }
            if let Some(ref b) = bdr.bar {
                self.write_border(d + 1, "w:bar", b);
            }
            self.close_tag(d, "w:pBdr");
        }
        if let Some(ref shd) = props.shading {
            self.write_shading(d, shd);
        }
        if !props.tabs.is_empty() {
            self.open_tag(d, "w:tabs", &[]);
            for t in &props.tabs {
                let mut a = vec![("w:val", t.val.clone()), ("w:pos", t.pos.to_string())];
                if let Some(ref leader) = t.leader {
                    a.push(("w:leader", leader.clone()));
                }
                self.empty_tag(d + 1, "w:tab", &a);
            }
            self.close_tag(d, "w:tabs");
        }
        self.write_toggle(d, "w:bidi", props.bidi);
        if let Some(ref sp) = props.spacing
            && !sp.is_empty()
        {
            let mut a = Vec::new();
            if let Some(v) = sp.before {
                a.push(("w:before", v.to_string()));
            }
            if let Some(v) = sp.after {
                a.push(("w:after", v.to_string()));
            }
            if let Some(v) = sp.line {
                a.push(("w:line", v.to_string()));
            }
            if let Some(ref r) = sp.line_rule {
                a.push(("w:lineRule", r.to_ooxml().to_string()));
            }
            if let Some(v) = sp.before_autospacing {
                a.push(("w:beforeAutospacing", if v { "1" } else { "0" }.to_string()));
            }
            if let Some(v) = sp.after_autospacing {
                a.push(("w:afterAutospacing", if v { "1" } else { "0" }.to_string()));
            }
            self.empty_tag(d, "w:spacing", &a);
        }
        if let Some(ref ind) = props.indent
            && !ind.is_empty()
        {
            let mut a = Vec::new();
            if let Some(v) = ind.left {
                a.push(("w:left", v.to_string()));
            }
            if let Some(v) = ind.right {
                a.push(("w:right", v.to_string()));
            }
            if let Some(v) = ind.first_line {
                a.push(("w:firstLine", v.to_string()));
            }
            if let Some(v) = ind.hanging {
                a.push(("w:hanging", v.to_string()));
            }
            self.empty_tag(d, "w:ind", &a);
        }
        if let Some(ref align) = props.align {
            self.empty_tag(d, "w:jc", &[("w:val", align.to_ooxml().to_string())]);
        }
        if let Some(lvl) = props.outline_lvl {
            self.empty_tag(d, "w:outlineLvl", &[("w:val", lvl.to_string())]);
        }
        if let Some(ref rpr) = props.rpr
            && !rpr.is_empty()
        {
            self.write_r_pr(rpr, d);
        }
        if let Some(ref sect) = props.sect {
            self.write_sect_pr(sect, d);
        }
        for raw in &props.raw {
            self.raw_line(d, raw);
        }

        self.close_tag(depth, "w:pPr");
    }

    // ------------------------------------------------------------------------
    // Inlines & Runs
    // ------------------------------------------------------------------------

    fn write_inline(&mut self, inline: &Inline, depth: usize) {
        match inline {
            Inline::Run(r) => self.write_run(r, depth),
            Inline::Hyperlink(h) => {
                let mut a = Vec::new();
                if let Some(ref id) = h.id {
                    a.push(("r:id", id.clone()));
                }
                if let Some(ref anchor) = h.anchor {
                    a.push(("w:anchor", anchor.clone()));
                }
                if let Some(ref tip) = h.tooltip {
                    a.push(("w:tooltip", tip.clone()));
                }
                if let Some(hist) = h.history {
                    a.push(("w:history", if hist { "1" } else { "0" }.to_string()));
                }
                if h.inlines.is_empty() {
                    self.empty_tag(depth, "w:hyperlink", &a);
                } else {
                    self.open_tag(depth, "w:hyperlink", &a);
                    for child in &h.inlines {
                        self.write_inline(child, depth + 1);
                    }
                    self.close_tag(depth, "w:hyperlink");
                }
            }
            Inline::SimpleField { instr, inlines } => {
                let a = [("w:instr", instr.clone())];
                if inlines.is_empty() {
                    self.empty_tag(depth, "w:fldSimple", &a);
                } else {
                    self.open_tag(depth, "w:fldSimple", &a);
                    for child in inlines {
                        self.write_inline(child, depth + 1);
                    }
                    self.close_tag(depth, "w:fldSimple");
                }
            }
            Inline::BookmarkStart { id, name } => {
                self.empty_tag(
                    depth,
                    "w:bookmarkStart",
                    &[("w:id", id.clone()), ("w:name", name.clone())],
                );
            }
            Inline::BookmarkEnd { id } => {
                self.empty_tag(depth, "w:bookmarkEnd", &[("w:id", id.clone())]);
            }
            Inline::RawXml(raw) => self.raw_line(depth, raw),
        }
    }

    fn write_run(&mut self, run: &Run, depth: usize) {
        let attrs: Vec<(&str, String)> = run
            .attrs
            .iter()
            .map(|(k, v)| (k.as_str(), v.clone()))
            .collect();
        if run.props.is_empty() && run.items.is_empty() {
            self.empty_tag(depth, "w:r", &attrs);
            return;
        }
        self.open_tag(depth, "w:r", &attrs);
        if !run.props.is_empty() {
            self.write_r_pr(&run.props, depth + 1);
        }
        for item in &run.items {
            self.write_run_item(item, depth + 1);
        }
        self.close_tag(depth, "w:r");
    }

    fn write_run_item(&mut self, item: &RunItem, depth: usize) {
        match item {
            RunItem::Text(text) => {
                if needs_xml_space_preserve(text) {
                    self.text_tag(depth, "w:t", &[("xml:space", "preserve".to_string())], text);
                } else {
                    self.text_tag(depth, "w:t", &[], text);
                }
            }
            RunItem::Break { break_type, clear } => {
                let mut a = Vec::new();
                if let Some(bt) = break_type {
                    a.push(("w:type", bt.to_ooxml().to_string()));
                }
                if let Some(cl) = clear {
                    a.push(("w:clear", cl.clone()));
                }
                self.empty_tag(depth, "w:br", &a);
            }
            RunItem::Tab => self.empty_tag(depth, "w:tab", &[]),
            RunItem::CarriageReturn => self.empty_tag(depth, "w:cr", &[]),
            RunItem::NoBreakHyphen => self.empty_tag(depth, "w:noBreakHyphen", &[]),
            RunItem::SoftHyphen => self.empty_tag(depth, "w:softHyphen", &[]),
            RunItem::Symbol { font, char_code } => {
                self.empty_tag(
                    depth,
                    "w:sym",
                    &[("w:font", font.clone()), ("w:char", char_code.clone())],
                );
            }
            RunItem::FieldChar { char_type, dirty } => {
                let mut a = vec![("w:fldCharType", char_type.clone())];
                if let Some(d) = dirty {
                    a.push(("w:dirty", if *d { "true" } else { "false" }.to_string()));
                }
                self.empty_tag(depth, "w:fldChar", &a);
            }
            RunItem::InstrText(text) => {
                if needs_xml_space_preserve(text) {
                    self.text_tag(
                        depth,
                        "w:instrText",
                        &[("xml:space", "preserve".to_string())],
                        text,
                    );
                } else {
                    self.text_tag(depth, "w:instrText", &[], text);
                }
            }
            RunItem::FootnoteRef { id } => {
                self.empty_tag(depth, "w:footnoteReference", &[("w:id", id.clone())]);
            }
            RunItem::EndnoteRef { id } => {
                self.empty_tag(depth, "w:endnoteReference", &[("w:id", id.clone())]);
            }
            RunItem::Image(img) => self.write_inline_image(img, depth),
            RunItem::RawXml(raw) => self.raw_line(depth, raw),
        }
    }

    fn write_inline_image(&mut self, img: &InlineImage, depth: usize) {
        self.open_tag(depth, "w:drawing", &[]);
        self.open_tag(
            depth + 1,
            "wp:inline",
            &[
                ("distT", "0".to_string()),
                ("distB", "0".to_string()),
                ("distL", "0".to_string()),
                ("distR", "0".to_string()),
            ],
        );
        self.empty_tag(
            depth + 2,
            "wp:extent",
            &[
                ("cx", img.width_emu.to_string()),
                ("cy", img.height_emu.to_string()),
            ],
        );
        let mut doc_pr_attrs = vec![
            ("id", img.doc_pr_id.to_string()),
            ("name", img.name.clone()),
        ];
        if let Some(ref descr) = img.descr {
            doc_pr_attrs.push(("descr", descr.clone()));
        }
        self.empty_tag(depth + 2, "wp:docPr", &doc_pr_attrs);
        self.open_tag(depth + 2, "a:graphic", &[]);
        self.open_tag(depth + 3, "a:graphicData", &[("uri", NS_PIC.to_string())]);
        self.open_tag(depth + 4, "pic:pic", &[]);
        self.open_tag(depth + 5, "pic:nvPicPr", &[]);
        self.empty_tag(
            depth + 6,
            "pic:cNvPr",
            &[("id", "0".to_string()), ("name", img.name.clone())],
        );
        self.empty_tag(depth + 6, "pic:cNvPicPr", &[]);
        self.close_tag(depth + 5, "pic:nvPicPr");
        self.open_tag(depth + 5, "pic:blipFill", &[]);
        self.empty_tag(depth + 6, "a:blip", &[("r:embed", img.rel_id.clone())]);
        self.open_tag(depth + 6, "a:stretch", &[]);
        self.empty_tag(depth + 7, "a:fillRect", &[]);
        self.close_tag(depth + 6, "a:stretch");
        self.close_tag(depth + 5, "pic:blipFill");
        self.open_tag(depth + 5, "pic:spPr", &[]);
        self.open_tag(depth + 6, "a:xfrm", &[]);
        self.empty_tag(
            depth + 7,
            "a:off",
            &[("x", "0".to_string()), ("y", "0".to_string())],
        );
        self.empty_tag(
            depth + 7,
            "a:ext",
            &[
                ("cx", img.width_emu.to_string()),
                ("cy", img.height_emu.to_string()),
            ],
        );
        self.close_tag(depth + 6, "a:xfrm");
        self.open_tag(depth + 6, "a:prstGeom", &[("prst", "rect".to_string())]);
        self.empty_tag(depth + 7, "a:avLst", &[]);
        self.close_tag(depth + 6, "a:prstGeom");
        self.close_tag(depth + 5, "pic:spPr");
        self.close_tag(depth + 4, "pic:pic");
        self.close_tag(depth + 3, "a:graphicData");
        self.close_tag(depth + 2, "a:graphic");
        self.close_tag(depth + 1, "wp:inline");
        self.close_tag(depth, "w:drawing");
    }

    fn write_r_pr(&mut self, props: &RunProps, depth: usize) {
        self.open_tag(depth, "w:rPr", &[]);
        let d = depth + 1;

        if let Some(ref style) = props.style {
            self.empty_tag(d, "w:rStyle", &[("w:val", style.clone())]);
        }
        if let Some(ref fonts) = props.fonts
            && !fonts.is_empty()
        {
            let mut a = Vec::new();
            if let Some(ref v) = fonts.ascii {
                a.push(("w:ascii", v.clone()));
            }
            if let Some(ref v) = fonts.h_ansi {
                a.push(("w:hAnsi", v.clone()));
            }
            if let Some(ref v) = fonts.east_asia {
                a.push(("w:eastAsia", v.clone()));
            }
            if let Some(ref v) = fonts.cs {
                a.push(("w:cs", v.clone()));
            }
            if let Some(ref v) = fonts.hint {
                a.push(("w:hint", v.clone()));
            }
            self.empty_tag(d, "w:rFonts", &a);
        }
        self.write_toggle(d, "w:b", props.bold);
        self.write_toggle(d, "w:bCs", props.bold_cs);
        self.write_toggle(d, "w:i", props.italic);
        self.write_toggle(d, "w:iCs", props.italic_cs);
        self.write_toggle(d, "w:caps", props.caps);
        self.write_toggle(d, "w:smallCaps", props.small_caps);
        self.write_toggle(d, "w:strike", props.strike);
        self.write_toggle(d, "w:dstrike", props.dstrike);
        self.write_toggle(d, "w:vanish", props.vanish);
        if let Some(ref color) = props.color {
            self.empty_tag(d, "w:color", &[("w:val", color.to_ooxml().to_string())]);
        }
        if let Some(sp) = props.spacing {
            self.empty_tag(d, "w:spacing", &[("w:val", sp.to_string())]);
        }
        if let Some(sz) = props.size {
            self.empty_tag(d, "w:sz", &[("w:val", sz.to_string())]);
        }
        if let Some(sz_cs) = props.size_cs {
            self.empty_tag(d, "w:szCs", &[("w:val", sz_cs.to_string())]);
        }
        if let Some(ref hl) = props.highlight {
            self.empty_tag(d, "w:highlight", &[("w:val", hl.clone())]);
        }
        if let Some(ref u) = props.underline {
            let mut a = vec![("w:val", u.val.clone())];
            if let Some(ref c) = u.color {
                a.push(("w:color", c.to_ooxml().to_string()));
            }
            self.empty_tag(d, "w:u", &a);
        }
        if let Some(ref shd) = props.shading {
            self.write_shading(d, shd);
        }
        if let Some(ref va) = props.vert_align {
            self.empty_tag(d, "w:vertAlign", &[("w:val", va.to_ooxml().to_string())]);
        }
        if let Some(ref lang) = props.lang
            && !lang.is_empty()
        {
            let mut a = Vec::new();
            if let Some(ref v) = lang.val {
                a.push(("w:val", v.clone()));
            }
            if let Some(ref v) = lang.east_asia {
                a.push(("w:eastAsia", v.clone()));
            }
            if let Some(ref v) = lang.bidi {
                a.push(("w:bidi", v.clone()));
            }
            self.empty_tag(d, "w:lang", &a);
        }
        for raw in &props.raw {
            self.raw_line(d, raw);
        }

        self.close_tag(depth, "w:rPr");
    }

    // ------------------------------------------------------------------------
    // Tables
    // ------------------------------------------------------------------------

    fn write_table(&mut self, table: &Table, depth: usize) {
        self.open_tag(depth, "w:tbl", &[]);
        let d = depth + 1;

        if !table.props.is_empty() {
            self.write_tbl_pr(&table.props, d);
        }
        if !table.grid_cols.is_empty() {
            self.open_tag(d, "w:tblGrid", &[]);
            for w in &table.grid_cols {
                self.empty_tag(d + 1, "w:gridCol", &[("w:w", w.to_string())]);
            }
            self.close_tag(d, "w:tblGrid");
        }
        for row in &table.rows {
            self.write_table_row(row, d);
        }

        self.close_tag(depth, "w:tbl");
    }

    fn write_tbl_pr(&mut self, props: &TableProps, depth: usize) {
        self.open_tag(depth, "w:tblPr", &[]);
        let d = depth + 1;

        if let Some(ref style) = props.style {
            self.empty_tag(d, "w:tblStyle", &[("w:val", style.clone())]);
        }
        if let Some(ref w) = props.width {
            self.write_table_width(d, "w:tblW", w);
        }
        if let Some(ref align) = props.align {
            self.empty_tag(d, "w:jc", &[("w:val", align.to_ooxml().to_string())]);
        }
        if let Some(ref ind) = props.indent {
            self.write_table_width(d, "w:tblInd", ind);
        }
        if let Some(ref bdr) = props.borders
            && !bdr.is_empty()
        {
            self.open_tag(d, "w:tblBorders", &[]);
            if let Some(ref b) = bdr.top {
                self.write_border(d + 1, "w:top", b);
            }
            if let Some(ref b) = bdr.left {
                self.write_border(d + 1, "w:left", b);
            }
            if let Some(ref b) = bdr.bottom {
                self.write_border(d + 1, "w:bottom", b);
            }
            if let Some(ref b) = bdr.right {
                self.write_border(d + 1, "w:right", b);
            }
            if let Some(ref b) = bdr.inside_h {
                self.write_border(d + 1, "w:insideH", b);
            }
            if let Some(ref b) = bdr.inside_v {
                self.write_border(d + 1, "w:insideV", b);
            }
            self.close_tag(d, "w:tblBorders");
        }
        if let Some(ref shd) = props.shading {
            self.write_shading(d, shd);
        }
        if let Some(ref layout) = props.layout {
            self.empty_tag(d, "w:tblLayout", &[("w:type", layout.clone())]);
        }
        if let Some(ref mar) = props.cell_margins {
            self.write_cell_margins(d, "w:tblCellMar", mar);
        }
        for raw in &props.raw {
            self.raw_line(d, raw);
        }

        self.close_tag(depth, "w:tblPr");
    }

    fn write_table_row(&mut self, row: &TableRow, depth: usize) {
        if row.props.is_empty() && row.cells.is_empty() {
            self.empty_tag(depth, "w:tr", &[]);
            return;
        }
        self.open_tag(depth, "w:tr", &[]);
        let d = depth + 1;

        if !row.props.is_empty() {
            self.open_tag(d, "w:trPr", &[]);
            let pd = d + 1;
            self.write_toggle(pd, "w:cantSplit", row.props.cant_split);
            if let Some(h) = row.props.height {
                let mut a = vec![("w:val", h.to_string())];
                if let Some(ref rule) = row.props.height_rule {
                    a.push(("w:hRule", rule.clone()));
                }
                self.empty_tag(pd, "w:trHeight", &a);
            }
            self.write_toggle(pd, "w:tblHeader", row.props.header);
            for raw in &row.props.raw {
                self.raw_line(pd, raw);
            }
            self.close_tag(d, "w:trPr");
        }

        for cell in &row.cells {
            self.write_table_cell(cell, d);
        }

        self.close_tag(depth, "w:tr");
    }

    fn write_table_cell(&mut self, cell: &TableCell, depth: usize) {
        if cell.props.is_empty() && cell.blocks.is_empty() {
            self.empty_tag(depth, "w:tc", &[]);
            return;
        }
        self.open_tag(depth, "w:tc", &[]);
        let d = depth + 1;

        if !cell.props.is_empty() {
            self.write_tc_pr(&cell.props, d);
        }
        for block in &cell.blocks {
            self.write_block(block, d);
        }

        self.close_tag(depth, "w:tc");
    }

    fn write_tc_pr(&mut self, props: &TableCellProps, depth: usize) {
        self.open_tag(depth, "w:tcPr", &[]);
        let d = depth + 1;

        if let Some(ref w) = props.width {
            self.write_table_width(d, "w:tcW", w);
        }
        if let Some(span) = props.grid_span {
            self.empty_tag(d, "w:gridSpan", &[("w:val", span.to_string())]);
        }
        if let Some(ref vm) = props.v_merge {
            match vm {
                VMerge::Restart => {
                    self.empty_tag(d, "w:vMerge", &[("w:val", "restart".to_string())])
                }
                VMerge::Continue => self.empty_tag(d, "w:vMerge", &[]),
            }
        }
        if let Some(ref bdr) = props.borders
            && !bdr.is_empty()
        {
            self.open_tag(d, "w:tcBorders", &[]);
            if let Some(ref b) = bdr.top {
                self.write_border(d + 1, "w:top", b);
            }
            if let Some(ref b) = bdr.left {
                self.write_border(d + 1, "w:left", b);
            }
            if let Some(ref b) = bdr.bottom {
                self.write_border(d + 1, "w:bottom", b);
            }
            if let Some(ref b) = bdr.right {
                self.write_border(d + 1, "w:right", b);
            }
            if let Some(ref b) = bdr.tl2br {
                self.write_border(d + 1, "w:tl2br", b);
            }
            if let Some(ref b) = bdr.tr2bl {
                self.write_border(d + 1, "w:tr2bl", b);
            }
            self.close_tag(d, "w:tcBorders");
        }
        if let Some(ref shd) = props.shading {
            self.write_shading(d, shd);
        }
        self.write_toggle(d, "w:noWrap", props.no_wrap);
        if let Some(ref mar) = props.margins {
            self.write_cell_margins(d, "w:tcMar", mar);
        }
        if let Some(ref td) = props.text_dir {
            self.empty_tag(d, "w:textDirection", &[("w:val", td.clone())]);
        }
        if let Some(ref va) = props.valign {
            self.empty_tag(d, "w:vAlign", &[("w:val", va.clone())]);
        }
        for raw in &props.raw {
            self.raw_line(d, raw);
        }

        self.close_tag(depth, "w:tcPr");
    }

    // ------------------------------------------------------------------------
    // Section Props
    // ------------------------------------------------------------------------

    fn write_sect_pr(&mut self, props: &SectionProps, depth: usize) {
        if props.is_empty() {
            self.empty_tag(depth, "w:sectPr", &[]);
            return;
        }
        self.open_tag(depth, "w:sectPr", &[]);
        let d = depth + 1;

        for hr in &props.header_refs {
            self.empty_tag(
                d,
                "w:headerReference",
                &[("w:type", hr.ref_type.clone()), ("r:id", hr.rel_id.clone())],
            );
        }
        for fr in &props.footer_refs {
            self.empty_tag(
                d,
                "w:footerReference",
                &[("w:type", fr.ref_type.clone()), ("r:id", fr.rel_id.clone())],
            );
        }
        if let Some(ref st) = props.section_type {
            self.empty_tag(d, "w:type", &[("w:val", st.clone())]);
        }
        if props.page_width.is_some() || props.page_height.is_some() || props.orient.is_some() {
            let mut a = Vec::new();
            if let Some(w) = props.page_width {
                a.push(("w:w", w.to_string()));
            }
            if let Some(h) = props.page_height {
                a.push(("w:h", h.to_string()));
            }
            if let Some(ref o) = props.orient {
                a.push(("w:orient", o.clone()));
            }
            self.empty_tag(d, "w:pgSz", &a);
        }
        if let Some(ref m) = props.margins
            && !m.is_empty()
        {
            let mut a = Vec::new();
            if let Some(v) = m.top {
                a.push(("w:top", v.to_string()));
            }
            if let Some(v) = m.right {
                a.push(("w:right", v.to_string()));
            }
            if let Some(v) = m.bottom {
                a.push(("w:bottom", v.to_string()));
            }
            if let Some(v) = m.left {
                a.push(("w:left", v.to_string()));
            }
            if let Some(v) = m.header {
                a.push(("w:header", v.to_string()));
            }
            if let Some(v) = m.footer {
                a.push(("w:footer", v.to_string()));
            }
            if let Some(v) = m.gutter {
                a.push(("w:gutter", v.to_string()));
            }
            self.empty_tag(d, "w:pgMar", &a);
        }
        if let Some(ref cols) = props.cols {
            let mut a = Vec::new();
            if let Some(n) = cols.num {
                a.push(("w:num", n.to_string()));
            }
            if let Some(sp) = cols.space {
                a.push(("w:space", sp.to_string()));
            }
            if let Some(sep) = cols.sep {
                a.push(("w:sep", if sep { "1" } else { "0" }.to_string()));
            }
            self.empty_tag(d, "w:cols", &a);
        }
        self.write_toggle(d, "w:titlePg", props.title_page);
        for raw in &props.raw {
            self.raw_line(d, raw);
        }

        self.close_tag(depth, "w:sectPr");
    }

    // ------------------------------------------------------------------------
    // Shared Primitives
    // ------------------------------------------------------------------------

    fn write_table_width(&mut self, depth: usize, tag: &str, w: &TableWidth) {
        match w {
            TableWidth::Dxa(v) => self.empty_tag(
                depth,
                tag,
                &[("w:w", v.to_string()), ("w:type", "dxa".to_string())],
            ),
            TableWidth::Pct(v) => self.empty_tag(
                depth,
                tag,
                &[("w:w", v.to_string()), ("w:type", "pct".to_string())],
            ),
            TableWidth::Auto => self.empty_tag(
                depth,
                tag,
                &[("w:w", "0".to_string()), ("w:type", "auto".to_string())],
            ),
            TableWidth::Nil => self.empty_tag(
                depth,
                tag,
                &[("w:w", "0".to_string()), ("w:type", "nil".to_string())],
            ),
        }
    }

    fn write_border(&mut self, depth: usize, tag: &str, b: &Border) {
        let mut a = vec![("w:val", b.style.clone())];
        if let Some(sz) = b.size {
            a.push(("w:sz", sz.to_string()));
        }
        if let Some(sp) = b.space {
            a.push(("w:space", sp.to_string()));
        }
        if let Some(ref c) = b.color {
            a.push(("w:color", c.to_ooxml().to_string()));
        }
        self.empty_tag(depth, tag, &a);
    }

    fn write_shading(&mut self, depth: usize, shd: &Shading) {
        let mut a = vec![("w:val", shd.val.clone())];
        if let Some(ref c) = shd.color {
            a.push(("w:color", c.to_ooxml().to_string()));
        }
        if let Some(ref f) = shd.fill {
            a.push(("w:fill", f.to_ooxml().to_string()));
        }
        self.empty_tag(depth, "w:shd", &a);
    }

    fn write_cell_margins(&mut self, depth: usize, tag: &str, m: &CellMargins) {
        if m.is_empty() {
            return;
        }
        self.open_tag(depth, tag, &[]);
        for (name, val) in [
            ("w:top", m.top),
            ("w:left", m.left),
            ("w:bottom", m.bottom),
            ("w:right", m.right),
        ] {
            if let Some(v) = val {
                self.empty_tag(
                    depth + 1,
                    name,
                    &[("w:w", v.to_string()), ("w:type", "dxa".to_string())],
                );
            }
        }
        self.close_tag(depth, tag);
    }
}

fn needs_xml_space_preserve(s: &str) -> bool {
    if s.is_empty() {
        return false;
    }
    let first = s.chars().next().unwrap();
    let last = s.chars().last().unwrap();
    first.is_whitespace()
        || last.is_whitespace()
        || s.contains("  ")
        || s.contains('\t')
        || s.contains('\n')
        || s.contains('\r')
}

//! OOXML style inheritance resolver (`styles.xml`: `docDefaults -> Normal -> basedOn -> pPr/rPr`).

use std::collections::{BTreeMap, HashMap, HashSet};

use roxmltree::Node;

use crate::core::color::normalize_hex_color;
use crate::core::units::{half_pt_to_pt, round2, twips_to_pt};
use crate::ir::{HAlign, ParaStyle, ResolvedStyleDef, RunStyle, StyleCatalog, VertAlign};

use super::numbering::{NumberingLevel, load_numbering};
use super::package::DocxPackage;
use super::theme::{ThemeInfo, load_theme};
use super::xml::{attr, child, parse_ooxml_bool};

#[derive(Debug, Default, Clone)]
pub struct RawStyleDef {
    pub id: String,
    pub style_type: String, // "paragraph" | "character" | "table" | "numbering"
    pub name: Option<String>,
    pub based_on: Option<String>,
    pub is_default: bool,
    pub p_style: ParaStyle,
    pub r_style: RunStyle,
}

#[derive(Debug, Default)]
pub struct StyleResolver {
    pub theme: ThemeInfo,
    pub doc_default_r: RunStyle,
    pub doc_default_p: ParaStyle,
    pub default_para_style_id: Option<String>,
    pub styles: HashMap<String, RawStyleDef>,
    /// numId -> (ilvl -> NumberingLevel)
    pub numbering: HashMap<String, HashMap<u8, NumberingLevel>>,
}

impl StyleResolver {
    pub fn from_package(pkg: &DocxPackage) -> Self {
        let mut resolver = Self {
            theme: load_theme(pkg),
            numbering: load_numbering(pkg),
            ..Self::default()
        };
        resolver.load_styles(pkg);
        resolver
    }

    /// Export a pre-resolved XML-free `StyleCatalog` for the `analyze/` layer.
    pub fn to_catalog(&self) -> StyleCatalog {
        let mut named_styles = BTreeMap::new();
        for (id, def) in &self.styles {
            named_styles.insert(
                id.clone(),
                ResolvedStyleDef {
                    id: id.clone(),
                    name: def.name.clone().unwrap_or_else(|| id.clone()),
                    effective_run: self.resolve_run(Some(id), None, None, None),
                    effective_para: self.resolve_para(Some(id), None),
                },
            );
        }
        StyleCatalog {
            theme_colors: self.theme.colors.clone(),
            doc_default_run: self.doc_default_r.clone(),
            named_styles,
        }
    }

    fn load_styles(&mut self, pkg: &DocxPackage) {
        let Some(xml) = pkg.read_text("word/styles.xml") else {
            return;
        };
        let Ok(doc) = roxmltree::Document::parse(xml) else {
            return;
        };

        if let Some(defaults) = doc
            .descendants()
            .find(|n| n.is_element() && n.tag_name().name() == "docDefaults")
        {
            if let Some(rpr_def) = child(defaults, "rPrDefault").and_then(|n| child(n, "rPr")) {
                self.doc_default_r = self.parse_rpr(rpr_def);
            }
            if let Some(ppr_def) = child(defaults, "pPrDefault").and_then(|n| child(n, "pPr")) {
                self.doc_default_p = self.parse_ppr(ppr_def);
            }
        }

        if self.doc_default_r.size_pt.is_none() {
            self.doc_default_r.size_pt = Some(10.5);
        }

        for node in doc
            .descendants()
            .filter(|n| n.is_element() && n.tag_name().name() == "style")
        {
            let Some(id) = attr(node, "styleId") else {
                continue;
            };
            let style_type = attr(node, "type").unwrap_or("paragraph").to_string();
            let is_default = attr(node, "default")
                .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                .unwrap_or(false);
            let name = child(node, "name")
                .and_then(|n| attr(n, "val"))
                .map(str::to_string);
            let based_on = child(node, "basedOn")
                .and_then(|n| attr(n, "val"))
                .map(str::to_string);
            let p_style = child(node, "pPr")
                .map(|n| self.parse_ppr(n))
                .unwrap_or_default();
            let r_style = child(node, "rPr")
                .map(|n| self.parse_rpr(n))
                .unwrap_or_default();

            if is_default && style_type == "paragraph" {
                self.default_para_style_id = Some(id.to_string());
            }

            self.styles.insert(
                id.to_string(),
                RawStyleDef {
                    id: id.to_string(),
                    style_type,
                    name,
                    based_on,
                    is_default,
                    p_style,
                    r_style,
                },
            );
        }
    }

    pub fn parse_rpr(&self, rpr: Node<'_, '_>) -> RunStyle {
        let mut s = RunStyle::default();

        if let Some(rfonts) = child(rpr, "rFonts") {
            s.font_ascii = attr(rfonts, "ascii")
                .or_else(|| attr(rfonts, "hAnsi"))
                .map(str::to_string)
                .or_else(|| {
                    attr(rfonts, "asciiTheme")
                        .or_else(|| attr(rfonts, "hAnsiTheme"))
                        .and_then(|t| self.theme.resolve_theme_font(t))
                });
            s.font_east_asia = attr(rfonts, "eastAsia")
                .map(str::to_string)
                .or_else(|| {
                    attr(rfonts, "eastAsiaTheme").and_then(|t| self.theme.resolve_theme_font(t))
                });
        }

        if let Some(sz) = child(rpr, "sz").and_then(|n| attr(n, "val")) {
            s.size_pt = half_pt_to_pt(sz).map(round2);
        }
        if let Some(b) = child(rpr, "b") {
            s.bold = Some(parse_ooxml_bool(b));
        }
        if let Some(i) = child(rpr, "i") {
            s.italic = Some(parse_ooxml_bool(i));
        }
        if let Some(u) = child(rpr, "u") {
            let val = attr(u, "val").unwrap_or("single");
            s.underline = Some(!val.eq_ignore_ascii_case("none"));
        }
        if let Some(st) = child(rpr, "strike").or_else(|| child(rpr, "dstrike")) {
            s.strike = Some(parse_ooxml_bool(st));
        }
        if let Some(sc) = child(rpr, "smallCaps") {
            s.small_caps = Some(parse_ooxml_bool(sc));
        }
        if let Some(va) = child(rpr, "vertAlign").and_then(|n| attr(n, "val")) {
            s.vert_align = Some(match va {
                "superscript" => VertAlign::Superscript,
                "subscript" => VertAlign::Subscript,
                _ => VertAlign::Baseline,
            });
        }
        if let Some(color) = child(rpr, "color") {
            if let Some(tc) = attr(color, "themeColor") {
                s.color_hex = self.theme.resolve_color(
                    tc,
                    attr(color, "themeTint"),
                    attr(color, "themeShade"),
                );
            }
            if s.color_hex.is_none()
                && let Some(val) = attr(color, "val")
            {
                s.color_hex = normalize_hex_color(val);
            }
        }
        if let Some(hl) = child(rpr, "highlight").and_then(|n| attr(n, "val"))
            && !hl.eq_ignore_ascii_case("none")
        {
            s.highlight = Some(hl.to_string());
        }
        if let Some(shd) = child(rpr, "shd")
            && let Some(fill) = attr(shd, "fill").and_then(normalize_hex_color)
            && fill != "#FFFFFF"
        {
            s.shading_hex = Some(fill);
        }

        s
    }

    pub fn parse_ppr(&self, ppr: Node<'_, '_>) -> ParaStyle {
        let mut s = ParaStyle::default();

        if let Some(jc) = child(ppr, "jc").and_then(|n| attr(n, "val")) {
            s.align = HAlign::from_word_jc(jc);
        }

        if let Some(sp) = child(ppr, "spacing") {
            if let Some(before) = attr(sp, "before").and_then(twips_to_pt) {
                s.space_before_pt = Some(round2(before));
            }
            if let Some(after) = attr(sp, "after").and_then(twips_to_pt) {
                s.space_after_pt = Some(round2(after));
            }
            if let Some(line) = attr(sp, "line").and_then(|v| v.parse::<f32>().ok()) {
                let rule = attr(sp, "lineRule").unwrap_or("auto");
                if rule == "auto" {
                    s.line_spacing_mult = Some(round2(line / 240.0));
                } else {
                    s.line_spacing_exact_pt = Some(round2(line / 20.0));
                }
            }
        }

        if let Some(ind) = child(ppr, "ind") {
            if let Some(v) = attr(ind, "firstLineChars").and_then(|x| x.parse::<f32>().ok()) {
                s.first_line_chars = Some(round2(v / 100.0));
            }
            if let Some(v) = attr(ind, "firstLine").and_then(twips_to_pt) {
                s.first_line_indent_pt = Some(round2(v));
            }
            if let Some(v) = attr(ind, "left")
                .or_else(|| attr(ind, "start"))
                .and_then(twips_to_pt)
            {
                s.left_indent_pt = Some(round2(v));
            }
            if let Some(v) = attr(ind, "right")
                .or_else(|| attr(ind, "end"))
                .and_then(twips_to_pt)
            {
                s.right_indent_pt = Some(round2(v));
            }
            if let Some(v) = attr(ind, "hanging").and_then(twips_to_pt) {
                s.hanging_indent_pt = Some(round2(v));
            }
        }

        if let Some(lvl) = child(ppr, "outlineLvl")
            .and_then(|n| attr(n, "val"))
            .and_then(|v| v.parse::<u8>().ok())
            && lvl < 9
        {
            s.outline_level = Some(lvl);
        }

        if let Some(num_pr) = child(ppr, "numPr") {
            if let Some(nid) = child(num_pr, "numId").and_then(|n| attr(n, "val"))
                && nid != "0"
            {
                s.num_id = Some(nid.to_string());
            }
            if let Some(ilvl) = child(num_pr, "ilvl")
                .and_then(|n| attr(n, "val"))
                .and_then(|v| v.parse::<u8>().ok())
            {
                s.num_ilvl = Some(ilvl);
            }
        }

        if let Some(kn) = child(ppr, "keepNext") {
            s.keep_next = Some(parse_ooxml_bool(kn));
        }
        if let Some(pb) = child(ppr, "pageBreakBefore") {
            s.page_break_before = Some(parse_ooxml_bool(pb));
        }
        if let Some(shd) = child(ppr, "shd")
            && let Some(fill) = attr(shd, "fill").and_then(normalize_hex_color)
            && fill != "#FFFFFF"
        {
            s.shading_hex = Some(fill);
        }

        if let Some(pbdr) = child(ppr, "pBdr") {
            let has_side = |side: &str| {
                child(pbdr, side)
                    .and_then(|n| attr(n, "val"))
                    .map(|v| !matches!(v, "none" | "nil"))
                    .unwrap_or(false)
            };
            let bottom = has_side("bottom");
            let top = has_side("top");
            let left = has_side("left");
            let right = has_side("right");
            if bottom {
                s.has_bottom_border = Some(true);
            }
            if top && bottom && left && right {
                s.has_box_border = Some(true);
            }
        }

        s
    }

    pub fn resolve_para(&self, style_id: Option<&str>, direct_ppr: Option<&ParaStyle>) -> ParaStyle {
        let mut acc = self.doc_default_p.clone();
        let target_id = style_id.or(self.default_para_style_id.as_deref());
        if let Some(id) = target_id {
            let mut visited = HashSet::new();
            self.apply_para_chain(id, &mut acc, &mut visited);
        }
        if let Some(direct) = direct_ppr {
            acc.overlay(direct);
        }
        acc
    }

    pub fn resolve_run(
        &self,
        para_style_id: Option<&str>,
        char_style_id: Option<&str>,
        para_rpr: Option<&RunStyle>,
        direct_rpr: Option<&RunStyle>,
    ) -> RunStyle {
        let mut acc = self.doc_default_r.clone();
        let target_p = para_style_id.or(self.default_para_style_id.as_deref());
        if let Some(pid) = target_p {
            let mut visited = HashSet::new();
            self.apply_run_chain(pid, &mut acc, &mut visited);
        }
        if let Some(pr) = para_rpr {
            acc.overlay(pr);
        }
        if let Some(cid) = char_style_id {
            let mut visited = HashSet::new();
            self.apply_run_chain(cid, &mut acc, &mut visited);
        }
        if let Some(dr) = direct_rpr {
            acc.overlay(dr);
        }
        acc
    }

    fn apply_para_chain(&self, id: &str, acc: &mut ParaStyle, visited: &mut HashSet<String>) {
        if !visited.insert(id.to_string()) {
            return;
        }
        if let Some(def) = self.styles.get(id) {
            if let Some(parent) = &def.based_on {
                self.apply_para_chain(parent, acc, visited);
            }
            acc.overlay(&def.p_style);
        }
    }

    fn apply_run_chain(&self, id: &str, acc: &mut RunStyle, visited: &mut HashSet<String>) {
        if !visited.insert(id.to_string()) {
            return;
        }
        if let Some(def) = self.styles.get(id) {
            if let Some(parent) = &def.based_on {
                self.apply_run_chain(parent, acc, visited);
            }
            acc.overlay(&def.r_style);
        }
    }

    pub fn style_name(&self, style_id: &str) -> Option<&str> {
        self.styles.get(style_id).and_then(|s| s.name.as_deref())
    }

    pub fn detect_heading_level(
        &self,
        style_id: Option<&str>,
        resolved_para: &ParaStyle,
    ) -> Option<u8> {
        if let Some(ol) = resolved_para.outline_level {
            return Some((ol + 1).min(6));
        }
        let sid = style_id?;
        if let Some(lvl) = parse_heading_name(sid) {
            return Some(lvl);
        }
        if let Some(name) = self.style_name(sid)
            && let Some(lvl) = parse_heading_name(name)
        {
            return Some(lvl);
        }
        None
    }

    pub fn lookup_numbering(&self, num_id: &str, ilvl: u8) -> Option<&NumberingLevel> {
        self.numbering.get(num_id).and_then(|m| m.get(&ilvl))
    }
}

fn parse_heading_name(raw: &str) -> Option<u8> {
    let trimmed = raw.trim();
    let low = trimmed.to_ascii_lowercase();
    if low == "title" || trimmed == "标题" {
        return Some(1);
    }
    for prefix in ["heading ", "heading", "标题 ", "标题"] {
        if let Some(rest) = low.strip_prefix(prefix)
            && let Ok(n) = rest.trim().parse::<u8>()
            && (1..=9).contains(&n)
        {
            return Some(n.min(6));
        }
        if let Some(rest) = trimmed.strip_prefix(prefix)
            && let Ok(n) = rest.trim().parse::<u8>()
            && (1..=9).contains(&n)
        {
            return Some(n.min(6));
        }
    }
    None
}

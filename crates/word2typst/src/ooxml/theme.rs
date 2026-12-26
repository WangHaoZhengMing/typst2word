//! OOXML `theme1.xml` color & font resolver and unified DrawingML color resolver.

use std::collections::BTreeMap;

use roxmltree::Node;

use crate::core::color::{
    apply_drawing_tint_shade, apply_tint_shade, normalize_hex_color, preset_color_hex,
};

use super::package::DocxPackage;
use super::xml::{attr, child};

#[derive(Debug, Default, Clone)]
pub struct ThemeInfo {
    pub colors: BTreeMap<String, String>, // scheme name -> "#RRGGBB"
    pub major_latin: Option<String>,
    pub minor_latin: Option<String>,
    pub major_east_asia: Option<String>,
    pub minor_east_asia: Option<String>,
}

impl ThemeInfo {
    pub fn resolve_color(
        &self,
        theme_color: &str,
        tint: Option<&str>,
        shade: Option<&str>,
    ) -> Option<String> {
        let key = match theme_color {
            "dark1" | "text1" => "dk1",
            "light1" | "background1" => "lt1",
            "dark2" | "text2" => "dk2",
            "light2" | "background2" => "lt2",
            "hyperlink" => "hlink",
            "followedHyperlink" => "folHlink",
            other => other,
        };
        let base = self.colors.get(key)?;
        Some(apply_tint_shade(base, tint, shade))
    }

    pub fn resolve_theme_font(&self, theme_font: &str) -> Option<String> {
        match theme_font {
            "majorHAnsi" | "majorAscii" | "majorBidi" => self.major_latin.clone(),
            "minorHAnsi" | "minorAscii" | "minorBidi" => self.minor_latin.clone(),
            "majorEastAsia" => self.major_east_asia.clone().or_else(|| self.major_latin.clone()),
            "minorEastAsia" => self.minor_east_asia.clone().or_else(|| self.minor_latin.clone()),
            _ => None,
        }
    }
}

pub fn load_theme(pkg: &DocxPackage) -> ThemeInfo {
    let mut theme = ThemeInfo::default();
    let doc_rels = pkg.read_rels_for_part("word/document.xml");
    let theme_path = doc_rels
        .values()
        .find(|r| r.rel_type.ends_with("/theme"))
        .map(|r| r.target.clone())
        .unwrap_or_else(|| "word/theme/theme1.xml".to_string());

    let Some(xml) = pkg.read_text(&theme_path) else {
        return theme;
    };
    let Ok(doc) = roxmltree::Document::parse(xml) else {
        return theme;
    };

    if let Some(clr_scheme) = doc
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "clrScheme")
    {
        for entry in clr_scheme.children().filter(|n| n.is_element()) {
            let name = entry.tag_name().name().to_string();
            let hex = entry
                .children()
                .find(|c| c.is_element())
                .and_then(|c| match c.tag_name().name() {
                    "srgbClr" => attr(c, "val").and_then(normalize_hex_color),
                    "sysClr" => attr(c, "lastClr")
                        .or_else(|| attr(c, "val"))
                        .and_then(normalize_hex_color),
                    _ => None,
                });
            if let Some(h) = hex {
                theme.colors.insert(name, h);
            }
        }
    }

    if let Some(font_scheme) = doc
        .descendants()
        .find(|n| n.is_element() && n.tag_name().name() == "fontScheme")
    {
        if let Some(major) = child(font_scheme, "majorFont") {
            theme.major_latin = extract_theme_latin(major);
            theme.major_east_asia = extract_theme_east_asia(major);
        }
        if let Some(minor) = child(font_scheme, "minorFont") {
            theme.minor_latin = extract_theme_latin(minor);
            theme.minor_east_asia = extract_theme_east_asia(minor);
        }
    }

    theme
}

/// Resolve DrawingML color children (`<a:srgbClr>`, `<a:schemeClr>`, `<a:sysClr>`, `<a:prstClr>`)
/// together with optional `<a:alpha>`, `<a:tint>`, and `<a:shade>` modifiers.
pub fn resolve_drawing_color(
    container: Node<'_, '_>,
    theme: &ThemeInfo,
) -> Option<(String, Option<f32>)> {
    for c in container.children().filter(|n| n.is_element()) {
        let base_hex = match c.tag_name().name() {
            "srgbClr" => attr(c, "val").and_then(normalize_hex_color),
            "schemeClr" => attr(c, "val").and_then(|v| theme.resolve_color(v, None, None)),
            "sysClr" => attr(c, "lastClr")
                .or_else(|| attr(c, "val"))
                .and_then(normalize_hex_color),
            "prstClr" => attr(c, "val").and_then(preset_color_hex).map(str::to_string),
            _ => None,
        };

        if let Some(base) = base_hex {
            let alpha = child(c, "alpha")
                .and_then(|a| attr(a, "val"))
                .and_then(|v| v.parse::<f32>().ok())
                .map(|a| (a / 100000.0).clamp(0.0, 1.0))
                .filter(|&a| a < 0.999);

            let tint_100k = child(c, "tint")
                .and_then(|n| attr(n, "val"))
                .and_then(|v| v.parse::<f32>().ok());
            let shade_100k = child(c, "shade")
                .and_then(|n| attr(n, "val"))
                .and_then(|v| v.parse::<f32>().ok());

            let hex = apply_drawing_tint_shade(&base, tint_100k, shade_100k);
            return Some((hex, alpha));
        }
    }
    None
}

fn extract_theme_latin(node: Node<'_, '_>) -> Option<String> {
    child(node, "latin")
        .and_then(|n| attr(n, "typeface"))
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn extract_theme_east_asia(node: Node<'_, '_>) -> Option<String> {
    if let Some(ea) = child(node, "ea")
        .and_then(|n| attr(n, "typeface"))
        .filter(|s| !s.is_empty())
    {
        return Some(ea.to_string());
    }
    for f in node
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == "font")
    {
        if matches!(attr(f, "script"), Some("Hans" | "Hant" | "Jpan"))
            && let Some(tf) = attr(f, "typeface").filter(|s| !s.is_empty())
        {
            return Some(tf.to_string());
        }
    }
    None
}

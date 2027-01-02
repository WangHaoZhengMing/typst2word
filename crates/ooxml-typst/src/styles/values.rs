//! Resolve properties from least to most specific, retaining the XML evidence.
use super::{DEFAULT, Layer, Properties, Styles, assign, on};
use crate::xml::dom::XmlElement;
use crate::xml::parser::{parse_p_pr, parse_r_pr};
use serde_json::{Value, json};

fn units(raw: &str, parsed: Option<i64>, divisor: u16, suffix: &str) -> String {
    let Some(n) = parsed.or_else(|| raw.trim().parse().ok()) else {
        return raw.to_owned(); // Qualified lengths, e.g. "12pt".
    };
    let value = n as f64 / f64::from(divisor);
    // Six significant digits, including fractional multiples of single spacing.
    let scientific = format!("{value:.5e}");
    let (mantissa, exponent) = scientific.split_once('e').unwrap();
    let exponent = exponent.parse::<i32>().unwrap();
    if exponent >= 6 {
        return format!(
            "{}e+{exponent:02}{suffix}",
            mantissa.trim_end_matches('0').trim_end_matches('.')
        );
    }
    let digits = (5 - exponent) as usize;
    let mut result = format!("{value:.digits$}");
    if digits > 0 {
        result.truncate(result.trim_end_matches('0').trim_end_matches('.').len());
    }
    result.push_str(suffix);
    result
}

fn implicit(value: &str) -> Value {
    json!({"value": value, "source": DEFAULT})
}

pub(super) fn paragraph_values(layers: &[Layer<'_>]) -> Properties {
    let mut out = Properties::new();
    for name in ["keepNext", "keepLines", "pageBreakBefore"] {
        out.insert(name.into(), implicit("false"));
    }
    let mut spacing = Properties::new();
    for (src, pr) in layers {
        let props = parse_p_pr(pr).unwrap_or_default();
        for (name, flag) in [
            ("keepNext", props.keep_next),
            ("keepLines", props.keep_lines),
            ("pageBreakBefore", props.page_break_before),
            ("widowControl", None),
            ("contextualSpacing", None),
            ("snapToGrid", None),
            ("autoSpaceDE", None),
            ("autoSpaceDN", None),
        ] {
            if let Some(node) = pr.find_child_local(name) {
                let raw = node.w_attr("val").unwrap_or("1");
                // Also accept "no", which the round-trip parser treats as unknown.
                let enabled = flag.unwrap_or_else(|| on(raw)) && !raw.eq_ignore_ascii_case("no");
                assign(&mut out, name, if enabled { "true" } else { "false" }, src);
            }
        }
        // Spacing inherits per attribute. Preserve raw lexical values (including
        // beforeLines/afterLines, which the typed AST does not represent).
        if let Some(sp) = pr.find_child_local("spacing") {
            for (key, raw) in &sp.attrs {
                assign(&mut spacing, key.rsplit(':').next().unwrap(), raw, src);
            }
        }
    }
    for side in ["before", "after"] {
        let auto = format!("{side}Autospacing");
        let lines = format!("{side}Lines");
        let item = if let Some(mut item) = spacing.remove(&auto)
            && on(item["value"].as_str().unwrap())
        {
            item["value"] = "auto".into();
            item["attribute"] = auto.into();
            item
        } else if let Some(mut item) = spacing.remove(&lines) {
            item["value"] = units(item["value"].as_str().unwrap(), None, 100, " lines").into();
            item["attribute"] = lines.into();
            item
        } else {
            let mut item = spacing.remove(side).unwrap_or_else(|| implicit("0"));
            item["value"] = units(item["value"].as_str().unwrap(), None, 20, "pt").into();
            item
        };
        out.insert(side.into(), item);
    }
    let rule = spacing
        .remove("lineRule")
        .unwrap_or_else(|| implicit("auto"));
    let auto = rule["value"] == "auto";
    let mut line = spacing
        .remove("line")
        .or_else(|| auto.then(|| implicit("240")));
    if let Some(line) = &mut line {
        let (scale, suffix) = if auto { (240, "x") } else { (20, "pt") };
        line["raw"] = line["value"].take();
        line["value"] = units(line["raw"].as_str().unwrap(), None, scale, suffix).into();
    }
    out.insert("lineRule".into(), rule);
    out.insert(
        "line".into(),
        line.unwrap_or_else(|| implicit("unspecified")),
    );
    out
}

fn script(language: &str) -> Option<&'static str> {
    let lang = language.to_ascii_lowercase();
    Some(match lang.split('-').next()? {
        "ja" => "Jpan",
        "ko" => "Hang",
        "ar" | "fa" => "Arab",
        "he" => "Hebr",
        "th" => "Thai",
        "hi" => "Deva",
        "zh" if ["hant", "-hk", "-tw", "-mo"]
            .iter()
            .any(|part| lang.contains(part)) =>
        {
            "Hant"
        }
        "zh" => "Hans",
        _ => return None,
    })
}

fn theme_font<'a>(theme: &'a XmlElement, token: &str, language: &str) -> Option<&'a str> {
    let group = if token.starts_with("major") {
        "majorFont"
    } else {
        "minorFont"
    };
    let scheme = theme.find_child_local(group)?;
    let slot = if token.ends_with("EastAsia") {
        "ea"
    } else if token.ends_with("Bidi") {
        "cs"
    } else {
        "latin"
    };
    let face = |node: &'a XmlElement| node.attr("typeface").filter(|s| !s.is_empty());
    scheme.find_child_local(slot).and_then(face).or_else(|| {
        // Word themes frequently leave ea/cs empty and supply per-script faces.
        let script = script(language)?;
        scheme
            .child_elements()
            .filter(|node| node.local_name() == "font" && node.attr("script") == Some(script))
            .find_map(face)
    })
}

fn font_metadata(table: &XmlElement, name: &str, item: &mut Value) {
    let name = name.to_lowercase();
    let Some(font) = table.child_elements().find(|node| {
        node.local_name() == "font"
            && node
                .w_attr("name")
                .is_some_and(|s| s.to_lowercase() == name)
    }) else {
        return;
    };
    let alt = font
        .find_child_local("altName")
        .and_then(|n| n.w_attr("val"))
        .filter(|v| !v.is_empty());
    let embedded: Vec<_> = ["Regular", "Bold", "Italic", "BoldItalic"]
        .into_iter()
        .filter(|style| font.find_child_local(&format!("embed{style}")).is_some())
        .collect();
    if alt.is_some() || !embedded.is_empty() {
        item["metadata_source"] = "fontTable.xml".into();
    }
    if let Some(alt) = alt {
        item["alternate"] = alt.into();
    }
    if !embedded.is_empty() {
        item["embedded"] = json!(embedded);
    }
}

pub(super) fn run_values(styles: &Styles<'_>, layers: &[Layer<'_>]) -> Properties {
    let mut out = Properties::new();
    out.insert("spacing".into(), implicit("0pt"));
    // Resolve the final language before applying even the earliest theme fonts.
    let language = |key: &str| {
        let get = |lang: &XmlElement| {
            lang.w_attr(key)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };
        styles
            .theme_lang
            .and_then(get)
            .or_else(|| {
                layers
                    .iter()
                    .rev()
                    .find_map(|(_, pr)| pr.find_child_local("lang").and_then(get))
            })
            .unwrap_or_else(|| "unknown language".into())
    };
    for (src, pr) in layers {
        let props = parse_r_pr(pr).unwrap_or_default();
        for (tag, value, scale) in [
            ("spacing", props.spacing, 20),
            ("sz", props.size.map(i64::from), 2),
            ("szCs", props.size_cs.map(i64::from), 2),
            ("kern", None, 2),
        ] {
            if let Some(raw) = pr.find_child_local(tag).and_then(|n| n.w_attr("val")) {
                let length = units(raw, value, scale, "pt");
                assign(&mut out, tag, &length, src);
                out[tag]["raw"] = raw.into();
            }
        }
        let Some(node) = pr.find_child_local("rFonts") else {
            continue;
        };
        let fonts = props.fonts.unwrap_or_default();
        for (slot, face, lang) in [
            ("ascii", fonts.ascii, "val"),
            ("hAnsi", fonts.h_ansi, "val"),
            ("eastAsia", fonts.east_asia, "eastAsia"),
            ("cs", fonts.cs, "bidi"),
        ] {
            let theme = node
                .w_attr(&format!("{slot}Theme"))
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    if slot == "cs" {
                        node.w_attr("cstheme").filter(|s| !s.is_empty())
                    } else {
                        None
                    }
                });
            let unresolved;
            let face = if let Some(token) = theme {
                let language = language(lang);
                if let Some(face) = styles.theme.and_then(|t| theme_font(t, token, &language)) {
                    face
                } else {
                    styles.warn(format!("Unresolved theme font {token} ({language})"));
                    unresolved = format!("[{token}]");
                    &unresolved
                }
            } else {
                face.as_deref()
                    .or_else(|| node.w_attr(slot))
                    .unwrap_or_default()
            };
            if face.is_empty() {
                continue;
            }
            let key = format!("font.{slot}");
            assign(&mut out, &key, face, src);
            if let Some(token) = theme {
                out[&key]["theme"] = token.into();
            }
            if let Some(table) = styles.font_table {
                font_metadata(table, face, &mut out[&key]);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml::dom::parse_xml_elements;

    #[test]
    fn single_spacing_is_implicit_only_for_auto() {
        let defaults = paragraph_values(&[]);
        assert_eq!(defaults["line"]["value"], "1x");
        assert_eq!(defaults["line"]["raw"], "240");
        assert_eq!(defaults["before"]["value"], "0pt");
        let xml = parse_xml_elements(
            r#"<w:pPr><w:spacing w:lineRule="exact" w:beforeAutospacing="1" w:beforeLines="200"/></w:pPr>"#,
        ).unwrap();
        let p = paragraph_values(&[("direct".into(), &xml[0])]);
        assert_eq!(p["line"], implicit("unspecified"));
        assert_eq!(p["before"]["value"], "auto");
    }

    #[test]
    fn spacing_inherits_individual_attributes_and_preserves_history() {
        let layers = parse_xml_elements(
            r#"
            <w:pPr><w:keepNext/><w:spacing w:line="240" w:beforeLines="125" w:after="3pt"/></w:pPr>
            <w:pPr><w:keepNext w:val="0"/><w:spacing w:line="250" w:before="100"/></w:pPr>
        "#,
        )
        .unwrap();
        let p = paragraph_values(&[("base".into(), &layers[0]), ("direct".into(), &layers[1])]);
        assert_eq!(p["keepNext"]["value"], "false");
        assert_eq!(p["keepNext"]["overrides"][0]["value"], "true");
        assert_eq!(p["line"]["value"], "1.04167x");
        assert_eq!(p["line"]["overrides"][0]["value"], "240");
        assert_eq!(p["before"]["value"], "1.25 lines");
        assert_eq!(p["after"]["value"], "3pt");
    }

    #[test]
    fn empty_theme_slot_uses_language_specific_face() {
        let xml = parse_xml_elements(
            r#"<a:fontScheme><a:minorFont>
            <a:latin typeface="Arial"/><a:ea typeface=""/>
            <a:font script="Hans" typeface="宋体"/><a:font script="Hant" typeface="新細明體"/>
        </a:minorFont></a:fontScheme>"#,
        )
        .unwrap();
        assert_eq!(theme_font(&xml[0], "minorAscii", "zh-TW"), Some("Arial"));
        assert_eq!(
            theme_font(&xml[0], "minorEastAsia", "zh-HK"),
            Some("新細明體")
        );
        assert_eq!(theme_font(&xml[0], "minorEastAsia", "ja-JP"), None);
    }
}

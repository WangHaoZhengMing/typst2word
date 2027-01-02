//! OpenType/TrueType binary font metric extraction (`head`, `hhea`, `OS/2`, `GSUB`, `post`).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use ir::{FontFaceMetricsIr, GlyphMetricsIr};
use typst::text::{FontInstance, FontStyle, FontWeight};

use crate::ExtractorContext;

#[derive(Default)]
struct FontUsage {
    first_seen: usize,
    chars: BTreeSet<char>,
}

impl<'a> ExtractorContext<'a> {
    /// Collect each realized font instance once, including its TTC face and
    /// variation settings. Word addresses regular and bold by the same family.
    pub(crate) fn collect_document_font_metrics(&self) -> BTreeMap<String, FontFaceMetricsIr> {
        let mut usage = HashMap::new();
        for page in self.compiled.document.pages() {
            scan_frame_fonts(&page.frame, &mut usage);
        }

        // Prefer regular upright for family metrics and shared characters,
        // then keep document order for a stable choice among other variants.
        let mut fonts: Vec<_> = usage.into_iter().collect();
        fonts.sort_by_key(|(font, used)| {
            let variant = font.info().variant;
            let regular =
                variant.weight == FontWeight::REGULAR && variant.style == FontStyle::Normal;
            (!regular, used.first_seen)
        });
        let mut out = BTreeMap::new();
        for (font, used) in fonts {
            let base = &font.info().family;
            let spec = super::resolve_word_font_face(font.font());
            let installed = self.world.is_system_font_family(base)
                || localized_alias(base).is_some_and(|name| self.world.is_system_font_family(name));
            let mut metrics = parse_font_face_metrics(font.ttf(), installed);
            for ch in used.chars {
                if let Some(glyph) = glyph_metrics(font.ttf(), ch) {
                    metrics.glyphs.insert(ch, glyph);
                }
            }
            if spec.explicit_weight_face {
                out.entry(base.clone()).or_insert_with(|| metrics.clone());
            }
            match out.entry(spec.family_name) {
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(metrics);
                }
                std::collections::btree_map::Entry::Occupied(mut entry) => {
                    // A glyph used only by e.g. italic text still belongs to
                    // that face. Never combine different design-unit scales.
                    let primary = entry.get_mut();
                    if primary.upem == metrics.upem {
                        for (ch, glyph) in metrics.glyphs {
                            primary.glyphs.entry(ch).or_insert(glyph);
                        }
                    }
                }
            }
        }
        out
    }
}

fn localized_alias(family: &str) -> Option<&'static str> {
    match family.trim() {
        "宋体" => Some("SimSun"),
        name if name.eq_ignore_ascii_case("SimSun") => Some("宋体"),
        _ => None,
    }
}

fn scan_frame_fonts(frame: &typst::layout::Frame, usage: &mut HashMap<FontInstance, FontUsage>) {
    for (_, item) in frame.items() {
        match item {
            typst::layout::FrameItem::Text(text) => {
                let first_seen = usage.len();
                let used = usage.entry(text.font.clone()).or_insert_with(|| FontUsage {
                    first_seen,
                    ..Default::default()
                });
                used.chars
                    .extend(text.text.chars().filter(|&ch| needs_glyph(ch)));
            }
            typst::layout::FrameItem::Group(grp) => scan_frame_fonts(&grp.frame, usage),
            _ => {}
        }
    }
}

/// Only store printable ASCII, punctuation, spaces and common proportional
/// symbols. Exclude ideographs and fullwidth letter/digit ranges up front.
fn needs_glyph(ch: char) -> bool {
    matches!(ch as u32,
        0x20..=0x7e | 0xa0..=0xff | 0x2000..=0x200a | 0x2010..=0x2027
        | 0x202f..=0x205f | 0x20a0..=0x22ff | 0x3000..=0x3003 | 0x3008..=0x301f
        | 0x3030 | 0x30fb | 0xfe10..=0xfe19 | 0xfe30..=0xfe6b
        | 0xff01..=0xff0f | 0xff1a..=0xff20 | 0xff3b..=0xff40 | 0xff5b..=0xff65
    )
}

fn glyph_metrics(face: &ttf_parser::Face<'_>, ch: char) -> Option<GlyphMetricsIr> {
    let id = face.glyph_index(ch)?;
    let advance = face.glyph_hor_advance(id)?;
    if matches!(ch as u32, 0x20a0..=0x22ff) && advance == face.units_per_em() {
        return None;
    }
    let (x_min, x_max) = match face.glyph_bounding_box(id) {
        Some(bbox) if bbox.x_min <= bbox.x_max => (bbox.x_min, bbox.x_max),
        None if ch.is_whitespace() => (0, 0),
        _ => return None,
    };
    Some(GlyphMetricsIr {
        advance,
        x_min,
        x_max,
    })
}

/// Reuse the open face Typst shaped, including its variation coordinates.
fn parse_font_face_metrics(
    face: &ttf_parser::Face<'_>,
    is_system_installed: bool,
) -> FontFaceMetricsIr {
    let upem = face.units_per_em().max(1);
    let hhea_ascender = face.ascender();
    let hhea_descender = face.descender();
    let hhea_line_gap = face.line_gap();
    // When `OS/2` (or `sCapHeight` in `OS/2` v0/v1) is absent, fall back to `'H'`'s glyph
    // bounding box top (`y_max`), matching Typst's own `FontMetrics::from_ttf` definition.
    let s_cap_height = face.capital_height().or_else(|| {
        face.glyph_index('H')
            .and_then(|gid| face.glyph_bounding_box(gid))
            .map(|bbox| bbox.y_max)
            .filter(|&h| h > 0)
    });
    let s_typo_ascender = face.tables().os2.map(|t| t.typographic_ascender());
    let s_typo_descender = face.tables().os2.map(|t| t.typographic_descender());

    // Read unsigned `usWinAscent`, `usWinDescent`, and `ulCodePageRange1` directly from raw
    // `OS/2` bytes (`ttf-parser` 0.25's `windows_descender()` negates `usWinDescent` as `i16`
    // and does not expose `ulCodePageRange1` bits `17..=20` for CJK codepages).
    let mut us_win_ascent = None;
    let mut us_win_descent = None;
    let mut has_cjk_codepage = false;
    let mut has_os2_codepage_field = false;
    if let Some(os2) = face.raw_face().table(ttf_parser::Tag::from_bytes(b"OS/2")) {
        if os2.len() >= 78 {
            us_win_ascent = Some(u16::from_be_bytes([os2[74], os2[75]]));
            us_win_descent = Some(u16::from_be_bytes([os2[76], os2[77]]));
        }
        if os2.len() >= 86 {
            let version = u16::from_be_bytes([os2[0], os2[1]]);
            if version >= 1 {
                has_os2_codepage_field = true;
                let cp1 = u32::from_be_bytes([os2[78], os2[79], os2[80], os2[81]]);
                // Bits 17..=20: JIS/Japan (CP932), Chinese Simplified (CP936),
                // Korean Wansung (CP949), Chinese Traditional (CP950).
                has_cjk_codepage = (cp1 & 0x001E_0000) != 0;
            }
        }
    }
    // Apple AAT / legacy TrueType CJK fonts (such as macOS `Hei.ttf` / `Kai.ttf`) omit the
    // `OS/2` table (or use version 0 without `ulCodePageRange1`), yet Word's `<w:useFELayout/>`
    // still applies East Asian CJK line-box expansion (`1.3x`). Detect CJK coverage directly
    // from `cmap` when `ulCodePageRange1` is absent.
    if !has_os2_codepage_field {
        has_cjk_codepage = ['中', '文', '国', '字']
            .into_iter()
            .all(|c| face.glyph_index(c).is_some());
    }

    let has_gsub_hani = face.tables().gsub.is_some_and(|g| {
        g.scripts
            .find(ttf_parser::Tag::from_bytes(b"hani"))
            .is_some()
    });

    FontFaceMetricsIr {
        glyphs: BTreeMap::new(),
        upem,
        hhea_ascender,
        hhea_descender,
        hhea_line_gap,
        s_cap_height,
        s_typo_ascender,
        s_typo_descender,
        us_win_ascent,
        us_win_descent,
        has_cjk_codepage,
        has_gsub_hani,
        is_monospaced: face.is_monospaced(),
        is_system_installed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use compiler::{TypstWorld, compile_world};

    #[test]
    fn glyph_filter_preserves_punctuation_without_recording_ideographs() {
        assert!(
            "A0 !，、。．；：！？（）《》〈〉「」『』【】〔〕［］｛｝“”·…—"
                .chars()
                .all(needs_glyph)
        );
        assert!("中文汉字𠀀Ａ９\n\t".chars().all(|ch| !needs_glyph(ch)));
        assert_eq!(localized_alias("SimSun"), Some("宋体"));
        assert_eq!(localized_alias("宋体"), Some("SimSun"));
        assert_eq!(localized_alias("Songti SC"), None);
    }

    #[test]
    fn used_glyphs_come_from_the_realized_faces_in_design_units() {
        let world = TypstWorld::from_str(
            r#"#set text(font: "Libertinus Serif")
            #text(weight: "bold")[AX]
            #block[A. A]"#,
            None,
        );
        let compiled = compile_world(&world).unwrap();
        let metrics = ExtractorContext::new(&compiled, &world).collect_document_font_metrics();
        let face = &metrics["Libertinus Serif"];
        let mut usage = HashMap::new();
        for page in compiled.document.pages() {
            scan_frame_fonts(&page.frame, &mut usage);
        }
        for (font, used) in usage {
            let ch = if used.chars.contains(&'X') { 'X' } else { 'A' };
            let ttf = font.ttf();
            let id = ttf.glyph_index(ch).unwrap();
            let bbox = ttf.glyph_bounding_box(id).unwrap();
            let glyph = face.glyphs[&ch];
            assert_eq!(glyph.advance, ttf.glyph_hor_advance(id).unwrap());
            assert_eq!((glyph.x_min, glyph.x_max), (bbox.x_min, bbox.x_max));
            assert_eq!(glyph_metrics(ttf, '\u{10ffff}'), None);
        }
        assert!(face.glyphs.contains_key(&'.'));
        assert!(face.glyphs[&' '].advance > 0);
        assert!(!face.glyphs.contains_key(&'Z'));

        let mut json = serde_json::to_value(face).unwrap();
        let roundtrip: FontFaceMetricsIr = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(&roundtrip, face);
        json.as_object_mut().unwrap().remove("glyphs");
        let legacy: FontFaceMetricsIr = serde_json::from_value(json.clone()).unwrap();
        assert!(legacy.glyphs.is_empty());
        assert_eq!(serde_json::to_value(legacy).unwrap(), json);
    }
}

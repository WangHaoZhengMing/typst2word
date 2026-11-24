//! OpenType `OS/2` & `name` table resolution (`WordFontFaceSpec`, math family, CJK family detection).

/// Word-facing font family and bold-flag specification derived from a realized OpenType `Font`.
///
/// Word's boolean `<w:b/>` can only address standard `400` (`Regular`) and `700` (`Bold`) faces.
/// Non-standard weights (`Light 300`, `Medium 500`, `Semibold 600`, `Black 900`) and faces with
/// mismatched `OS/2` weight vs `fsSelection` flags (notably Apple's `STHeitiSC-Medium`, which sets
/// `usWeightClass = 400` with `fsSelection.BOLD = 1` while `STHeitiSC-Light` claims `REGULAR`)
/// must be referenced by their OpenType Full Name (`nameID 4`, e.g. `"Heiti SC Medium"`,
/// `"PingFang SC Semibold"`) with `bold = false` so Word selects the exact face without falling
/// back to Light or applying synthetic faux bold (`2 Tr`).
#[derive(Debug, Clone)]
pub(crate) struct WordFontFaceSpec {
    pub(crate) family_name: String,
    pub(crate) use_bold_flag: bool,
    pub(crate) explicit_weight_face: bool,
}

/// Resolve the exact Word font family name and bold flag for a realized Typst `Font`.
pub(crate) fn resolve_word_font_face(font: &typst::text::Font) -> WordFontFaceSpec {
    let info = font.info();
    let base_family = info.family.to_string();
    let weight = info.variant.weight.to_number();
    let Ok(ttf) = ttf_parser::Face::parse(font.data().as_slice(), font.index()) else {
        return WordFontFaceSpec {
            family_name: base_family,
            use_bold_flag: weight >= 600,
            explicit_weight_face: false,
        };
    };
    let is_math = ttf
        .raw_face()
        .table(ttf_parser::Tag::from_bytes(b"MATH"))
        .is_some();
    if is_math {
        return WordFontFaceSpec {
            family_name: base_family,
            use_bold_flag: weight >= 600,
            explicit_weight_face: false,
        };
    }

    let is_upright = info.variant.style == typst::text::FontStyle::Normal;
    let (os2_weight, os2_bold_bit) = ttf
        .tables()
        .os2
        .map(|os2| (os2.weight().to_number(), os2.is_bold()))
        .unwrap_or((weight, weight >= 600));

    let is_non_standard_weight = os2_weight != 400 && os2_weight != 700;
    let is_mismatched_regular_bold = os2_weight == 400 && os2_bold_bit;

    if is_upright
        && (is_non_standard_weight || is_mismatched_regular_bold)
        && let Some(full_name) = extract_name_id(&ttf, ttf_parser::name_id::FULL_NAME)
        && !full_name.eq_ignore_ascii_case(&base_family)
    {
        return WordFontFaceSpec {
            family_name: full_name,
            use_bold_flag: false,
            explicit_weight_face: true,
        };
    }

    WordFontFaceSpec {
        family_name: base_family,
        use_bold_flag: weight >= 600,
        explicit_weight_face: false,
    }
}

/// Family name used for the same OpenType math face in Word's font table.
pub(crate) fn math_family(font: &typst::text::FontInstance) -> Option<String> {
    font.ttf().tables().math?;
    Some(extract_windows_family_name(font.ttf()).unwrap_or_else(|| font.info().family.clone()))
}

/// Extract OpenType `nameID 1` (Windows Font Family Name), preferring Platform 3 (Windows)
/// English US (`0x0409`), which Microsoft Word uses to match `<w:font w:name="...">` and `<m:mathFont>`.
pub(crate) fn extract_windows_family_name(face: &ttf_parser::Face<'_>) -> Option<String> {
    extract_name_id(face, ttf_parser::name_id::FAMILY)
}

pub(crate) fn extract_name_id(
    face: &ttf_parser::Face<'_>,
    target_name_id: u16,
) -> Option<String> {
    let mut fallback_win: Option<String> = None;
    let mut fallback_any: Option<String> = None;
    for name in face.names() {
        if name.name_id != target_name_id {
            continue;
        }
        let Some(s) = name.to_string() else {
            continue;
        };
        let trimmed = s.trim();
        if trimmed.is_empty() {
            continue;
        }
        if name.platform_id == ttf_parser::PlatformId::Windows {
            if name.language_id == 0x0409 {
                return Some(trimmed.to_string());
            }
            if fallback_win.is_none() {
                fallback_win = Some(trimmed.to_string());
            }
        } else if fallback_any.is_none() {
            fallback_any = Some(trimmed.to_string());
        }
    }
    fallback_win.or(fallback_any)
}

pub(crate) fn is_cjk_font_family(fam: &str) -> bool {
    let low = fam.trim().to_lowercase();
    low.contains("pingfang")
        || low.contains("song")
        || low.contains("simsun")
        || low.contains("hei")
        || low.contains("yahei")
        || low.contains("kai")
        || low.contains("fangsong")
        || low.contains("source han")
        || low.contains("noto serif cjk")
        || low.contains("noto sans cjk")
        || low.contains("苹方")
        || low.contains("宋")
        || low.contains("黑")
        || low.contains("楷")
        || low.contains("仿宋")
}

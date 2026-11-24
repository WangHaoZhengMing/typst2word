//! Unified font domain: OpenType name/weight resolution, binary metrics extraction,
//! `.ttc` / `allsorts` subset embedding, and font fallback diagnostics.

mod embed;
mod fallback;
mod metrics;
mod resolve;

use std::collections::BTreeSet;

pub(crate) use embed::ExtractedEmbeddedFonts;
pub(crate) use resolve::{
    WordFontFaceSpec, extract_windows_family_name, is_cjk_font_family, math_family,
    resolve_word_font_face,
};

#[derive(Debug, Default)]
pub(crate) struct FontState {
    /// Word family name of the first realized equation font.
    pub(crate) math_font_family: Option<String>,
    /// Active configured `TextElem::font` list from `__typst2word_scope` during `frame_tree` build.
    pub(crate) active_configured_fonts: Vec<String>,
    /// Deduplicated `(configured_fonts, realized_family)` font fallback pairs detected during extraction.
    pub(crate) seen_font_fallbacks: BTreeSet<(String, String)>,
}

impl FontState {
    pub(crate) fn new(active_configured_fonts: Vec<String>) -> Self {
        Self {
            active_configured_fonts,
            ..Default::default()
        }
    }
}

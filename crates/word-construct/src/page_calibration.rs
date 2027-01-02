//! Page-margin policies calibrated from binary OpenType font tables (`OS/2.sCapHeight`
//! vs `usWinAscent`/`hhea.ascent`) and Microsoft Word's 300-DPI PDF `Tm` first-line baselines.

use std::collections::BTreeMap;

use ir::FontFaceMetricsIr;

use crate::font_metrics::FontMetricsResolver;

/// Measured 12pt first-line baseline deltas (`Word PDF Tm baseline - Typst OS/2.sCapHeight`, in `pt`):
/// - `Times New Roman` (`11.280 - 7.945 = 3.335 pt`)
pub const TIMES_LATIN_12PT_TOP_DELTA_PT: f64 = 3.335;
/// - `Libertinus Serif` (`11.280 - 7.896 = 3.384 pt`)
pub const LIBERTINUS_12PT_TOP_DELTA_PT: f64 = 3.384;
/// - `Arial` / Western sans-serif (`11.280 - 8.596 = 2.684 pt`)
pub const ARIAL_SANS_12PT_TOP_DELTA_PT: f64 = 2.684;
/// - `Georgia` (`11.040 - 8.314 = 2.726 pt`)
pub const GEORGIA_12PT_TOP_DELTA_PT: f64 = 2.726;
/// - `Courier New` / monospace (`10.080 - 6.855 = 3.225 pt`)
pub const COURIER_MONO_12PT_TOP_DELTA_PT: f64 = 3.225;
/// - `Songti SC` / `Kaiti SC` (`11.280 - 8.340 = 2.940 pt`)
pub const SONGTI_KAITI_12PT_TOP_DELTA_PT: f64 = 2.940;
/// - `Heiti SC` / `SimSun` (`12.240 - 8.616 = 3.624 pt`)
pub const HEITI_SIMSUN_12PT_TOP_DELTA_PT: f64 = 3.624;
/// - `PingFang SC` / modern CJK UI sans (`15.120 - 10.320 = 4.800 pt`)
pub const PINGFANG_CJK_12PT_TOP_DELTA_PT: f64 = 4.800;

/// Compute the exact first-line top baseline overhang (`pt`) introduced by Word (`MicrosoftPTLS7`)
/// relative to Typst's `text(top-edge: "cap-height")`, scaled linearly by `font_size_pt / 12.0`.
pub fn measured_first_line_top_delta_pt(
    font_family: Option<&str>,
    font_size_pt: Option<f64>,
    first_block_is_cjk: bool,
) -> f64 {
    let delta_12pt = match font_family.map(|f| f.trim().to_ascii_lowercase()) {
        Some(fl) if fl.contains("pingfang") || fl.contains("yahei") || fl.contains("微软雅黑") => {
            PINGFANG_CJK_12PT_TOP_DELTA_PT
        }
        Some(fl)
            if fl.contains("heiti")
                || fl.contains("stheiti")
                || fl.contains("simhei")
                || fl.contains("simsun")
                || fl.contains("nsimsun")
                || fl.contains("黑体") =>
        {
            HEITI_SIMSUN_12PT_TOP_DELTA_PT
        }
        Some(fl)
            if fl.contains("song")
                || fl.contains("kai")
                || fl.contains("fangsong")
                || fl.contains("stfangsong")
                || fl.contains("宋体")
                || fl.contains("楷体")
                || fl.contains("仿宋") =>
        {
            SONGTI_KAITI_12PT_TOP_DELTA_PT
        }
        Some(fl)
            if fl.contains("arial")
                || fl.contains("helvetica")
                || fl.contains("calibri")
                || fl.contains("verdana") =>
        {
            ARIAL_SANS_12PT_TOP_DELTA_PT
        }
        Some(fl) if fl.contains("georgia") => GEORGIA_12PT_TOP_DELTA_PT,
        Some(fl)
            if fl.contains("courier")
                || fl.contains("menlo")
                || fl.contains("sf mono")
                || fl.contains("consolas")
                || fl.contains("monaco") =>
        {
            COURIER_MONO_12PT_TOP_DELTA_PT
        }
        Some(fl) if fl.contains("libertinus") => LIBERTINUS_12PT_TOP_DELTA_PT,
        Some(fl) if fl.contains("times") || fl.contains("cambria") => {
            TIMES_LATIN_12PT_TOP_DELTA_PT
        }
        _ if first_block_is_cjk => PINGFANG_CJK_12PT_TOP_DELTA_PT,
        _ => TIMES_LATIN_12PT_TOP_DELTA_PT,
    };

    let sz = font_size_pt.unwrap_or(12.0).clamp(6.0, 72.0);
    delta_12pt * (sz / 12.0)
}

/// Explicitly select whether to apply Word first-line baseline margin calibration.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PageMarginCalibration {
    /// Opt in to the old section-wide correction for comparison with earlier exports.
    LegacyWord,
    /// Preserve the physical page geometry. Baseline adjustments belong to the text.
    #[default]
    Preserve,
}

impl PageMarginCalibration {
    /// Calibrate page top/bottom margins when only CJK vs Latin classification is supplied
    /// (uses measured 12pt defaults: `3.335pt` Latin / `4.800pt` CJK).
    pub fn margins(self, top_pt: f64, bottom_pt: f64, first_block_is_cjk: bool) -> (f64, f64) {
        self.margins_for_first_line(top_pt, bottom_pt, None, None, first_block_is_cjk)
    }

    /// Calibrate page top/bottom margins using the exact first-line font family and font size (`pt`).
    pub fn margins_for_first_line(
        self,
        top_pt: f64,
        bottom_pt: f64,
        font_family: Option<&str>,
        font_size_pt: Option<f64>,
        first_block_is_cjk: bool,
    ) -> (f64, f64) {
        self.margins_for_first_line_with_metrics(
            top_pt,
            bottom_pt,
            font_family,
            font_size_pt,
            first_block_is_cjk,
            &BTreeMap::new(),
        )
    }

    /// Calibrate page top/bottom margins preferring extracted binary OpenType tables
    /// (`font_metrics`) via [`FontMetricsResolver::first_line_top_overhang_pt`], falling back
    /// to measured 12pt deltas when binary font metrics are unavailable.
    pub fn margins_for_first_line_with_metrics(
        self,
        top_pt: f64,
        bottom_pt: f64,
        font_family: Option<&str>,
        font_size_pt: Option<f64>,
        first_block_is_cjk: bool,
        font_metrics: &BTreeMap<String, FontFaceMetricsIr>,
    ) -> (f64, f64) {
        self.margins_for_first_line_with_metrics_and_top_edge(
            top_pt,
            bottom_pt,
            font_family,
            font_size_pt,
            first_block_is_cjk,
            None,
            font_metrics,
        )
    }

    /// Calibrate page top/bottom margins accounting for an optional explicit Typst
    /// `text(top-edge: <length>)` (`explicit_top_edge_pt`) on the section's body text.
    ///
    /// Under default `top-edge: "cap-height"`, Typst places the first baseline at `margin_top + cap_h`
    /// while Word places it at `pgMar.top + a_word` (`cap_h + top_offset`), so Word needs
    /// `margin_top - top_offset`. When a template specifies an explicit length `top-edge: T`
    /// (e.g. `16.8pt` for 12pt SimSun on a 23.4pt Chinese grid), Typst places the baseline at
    /// `margin_top + T`, so Word needs `margin_top + T - a_word`.
    #[allow(clippy::too_many_arguments)]
    pub fn margins_for_first_line_with_metrics_and_top_edge(
        self,
        top_pt: f64,
        bottom_pt: f64,
        font_family: Option<&str>,
        font_size_pt: Option<f64>,
        first_block_is_cjk: bool,
        explicit_top_edge_pt: Option<f64>,
        font_metrics: &BTreeMap<String, FontFaceMetricsIr>,
    ) -> (f64, f64) {
        match self {
            Self::Preserve => (top_pt, bottom_pt),
            Self::LegacyWord => {
                // Never inflate explicit zero margins (`margin: 0pt`) into 18pt, and never emit
                // negative `w:top` (which Word interprets as fixed-margin mode and pushes down).
                let resolver = FontMetricsResolver::new(font_metrics);
                let top_offset = resolver.first_line_top_overhang_pt(
                    font_family,
                    font_size_pt,
                    first_block_is_cjk,
                );
                let top = if top_pt <= 0.5 {
                    top_pt.max(0.0)
                } else if let Some(top_edge_pt) = explicit_top_edge_pt {
                    let sz = font_size_pt.unwrap_or(12.0).clamp(6.0, 72.0);
                    let paradigm = resolver.resolve_paradigm(font_family, first_block_is_cjk);
                    let a_word = sz * paradigm.m_ink() + top_offset;
                    (top_pt + top_edge_pt - a_word).max(18.0)
                } else {
                    (top_pt - top_offset).max(18.0)
                };
                let bottom = if bottom_pt <= 0.5 {
                    bottom_pt.max(0.0)
                } else if explicit_top_edge_pt.is_some() {
                    bottom_pt.max(18.0)
                } else {
                    (bottom_pt - 6.0).max(18.0)
                };
                (top, bottom)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_margins_are_independent_of_first_line() {
        for (family, size, edge) in [
            ("SimSun", 16.0, Some(14.08)),
            ("Times New Roman", 12.0, None),
        ] {
            let result = PageMarginCalibration::default()
                .margins_for_first_line_with_metrics_and_top_edge(
                    72.0, 54.0, Some(family), Some(size), edge.is_some(), edge, &BTreeMap::new(),
                );
            assert_eq!(result, (72.0, 54.0));
        }
    }

    #[test]
    fn measured_12pt_defaults_match_pdf_tm_forensics() {
        assert!((measured_first_line_top_delta_pt(None, None, false) - 3.335).abs() < 1e-6);
        assert!((measured_first_line_top_delta_pt(None, None, true) - 4.800).abs() < 1e-6);
        assert!(
            (measured_first_line_top_delta_pt(Some("Songti SC"), Some(12.0), true) - 2.940).abs()
                < 1e-6
        );
        assert!(
            (measured_first_line_top_delta_pt(Some("Heiti SC"), Some(12.0), true) - 3.624).abs()
                < 1e-6
        );
        assert!(
            (measured_first_line_top_delta_pt(Some("Arial"), Some(12.0), false) - 2.684).abs()
                < 1e-6
        );
        assert!(
            (measured_first_line_top_delta_pt(Some("Times New Roman"), Some(24.0), false) - 6.670)
                .abs()
                < 1e-6
        );
    }
}

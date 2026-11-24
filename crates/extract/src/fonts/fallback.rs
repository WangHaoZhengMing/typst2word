//! Font fallback detection and host-missing font warning aggregation.

use std::collections::BTreeMap;

use typst::math::EquationElem;
use typst::text::{RawElem, TextItem};

use ir::FontFaceMetricsIr;

use crate::ExtractorContext;
use crate::frame_tree::OpenElement;

impl<'a> ExtractorContext<'a> {
    /// Detect when Typst shaped a `TextItem` using a fallback font outside the active
    /// `TextElem::font` list, recording a warning without altering the realized font name.
    pub(crate) fn record_text_font_fallback(&mut self, text: &TextItem, stack: &[OpenElement]) {
        if text.text.chars().all(|c| {
            c.is_whitespace() || matches!(c, '\u{2060}' | '\u{200b}' | '\u{feff}' | '\u{ad}')
        }) {
            return;
        }
        let in_equation = stack.iter().any(|o| o.elem.is::<EquationElem>());
        if in_equation && !text.text.chars().any(ir::is_cjk_char) {
            return;
        }
        let realized = text.font.info().family.as_str();
        let in_raw = stack.iter().any(|o| o.elem.is::<RawElem>());
        if in_raw
            && !text.text.chars().any(ir::is_cjk_char)
            && text
                .font
                .info()
                .flags
                .contains(typst::text::FontFlags::MONOSPACE)
        {
            return;
        }
        if self.fonts.active_configured_fonts.is_empty()
            || self
                .fonts
                .active_configured_fonts
                .iter()
                .any(|cfg| font_family_matches_configured(realized, cfg))
        {
            return;
        }
        let cfg_display = self.fonts.active_configured_fonts.join(", ");
        if self
            .fonts
            .seen_font_fallbacks
            .insert((cfg_display.clone(), realized.to_string()))
        {
            self.report.font_fallback_warnings.push(format!(
                "字体回退：当前字体 [{cfg_display}] 未覆盖部分字符，已回退为 \"{realized}\"（未更改原字体名称）"
            ));
        }
    }

    /// Warn when realized fonts in the document are embedded in Typst rather than installed
    /// on the host OS AND were not embedded into the `.docx` package.
    pub(crate) fn record_host_missing_font_warnings(
        &mut self,
        font_metrics: &BTreeMap<String, FontFaceMetricsIr>,
        embedded: &super::ExtractedEmbeddedFonts,
    ) {
        for (family, metrics) in font_metrics {
            if !metrics.is_system_installed
                && !embedded.embedded_typst_families.contains(family)
                && self
                    .fonts
                    .seen_font_fallbacks
                    .insert(("<host>".to_string(), family.clone()))
            {
                self.report.font_fallback_warnings.push(format!(
                    "系统未安装字体 \"{family}\"（Typst 内置字体），Word 打开时将由系统回退渲染（未更改原字体名称）"
                ));
            }
        }
    }
}

/// Check whether a realized OpenType family name matches a configured `TextElem::font` entry,
/// accounting for case-insensitive matching and standard bilingual CJK family name aliases
/// in OpenType `name` tables without conflating distinct fallback fonts (such as `"Hei"`).
fn font_family_matches_configured(realized: &str, configured: &str) -> bool {
    let r = realized.trim();
    let c = configured.trim();
    if r.eq_ignore_ascii_case(c) {
        return true;
    }
    const LOCALIZED_ALIASES: &[(&str, &str)] = &[
        ("pingfang sc", "苹方-简"),
        ("pingfang tc", "苹方-繁"),
        ("pingfang hk", "苹方-港"),
        ("heiti sc", "黑体-简"),
        ("heiti tc", "黑体-繁"),
        ("songti sc", "宋体-简"),
        ("songti tc", "宋体-繁"),
        ("kaiti sc", "楷体-简"),
        ("kaiti tc", "楷体-繁"),
        ("fangsong sc", "仿宋-简"),
        ("stsong", "华文宋体"),
        ("stheiti", "华文黑体"),
        ("stkaiti", "华文楷体"),
        ("stfangsong", "华文仿宋"),
        ("simsun", "宋体"),
        ("nsimsun", "新宋体"),
        ("simhei", "黑体"),
        ("kaiti", "楷体"),
        ("fangsong", "仿宋"),
        ("microsoft yahei", "微软雅黑"),
        ("dengxian", "等线"),
        ("source han serif sc", "思源宋体"),
        ("source han sans sc", "思源黑体"),
    ];
    LOCALIZED_ALIASES.iter().any(|&(en, zh)| {
        (r.eq_ignore_ascii_case(en) && c == zh) || (c.eq_ignore_ascii_case(en) && r == zh)
    })
}

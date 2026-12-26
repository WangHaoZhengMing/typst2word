//! Typographic knowledge base helpers (Chinese point sizes, Office font fallbacks, paper names).

use super::units::pt_to_mm;

/// Map standard Chinese typographic point sizes to their traditional names (e.g., `10.5pt -> "五号"`).
pub fn chinese_font_size_name(pt: f32) -> Option<&'static str> {
    const TABLE: &[(f32, &str)] = &[
        (42.0, "初号"),
        (36.0, "小初"),
        (26.0, "一号"),
        (24.0, "小一"),
        (22.0, "二号"),
        (18.0, "小二"),
        (16.0, "三号"),
        (15.0, "小三"),
        (14.0, "四号"),
        (12.0, "小四"),
        (10.5, "五号"),
        (9.0, "小五"),
        (7.5, "六号"),
        (6.5, "小六"),
        (5.5, "七号"),
        (5.0, "八号"),
    ];
    for &(size, name) in TABLE {
        if (pt - size).abs() < 0.15 {
            return Some(name);
        }
    }
    None
}

/// Suggest cross-platform / open-source fallback fonts for common Windows/Word fonts in Typst.
pub fn font_substitution_hint(font: &str) -> Option<&'static str> {
    let low = font.trim().to_ascii_lowercase();
    match low.as_str() {
        "simsun" | "宋体" | "nsimsun" | "新宋体" => {
            Some("Noto Serif CJK SC / Source Han Serif SC / Songti SC")
        }
        "simhei" | "黑体" => Some("Noto Sans CJK SC / Source Han Sans SC / Heiti SC"),
        "kaiti" | "楷体" | "kaiti_gb2312" | "楷体_gb2312" => {
            Some("FandolKai / Kaiti SC / LXGW WenKai")
        }
        "fangsong" | "仿宋" | "fangsong_gb2312" | "仿宋_gb2312" => {
            Some("FandolFang / FangSong / STFangsong")
        }
        "microsoft yahei" | "微软雅黑" | "dengxian" | "等线" => {
            Some("Noto Sans CJK SC / PingFang SC")
        }
        "times new roman" => Some("Liberation Serif / TeX Gyre Termes / Times"),
        "arial" | "calibri" | "aptos" => Some("Liberation Sans / Carlito / Inter"),
        "cambria" => Some("Caladea / Liberation Serif"),
        "cambria math" => Some("New Computer Modern Math / STIX Two Math"),
        "courier new" | "consolas" => Some("DejaVu Sans Mono / JetBrains Mono / Liberation Mono"),
        _ => None,
    }
}

/// Paper size name detection (in mm, tolerance 2mm).
pub fn paper_size_name(width_pt: f32, height_pt: f32) -> Option<&'static str> {
    let w = pt_to_mm(width_pt);
    let h = pt_to_mm(height_pt);
    let near = |a: f32, b: f32| (a - b).abs() <= 2.0;
    if near(w, 210.0) && near(h, 297.0) {
        Some("a4")
    } else if near(w, 297.0) && near(h, 210.0) {
        Some("a4 (landscape)")
    } else if near(w, 215.9) && near(h, 279.4) {
        Some("us-letter")
    } else if near(w, 279.4) && near(h, 215.9) {
        Some("us-letter (landscape)")
    } else if near(w, 182.0) && near(h, 257.0) {
        Some("jis-b5")
    } else if near(w, 176.0) && near(h, 250.0) {
        Some("iso-b5")
    } else if near(w, 297.0) && near(h, 420.0) {
        Some("a3")
    } else {
        None
    }
}

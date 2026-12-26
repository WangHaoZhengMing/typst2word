//! OOXML and Typst measurement unit conversions.

/// Convert twips (1/20 pt) to points.
pub fn twips_to_pt(v: &str) -> Option<f32> {
    v.trim().parse::<f32>().ok().map(|x| x / 20.0)
}

/// Convert half-points (1/2 pt, used by `<w:sz>`) to points.
pub fn half_pt_to_pt(v: &str) -> Option<f32> {
    v.trim().parse::<f32>().ok().map(|x| x / 2.0)
}

/// Convert eighth-points (1/8 pt, used by `<w:sz>` on borders) to points.
pub fn eighth_pt_to_pt(v: &str) -> Option<f32> {
    v.trim().parse::<f32>().ok().map(|x| x / 8.0)
}

/// Convert EMUs (English Metric Units, 12700 EMU = 1 pt) to points.
pub fn emu_to_pt(v: &str) -> Option<f32> {
    v.trim().parse::<f32>().ok().map(|x| x / 12700.0)
}

/// Convert points to millimeters.
pub fn pt_to_mm(pt: f32) -> f32 {
    pt * 25.4 / 72.0
}

/// Round float to 2 decimal places for clean output.
pub fn round2(v: f32) -> f32 {
    (v * 100.0).round() / 100.0
}

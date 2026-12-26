//! Color normalization, OOXML tint/shade blending, and DrawingML preset colors.

/// Normalize a 6-digit hex color string into `"#RRGGBB"`.
/// Returns `None` for `"auto"` or invalid values.
pub fn normalize_hex_color(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_start_matches('#');
    if trimmed.eq_ignore_ascii_case("auto") || trimmed.len() != 6 {
        return None;
    }
    if trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(format!("#{}", trimmed.to_ascii_uppercase()))
    } else {
        None
    }
}

/// Apply OOXML `themeTint` / `themeShade` (2-digit hex `00..FF`) to a `#RRGGBB` base color.
pub fn apply_tint_shade(hex: &str, tint_hex: Option<&str>, shade_hex: Option<&str>) -> String {
    let tint_frac = tint_hex
        .and_then(|s| u8::from_str_radix(s.trim(), 16).ok())
        .map(|b| b as f32 / 255.0);
    let shade_frac = shade_hex
        .and_then(|s| u8::from_str_radix(s.trim(), 16).ok())
        .map(|b| b as f32 / 255.0);
    apply_fractional_tint_shade(hex, tint_frac, shade_frac)
}

/// Apply DrawingML `<a:tint>` / `<a:shade>` (`0..100000`) to a `#RRGGBB` base color.
pub fn apply_drawing_tint_shade(
    hex: &str,
    tint_100k: Option<f32>,
    shade_100k: Option<f32>,
) -> String {
    let tint_frac = tint_100k.map(|t| (t / 100000.0).clamp(0.0, 1.0));
    let shade_frac = shade_100k.map(|s| (s / 100000.0).clamp(0.0, 1.0));
    apply_fractional_tint_shade(hex, tint_frac, shade_frac)
}

fn apply_fractional_tint_shade(
    hex: &str,
    tint_frac: Option<f32>,
    shade_frac: Option<f32>,
) -> String {
    let Some(clean) = normalize_hex_color(hex) else {
        return hex.to_string();
    };
    let r = u8::from_str_radix(&clean[1..3], 16).unwrap_or(0) as f32;
    let g = u8::from_str_radix(&clean[3..5], 16).unwrap_or(0) as f32;
    let b = u8::from_str_radix(&clean[5..7], 16).unwrap_or(0) as f32;

    let mut rgb = [r, g, b];

    if let Some(t) = tint_frac {
        for c in &mut rgb {
            *c = (*c * t + 255.0 * (1.0 - t)).clamp(0.0, 255.0);
        }
    }

    if let Some(s) = shade_frac {
        for c in &mut rgb {
            *c = (*c * s).clamp(0.0, 255.0);
        }
    }

    format!(
        "#{:02X}{:02X}{:02X}",
        rgb[0].round() as u8,
        rgb[1].round() as u8,
        rgb[2].round() as u8
    )
}

/// Map DrawingML `<a:prstClr val="..."/>` color names to `#RRGGBB`.
pub fn preset_color_hex(name: &str) -> Option<&'static str> {
    match name {
        "black" => Some("#000000"),
        "white" => Some("#FFFFFF"),
        "red" => Some("#FF0000"),
        "green" => Some("#008000"),
        "blue" => Some("#0000FF"),
        "gray" | "grey" => Some("#808080"),
        "yellow" => Some("#FFFF00"),
        "orange" => Some("#FFA500"),
        "purple" => Some("#800080"),
        "navy" => Some("#000080"),
        _ => None,
    }
}

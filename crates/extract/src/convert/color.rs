//! Typst paint -> OpenXML hex color conversion.

use typst::visualize::{Color, Paint};

/// Convert a Typst `Color` to a 6-character uppercase hex color string (`RRGGBB`),
/// compositing translucent colors over an opaque white (`#FFFFFF`) backdrop because
/// OpenXML color hex fields (`w:shd`, `w:color`, `w:tcBorders`, `a:srgbClr`) carry RGB only.
/// Returns `None` for fully transparent colors (`alpha == 0`).
pub fn color_to_hex(c: &Color) -> Option<String> {
    let [r, g, b, a] = c.to_vec4_u8();
    if a == 0 {
        return None;
    }
    if a == 255 {
        return Some(format!("{r:02X}{g:02X}{b:02X}"));
    }
    let blend = |ch: u8| -> u8 {
        ((u16::from(ch) * u16::from(a) + 255 * (255 - u16::from(a)) + 127) / 255) as u8
    };
    Some(format!("{:02X}{:02X}{:02X}", blend(r), blend(g), blend(b)))
}

/// Returns `true` when `paint` is a solid color (or gradient first stop) with zero alpha.
pub fn paint_is_transparent(paint: &Paint) -> bool {
    match paint {
        Paint::Solid(c) => c.to_vec4_u8()[3] == 0,
        Paint::Gradient(grad) => grad
            .stops_ref()
            .first()
            .is_some_and(|(c, _)| c.to_vec4_u8()[3] == 0),
        Paint::Tiling(_) => false,
    }
}

/// Convert a Typst `Paint` to a 6-character uppercase hex color string (`RRGGBB`).
pub fn paint_to_hex(paint: &Paint) -> Option<String> {
    match paint {
        Paint::Solid(c) => color_to_hex(c),
        Paint::Gradient(grad) => grad.stops_ref().first().and_then(|(c, _)| color_to_hex(c)),
        Paint::Tiling(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use typst::layout::Ratio;

    #[test]
    fn transparentize_composites_over_white_and_zero_alpha_is_none() {
        let sf_blue = Color::from_u8(0x00, 0x7A, 0xFF, 0xFF);
        assert_eq!(color_to_hex(&sf_blue).as_deref(), Some("007AFF"));

        let badge_bg = sf_blue.transparentize(Ratio::new(0.88)).unwrap();
        assert_eq!(color_to_hex(&badge_bg).as_deref(), Some("E0EFFF"));

        let badge_bd = sf_blue.transparentize(Ratio::new(0.65)).unwrap();
        assert_eq!(color_to_hex(&badge_bd).as_deref(), Some("A6D1FF"));

        let sf_green = Color::from_u8(0x34, 0xC7, 0x59, 0xFF);
        let area_fill = sf_green.transparentize(Ratio::new(0.91)).unwrap();
        assert_eq!(color_to_hex(&area_fill).as_deref(), Some("EDFAF0"));

        let fully_transparent = sf_blue.transparentize(Ratio::new(1.0)).unwrap();
        assert_eq!(color_to_hex(&fully_transparent), None);
        assert!(paint_is_transparent(&Paint::Solid(fully_transparent)));
    }
}

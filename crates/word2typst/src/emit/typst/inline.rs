//! Inline Typst emission: styled text spans, links, inline math, footnotes, fields, images.

use crate::ir::{FieldKind, Inline, RunStyle, VertAlign};

use super::escape::{escape_typst_markup, escape_typst_string, format_num};

pub(crate) fn emit_inlines(
    inlines: &[Inline],
    base_style: &RunStyle,
    in_heading: bool,
    escape_first_char: bool,
) -> String {
    let mut out = String::new();
    for (idx, inline) in inlines.iter().enumerate() {
        let at_start = escape_first_char && idx == 0 && out.is_empty();
        let piece = match inline {
            Inline::Text { text, style } => {
                emit_styled_text(text, style, base_style, in_heading, at_start)
            }
            Inline::Link {
                target,
                internal,
                runs,
            } => {
                let inner = emit_inlines(runs, base_style, in_heading, false);
                if *internal {
                    inner
                } else {
                    format!("#link(\"{}\")[{inner}]", escape_typst_string(target))
                }
            }
            Inline::InlineMath { typst_math, .. } => {
                let trimmed = typst_math.trim();
                if trimmed.is_empty() {
                    String::new()
                } else {
                    format!("${trimmed}$")
                }
            }
            Inline::Image {
                asset_path,
                typst_supported,
                width_pt,
                alt,
                ..
            } => format_image_call(
                asset_path,
                *typst_supported,
                *width_pt,
                alt.as_deref(),
                300.0,
            ),
            Inline::FootnoteRef { body_text, .. } => {
                let escaped = escape_typst_markup(body_text.trim(), false);
                format!("#footnote[{escaped}]")
            }
            Inline::Field {
                field_kind,
                display_text,
                ..
            } => match field_kind {
                FieldKind::PageNumber => "#context counter(page).display()".to_string(),
                FieldKind::TotalPages => "#context counter(page).final().first()".to_string(),
                _ => {
                    if !display_text.is_empty() {
                        escape_typst_markup(display_text, at_start)
                    } else {
                        String::new()
                    }
                }
            },
            Inline::LineBreak => "\\\n".to_string(),
            Inline::Tab => " #h(1em) ".to_string(),
        };
        append_inline_piece(&mut out, &piece);
    }
    out
}

pub(crate) fn append_inline_piece(out: &mut String, piece: &str) {
    if piece.is_empty() {
        return;
    }
    let prev_ends_code_call = (out.ends_with(']') && !out.ends_with("\\]"))
        || (out.ends_with(')') && last_token_is_hash_call(out));
    if prev_ends_code_call && piece.starts_with(['(', '[', '.']) {
        out.push(';');
    }
    out.push_str(piece);
}

fn last_token_is_hash_call(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.last() != Some(&b')') {
        return false;
    }
    let mut depth = 0i32;
    let mut i = bytes.len();
    while i > 0 {
        i -= 1;
        match bytes[i] {
            b')' => depth += 1,
            b'(' => {
                depth -= 1;
                if depth == 0 {
                    let mut j = i;
                    while j > 0
                        && (bytes[j - 1].is_ascii_alphanumeric()
                            || matches!(bytes[j - 1], b'_' | b'-' | b'.'))
                    {
                        j -= 1;
                    }
                    return j > 0 && bytes[j - 1] == b'#' && (j < 2 || bytes[j - 2] != b'\\');
                }
            }
            _ => {}
        }
    }
    false
}

fn emit_styled_text(
    text: &str,
    style: &RunStyle,
    base: &RunStyle,
    in_heading: bool,
    at_line_start: bool,
) -> String {
    if text.trim().is_empty() {
        return escape_typst_markup(text, at_line_start);
    }

    let leading_len = text.len() - text.trim_start().len();
    let trailing_len = text.len() - text.trim_end().len();
    let leading = &text[..leading_len];
    let trailing = &text[text.len() - trailing_len..];
    let core = &text[leading_len..text.len() - trailing_len];

    let mut s = escape_typst_markup(core, at_line_start && leading.is_empty());

    match style.vert_align {
        Some(VertAlign::Superscript) => s = format!("#super[{s}]"),
        Some(VertAlign::Subscript) => s = format!("#sub[{s}]"),
        _ => {}
    }

    if !in_heading && style.bold == Some(true) && base.bold != Some(true) {
        s = format!("#strong[{s}]");
    }
    if style.italic == Some(true) && base.italic != Some(true) {
        s = format!("#emph[{s}]");
    }
    if style.underline == Some(true) && base.underline != Some(true) {
        s = format!("#underline[{s}]");
    }
    if style.strike == Some(true) && base.strike != Some(true) {
        s = format!("#strike[{s}]");
    }
    if style.small_caps == Some(true) && base.small_caps != Some(true) {
        s = format!("#smallcaps[{s}]");
    }

    let mut text_args = Vec::new();
    if !in_heading
        && let (Some(sz), Some(base_sz)) = (style.size_pt, base.size_pt)
        && (sz - base_sz).abs() >= 0.5
    {
        text_args.push(format!("size: {}pt", format_num(sz)));
    }
    if let Some(color) = &style.color_hex
        && color != "#000000"
        && base.color_hex.as_deref() != Some(color.as_str())
    {
        text_args.push(format!("fill: rgb(\"{color}\")"));
    }
    if !text_args.is_empty() {
        s = format!("#text({})[{s}]", text_args.join(", "));
    }

    if let Some(bg) = &style.shading_hex {
        s = format!("#highlight(fill: rgb(\"{bg}\"))[{s}]");
    }

    format!("{leading}{s}{trailing}")
}

pub(crate) fn format_image_call(
    asset_path: &str,
    typst_supported: bool,
    width_pt: Option<f32>,
    alt: Option<&str>,
    content_width_pt: f32,
) -> String {
    if !typst_supported {
        let escaped_path = escape_typst_markup(asset_path, false);
        return format!(
            "#rect(inset: 6pt, stroke: (dash: \"dashed\", paint: luma(140)))[#text(size: 8.5pt, fill: luma(90))[Unsupported image format for Typst: {escaped_path} (convert to PNG/SVG)]]"
        );
    }

    let mut args = vec![format!("\"{}\"", escape_typst_string(asset_path))];
    if let Some(w) = width_pt
        && w > 5.0
    {
        if w >= content_width_pt * 0.92 {
            args.push("width: 100%".to_string());
        } else {
            args.push(format!("width: {}pt", format_num(w)));
        }
    }
    if let Some(a) = alt
        && !a.trim().is_empty()
    {
        args.push(format!("alt: \"{}\"", escape_typst_string(a.trim())));
    }
    format!("#image({})", args.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminates_code_block_before_parens() {
        let mut out = String::from("#text(fill: rgb(\"#4B69C6\"))[main]");
        append_inline_piece(&mut out, "(void)");
        assert_eq!(out, "#text(fill: rgb(\"#4B69C6\"))[main];(void)");

        let mut lit = String::from("arr\\[0\\]");
        append_inline_piece(&mut lit, "(x)");
        assert_eq!(lit, "arr\\[0\\](x)");
    }
}

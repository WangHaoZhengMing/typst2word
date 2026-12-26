//! Typst block-level element emitter (`heading`, `paragraph`, `list`, `image`, `todo`).

use std::fmt::Write;

use crate::ir::{Block, FallbackObject, HAlign, ParaStyle, RunStyle};

use super::TypstEmitter;
use super::escape::{escape_typst_markup, format_num, sanitize_label, single_line};
use super::inline::{emit_inlines, format_image_call};
use super::table::emit_table;

pub(crate) fn emit_block(
    e: &mut TypstEmitter<'_>,
    block: &Block,
    body_para: &ParaStyle,
    in_cell: bool,
    avail_width_pt: f32,
) {
    let body_run = &e.doc.design_system.body_run;
    let heading_styles = &e.doc.design_system.heading_styles;

    match block {
        Block::Heading {
            level,
            inlines,
            bookmarks,
            ..
        } => {
            let eqs = "=".repeat((*level).clamp(1, 6) as usize);
            let heading_base = heading_styles
                .get(level)
                .map(|h| h.run_style.clone())
                .unwrap_or_else(|| RunStyle {
                    bold: Some(true),
                    size_pt: None,
                    ..body_run.clone()
                });
            let content = emit_inlines(inlines, &heading_base, true, false);
            let trimmed = content.trim();
            if trimmed.is_empty() {
                return;
            }
            if in_cell {
                let _ = writeln!(e.out, "#strong[{trimmed}]");
            } else {
                let _ = write!(e.out, "{eqs} {trimmed}");
                emit_first_label(bookmarks, e);
                e.out.push('\n');
            }
        }
        Block::Paragraph {
            p_style,
            inlines,
            bookmarks,
            ..
        } => {
            let content = emit_inlines(inlines, body_run, false, true);
            let trimmed = content.trim();
            if trimmed.is_empty() {
                return;
            }

            let default_before = body_para.space_before_pt.unwrap_or(0.0);
            let default_after = body_para.space_after_pt.unwrap_or(0.0);
            if !in_cell
                && let Some(sb) = p_style.space_before_pt
                && sb - default_before >= 6.0
            {
                let _ = writeln!(e.out, "#v({}pt, weak: true)\n", format_num(sb));
            }

            let align_override = p_style.align.and_then(|a| {
                let default_align = body_para.align.unwrap_or(HAlign::Left);
                if a != default_align && matches!(a, HAlign::Center | HAlign::Right) {
                    Some(a)
                } else {
                    None
                }
            });

            if let Some(a) = align_override {
                let _ = writeln!(e.out, "#align({a})[{trimmed}]");
            } else if p_style.has_box_border == Some(true) || p_style.shading_hex.is_some() {
                let mut block_args = vec!["width: 100%".to_string(), "inset: 6pt".to_string()];
                if let Some(fill) = &p_style.shading_hex {
                    block_args.push(format!("fill: rgb(\"{fill}\")"));
                }
                if p_style.has_box_border == Some(true) {
                    block_args.push("stroke: 0.5pt + luma(160)".to_string());
                }
                let _ = writeln!(e.out, "#block({})[{trimmed}]", block_args.join(", "));
            } else {
                let _ = writeln!(e.out, "{trimmed}");
            }

            if !in_cell
                && let Some(sa) = p_style.space_after_pt
                && sa - default_after >= 6.0
            {
                let _ = writeln!(e.out, "\n#v({}pt, weak: true)", format_num(sa));
            }

            if !in_cell && !bookmarks.is_empty() {
                let _ = writeln!(e.out, "// Word bookmarks: {}", bookmarks.join(", "));
            }
        }
        Block::ListItem {
            ordered,
            level,
            inlines,
            ..
        } => {
            let indent = "  ".repeat((*level as usize).min(5));
            let marker = if *ordered { "+" } else { "-" };
            let content = emit_inlines(inlines, body_run, false, false);
            let trimmed = content.trim();
            if !trimmed.is_empty() {
                let _ = writeln!(e.out, "{indent}{marker} {trimmed}");
            }
        }
        Block::Table(tbl) => emit_table(e, tbl, body_para),
        Block::EquationBlock {
            typst_math,
            bookmarks,
            ..
        } => {
            let clean = typst_math.trim();
            if !clean.is_empty() {
                let _ = write!(e.out, "$ {clean} $");
                if !in_cell {
                    emit_first_label(bookmarks, e);
                }
                e.out.push('\n');
            }
        }
        Block::ImageBlock {
            asset_path,
            typst_supported,
            width_pt,
            alt,
            align,
            extracted_labels,
            ..
        } => {
            if !extracted_labels.is_empty() {
                let preview = extracted_labels
                    .iter()
                    .take(6)
                    .map(|s| single_line(s))
                    .collect::<Vec<_>>()
                    .join(" | ");
                let _ = writeln!(e.out, "// DrawingML vector -> SVG (labels: {preview})");
            }
            let img_code = format_image_call(
                asset_path,
                *typst_supported,
                *width_pt,
                alt.as_deref(),
                avail_width_pt,
            );
            if *align == Some(HAlign::Center) && !in_cell {
                let _ = writeln!(e.out, "#align(center)[{img_code}]");
            } else {
                let _ = writeln!(e.out, "{img_code}");
            }
        }
        Block::HorizontalRule => {
            let _ = writeln!(e.out, "#line(length: 100%, stroke: 0.5pt + luma(160))");
        }
        Block::VerticalSpace {
            height_pt,
            blank_lines,
        } => {
            if *blank_lines > 1 {
                let _ = writeln!(
                    e.out,
                    "#v({}pt) // {} blank lines",
                    format_num(*height_pt),
                    blank_lines
                );
            } else {
                let _ = writeln!(e.out, "#v({}pt)", format_num(*height_pt));
            }
        }
        Block::PageBreak => {
            if !in_cell {
                let _ = writeln!(e.out, "#pagebreak()");
            }
        }
        Block::SectionBreak { section_index } => {
            if !in_cell {
                let _ = writeln!(
                    e.out,
                    "// @w2t-section[index={section_index}] Word section break (check Section {section_index} in context.md)"
                );
                let _ = writeln!(e.out, "#pagebreak()");
            }
        }
        Block::Fallback(fb) => emit_fallback(fb, &mut e.out),
    }
}

fn emit_fallback(fb: &FallbackObject, out: &mut String) {
    let title_part = fb
        .title
        .as_deref()
        .map(|t| format!(" — {}", single_line(t)))
        .unwrap_or_default();
    let _ = writeln!(
        out,
        "// @w2t-todo[id={}, kind={}]{}",
        fb.id, fb.object_type, title_part
    );
    let _ = writeln!(out, "// Suggestion: {}", single_line(&fb.suggestion));
    for line in fb.extracted_text.iter().take(6) {
        let _ = writeln!(out, "// Text: {}", single_line(line));
    }

    let preview = if fb.extracted_text.is_empty() {
        format!("TODO [{}]: {} (see context.md)", fb.id, fb.object_type)
    } else {
        let joined = fb
            .extracted_text
            .iter()
            .take(3)
            .map(|s| single_line(s))
            .collect::<Vec<_>>()
            .join(" / ");
        format!(
            "TODO [{}] ({}): {}",
            fb.id,
            fb.object_type,
            escape_typst_markup(&joined, false)
        )
    };

    let _ = writeln!(
        out,
        "#rect(width: 100%, inset: 8pt, stroke: (dash: \"dashed\", paint: luma(140)), fill: luma(248))[#text(size: 9pt, fill: luma(80))[{preview}]]"
    );
}

fn emit_first_label(bookmarks: &[String], e: &mut TypstEmitter<'_>) {
    for bm in bookmarks {
        let sanitized = sanitize_label(bm);
        if !sanitized.is_empty() && e.used_labels.insert(sanitized.clone()) {
            let _ = write!(e.out, " <{sanitized}>");
            break;
        }
    }
}

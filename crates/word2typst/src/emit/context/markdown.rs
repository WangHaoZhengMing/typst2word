//! Compact, structured Markdown LLM briefing (`context.md`).

use std::fmt::Write;

use crate::core::typography::{chinese_font_size_name, paper_size_name};
use crate::core::units::pt_to_mm;
use crate::ir::{ExtractedDocument, RunStyle};

/// Render a compact, structured Markdown briefing designed to be fed alongside `draft.typ` to an LLM.
pub fn emit_context_markdown(doc: &ExtractedDocument) -> String {
    let mut out = String::with_capacity(8 * 1024);

    let _ = writeln!(out, "# Word-to-Typst LLM Context Guide: `{}`\n", doc.source_name);
    let _ = writeln!(
        out,
        "> This file summarizes the resolved layout, typography, style hierarchy, hidden objects, and conversion hints extracted from the source `.docx`. Pair it with `draft.typ` (and `style_spec.json` for raw details).\n"
    );

    emit_summary(doc, &mut out);
    emit_hints(doc, &mut out);
    emit_sections(doc, &mut out);
    emit_design_system(doc, &mut out);
    emit_fallbacks(doc, &mut out);
    emit_comments(doc, &mut out);
    emit_assets(doc, &mut out);

    out
}

fn emit_summary(doc: &ExtractedDocument, out: &mut String) {
    let st = &doc.design_system.stats;
    let _ = writeln!(out, "## 1. Document Summary\n");
    if let Some(t) = &doc.metadata.title {
        let _ = writeln!(out, "- **Title**: {t}");
    }
    if let Some(a) = &doc.metadata.creator {
        let _ = writeln!(out, "- **Author**: {a}");
    }
    if let Some(k) = &doc.metadata.keywords {
        let _ = writeln!(out, "- **Keywords**: {k}");
    }
    let _ = writeln!(
        out,
        "- **Inventory**: {} sections, {} headings, {} paragraphs, {} list items, {} tables, {} equations, {} images, {} footnotes, {} comments, {} fallback TODOs",
        doc.sections.len(),
        st.headings,
        st.paragraphs,
        st.list_items,
        st.tables,
        st.equations,
        st.images,
        st.footnotes,
        st.comments,
        st.fallbacks
    );
    if st.tracked_insertions > 0 || st.tracked_deletions > 0 {
        let _ = writeln!(
            out,
            "- **Track Changes**: {} insertions accepted, {} deletions omitted",
            st.tracked_insertions, st.tracked_deletions
        );
    }
    out.push('\n');
}

fn emit_hints(doc: &ExtractedDocument, out: &mut String) {
    if doc.hints.is_empty() {
        return;
    }
    let _ = writeln!(out, "## 2. Actionable Hints & Warnings\n");
    for h in &doc.hints {
        let loc = h
            .location
            .as_deref()
            .map(|l| format!(" (`{l}`)"))
            .unwrap_or_default();
        let _ = writeln!(
            out,
            "- **[{} / {}]**{}: {}",
            h.severity.as_str().to_uppercase(),
            h.category,
            loc,
            h.message
        );
    }
    out.push('\n');
}

fn emit_sections(doc: &ExtractedDocument, out: &mut String) {
    let _ = writeln!(out, "## 3. Page & Section Setup\n");
    let _ = writeln!(
        out,
        "| Section | Size | Orientation | Margins (T / B / L / R) | Columns | Headers / Footers |"
    );
    let _ = writeln!(out, "| :--- | :--- | :--- | :--- | :--- | :--- |");
    for sec in &doc.sections {
        let paper = paper_size_name(sec.width_pt, sec.height_pt)
            .map(|p| {
                format!(
                    "{p} ({:.1}x{:.1}mm)",
                    pt_to_mm(sec.width_pt),
                    pt_to_mm(sec.height_pt)
                )
            })
            .unwrap_or_else(|| {
                format!(
                    "{:.1}x{:.1}mm",
                    pt_to_mm(sec.width_pt),
                    pt_to_mm(sec.height_pt)
                )
            });
        let margins = format!(
            "{:.1} / {:.1} / {:.1} / {:.1} mm",
            pt_to_mm(sec.margin_top_pt),
            pt_to_mm(sec.margin_bottom_pt),
            pt_to_mm(sec.margin_left_pt),
            pt_to_mm(sec.margin_right_pt),
        );
        let hf_parts: Vec<String> = sec
            .headers
            .iter()
            .map(|h| format!("H({}): {}", h.variant, truncate_inline(&h.text_summary, 30)))
            .chain(sec.footers.iter().map(|f| {
                let mut label =
                    format!("F({}): {}", f.variant, truncate_inline(&f.text_summary, 30));
                if f.has_page_number {
                    label.push_str(" [PAGE]");
                }
                if f.has_total_pages {
                    label.push_str(" [NUMPAGES]");
                }
                label
            }))
            .collect();
        let hf_str = if hf_parts.is_empty() {
            "—".to_string()
        } else {
            hf_parts.join("; ")
        };
        let _ = writeln!(
            out,
            "| {} | {} | {} | {} | {} | {} |",
            sec.index,
            paper,
            sec.orientation,
            margins,
            sec.columns,
            escape_md_cell(&hf_str)
        );
    }
    out.push('\n');
}

fn emit_design_system(doc: &ExtractedDocument, out: &mut String) {
    let ds = &doc.design_system;
    let _ = writeln!(out, "## 4. Resolved Design System\n");

    let _ = writeln!(out, "### Body Text Defaults\n");
    let _ = writeln!(out, "- **Fonts**: {}", format_run_fonts(&ds.body_run));
    if let Some(sz) = ds.body_run.size_pt {
        let cn = chinese_font_size_name(sz)
            .map(|n| format!(" ({n})"))
            .unwrap_or_default();
        let _ = writeln!(out, "- **Font Size**: `{sz:.1}pt`{cn}");
    }
    if let Some(align) = ds.body_para.align {
        let _ = writeln!(out, "- **Alignment**: `{align}`");
    }
    if let Some(lm) = ds.body_para.line_spacing_mult {
        let _ = writeln!(out, "- **Line Spacing**: `{lm:.2}x`");
    }
    if let Some(fc) = ds.body_para.first_line_chars {
        let _ = writeln!(out, "- **First-Line Indent**: `{fc:.1} chars` (~`{fc:.1}em`)");
    } else if let Some(fp) = ds.body_para.first_line_indent_pt {
        let _ = writeln!(out, "- **First-Line Indent**: `{fp:.1}pt`");
    }
    if let Some(sa) = ds.body_para.space_after_pt {
        let _ = writeln!(out, "- **Paragraph Space After**: `{sa:.1}pt`");
    }
    out.push('\n');

    if !ds.heading_styles.is_empty() {
        let _ = writeln!(out, "### Heading Hierarchy\n");
        let _ = writeln!(
            out,
            "| Level | Count | Word Style | Fonts | Size | Bold | Spacing (Before/After) | Numbering |"
        );
        let _ = writeln!(
            out,
            "| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |"
        );
        for h in ds.heading_styles.values() {
            let sz_str = h
                .run_style
                .size_pt
                .map(|s| {
                    let cn = chinese_font_size_name(s)
                        .map(|n| format!(" ({n})"))
                        .unwrap_or_default();
                    format!("{s:.1}pt{cn}")
                })
                .unwrap_or_else(|| "inherited".to_string());
            let spacing = format!(
                "{} / {} pt",
                h.para_style
                    .space_before_pt
                    .map(|v| format!("{v:.1}"))
                    .unwrap_or_else(|| "-".to_string()),
                h.para_style
                    .space_after_pt
                    .map(|v| format!("{v:.1}"))
                    .unwrap_or_else(|| "-".to_string()),
            );
            let _ = writeln!(
                out,
                "| H{} | {} | {} | {} | {} | {} | {} | {} |",
                h.level,
                h.count,
                escape_md_cell(h.sample_style_name.as_deref().unwrap_or("—")),
                escape_md_cell(&format_run_fonts(&h.run_style)),
                sz_str,
                if h.run_style.bold == Some(true) {
                    "yes"
                } else {
                    "no"
                },
                spacing,
                escape_md_cell(h.numbering_pattern.as_deref().unwrap_or("—")),
            );
        }
        out.push('\n');
    }

    if !ds.pseudo_headings.is_empty() {
        let _ = writeln!(out, "### Suspected Pseudo-Headings (Heuristic)\n");
        let _ = writeln!(
            out,
            "These short paragraphs are styled prominently without Word `Heading` styles; consider turning them into `= / ==` headings:\n"
        );
        let _ = writeln!(
            out,
            "| Suggested Level | Font | Size | Bold | Count | Samples |"
        );
        let _ = writeln!(out, "| :--- | :--- | :--- | :--- | :--- | :--- |");
        for p in &ds.pseudo_headings {
            let cn = chinese_font_size_name(p.size_pt)
                .map(|n| format!(" ({n})"))
                .unwrap_or_default();
            let _ = writeln!(
                out,
                "| H{} | {} | {:.1}pt{} | {} | {} | {} |",
                p.suggested_level,
                escape_md_cell(&p.font_signature),
                p.size_pt,
                cn,
                if p.bold { "yes" } else { "no" },
                p.count,
                escape_md_cell(&p.samples.join(" / ")),
            );
        }
        out.push('\n');
    }

    if !ds.fonts_used.is_empty() {
        let _ = writeln!(out, "### Fonts Used & Cross-Platform Typst Substitutions\n");
        let _ = writeln!(
            out,
            "| Font Family | Chars | Cross-Platform Fallback Suggestion |"
        );
        let _ = writeln!(out, "| :--- | :--- | :--- |");
        for f in ds.fonts_used.iter().take(15) {
            let _ = writeln!(
                out,
                "| `{}` | {} | {} |",
                f.family,
                f.char_count,
                f.substitution_hint.as_deref().unwrap_or("—")
            );
        }
        out.push('\n');
    }

    if !ds.color_palette.is_empty() || !ds.theme_colors.is_empty() {
        let _ = writeln!(out, "### Color Palette\n");
        if !ds.color_palette.is_empty() {
            let items: Vec<String> = ds
                .color_palette
                .iter()
                .take(12)
                .map(|c| format!("`{}` (x{})", c.hex, c.usage_count))
                .collect();
            let _ = writeln!(out, "- **Used Accent/Custom Colors**: {}", items.join(", "));
        }
        if !ds.theme_colors.is_empty() {
            let items: Vec<String> = ds
                .theme_colors
                .iter()
                .filter(|(k, _)| {
                    k.starts_with("accent") || k.as_str() == "dk1" || k.as_str() == "dk2"
                })
                .map(|(k, v)| format!("{k}=`{v}`"))
                .collect();
            if !items.is_empty() {
                let _ = writeln!(out, "- **Theme Scheme**: {}", items.join(", "));
            }
        }
        out.push('\n');
    }
}

fn emit_fallbacks(doc: &ExtractedDocument, out: &mut String) {
    if doc.fallbacks.is_empty() {
        return;
    }
    let _ = writeln!(out, "## 5. Fallback Objects (`@w2t-todo` Details)\n");
    for fb in &doc.fallbacks {
        let title = fb
            .title
            .as_deref()
            .map(|t| format!(": {t}"))
            .unwrap_or_default();
        let _ = writeln!(out, "### `{}` — `{}`{}\n", fb.id, fb.object_type, title);
        let _ = writeln!(out, "- **Suggestion**: {}", fb.suggestion);
        if !fb.extracted_text.is_empty() {
            let _ = writeln!(out, "- **Extracted Text**:");
            for line in &fb.extracted_text {
                let _ = writeln!(out, "  - {}", line.replace('\n', " "));
            }
        }
        if let Some(preview) = &fb.data_preview {
            let _ = writeln!(out, "- **Extracted Data**:\n```text\n{preview}\n```");
        }
        out.push('\n');
    }
}

fn emit_comments(doc: &ExtractedDocument, out: &mut String) {
    if doc.comments.is_empty() {
        return;
    }
    let _ = writeln!(out, "## 6. Word Review Comments\n");
    for c in &doc.comments {
        let author = c.author.as_deref().unwrap_or("Unknown");
        let date = c
            .date
            .as_deref()
            .map(|d| format!(" ({d})"))
            .unwrap_or_default();
        let _ = writeln!(out, "- **[#{}] {}{}**: {}", c.id, author, date, c.text);
    }
    out.push('\n');
}

fn emit_assets(doc: &ExtractedDocument, out: &mut String) {
    if doc.assets.is_empty() {
        return;
    }
    let _ = writeln!(out, "## 7. Extracted Media & Vector Assets\n");
    let _ = writeln!(
        out,
        "| Output Path | Source | Format | Typst Native | Notes / Drawing Labels |"
    );
    let _ = writeln!(out, "| :--- | :--- | :--- | :--- | :--- |");
    for a in &doc.assets {
        let notes = if a.is_generated_svg {
            if a.extracted_labels.is_empty() {
                "DrawingML vector converted to SVG".to_string()
            } else {
                format!(
                    "DrawingML -> SVG; labels: {}",
                    truncate_inline(&a.extracted_labels.join(" / "), 60)
                )
            }
        } else if !a.typst_supported {
            "Convert to PNG/SVG before final build".to_string()
        } else {
            "—".to_string()
        };
        let _ = writeln!(
            out,
            "| `{}` | `{}` | `{}` | {} | {} |",
            a.rel_path,
            a.source_part,
            a.ext,
            if a.typst_supported { "yes" } else { "NO" },
            escape_md_cell(&notes),
        );
    }
    out.push('\n');
}

fn format_run_fonts(r: &RunStyle) -> String {
    let fonts = r.effective_fonts();
    if fonts.is_empty() {
        "unspecified (Word default)".to_string()
    } else {
        fonts.join(" / ")
    }
}

fn truncate_inline(s: &str, max_chars: usize) -> String {
    let clean: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.chars().count() <= max_chars {
        clean
    } else {
        let prefix: String = clean.chars().take(max_chars).collect();
        format!("{prefix}…")
    }
}

fn escape_md_cell(s: &str) -> String {
    s.replace('|', "\\|").replace('\n', " ")
}

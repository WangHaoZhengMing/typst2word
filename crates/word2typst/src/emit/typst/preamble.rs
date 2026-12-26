//! Typst document preamble emitter (`#set page`, `#set text`, `#set par`, `#show heading`).

use std::fmt::Write;

use crate::core::typography::paper_size_name;
use crate::core::units::{pt_to_mm, round2};
use crate::ir::HAlign;

use super::TypstEmitter;
use super::escape::{escape_typst_string, format_num, single_line};

pub(crate) fn emit_preamble(e: &mut TypstEmitter<'_>) {
    let doc = e.doc;
    let out = &mut e.out;

    let _ = writeln!(
        out,
        "// Auto-generated LLM-assisted Typst draft from: {}",
        doc.source_name
    );
    let _ = writeln!(
        out,
        "// Companion files: context.md (style guide & hints), style_spec.json (machine-readable IR)"
    );
    out.push('\n');

    if let Some(sec) = doc.sections.first() {
        let mut page_args = Vec::new();
        if let Some(paper) = paper_size_name(sec.width_pt, sec.height_pt) {
            if let Some(base) = paper.strip_suffix(" (landscape)") {
                page_args.push(format!("paper: \"{base}\""));
                page_args.push("flipped: true".to_string());
            } else {
                page_args.push(format!("paper: \"{paper}\""));
            }
        } else {
            page_args.push(format!("width: {:.1}mm", pt_to_mm(sec.width_pt)));
            page_args.push(format!("height: {:.1}mm", pt_to_mm(sec.height_pt)));
        }

        page_args.push(format!(
            "margin: (top: {:.1}mm, bottom: {:.1}mm, left: {:.1}mm, right: {:.1}mm)",
            pt_to_mm(sec.margin_top_pt),
            pt_to_mm(sec.margin_bottom_pt),
            pt_to_mm(sec.margin_left_pt),
            pt_to_mm(sec.margin_right_pt),
        ));

        if sec.columns > 1 {
            page_args.push(format!("columns: {}", sec.columns));
        }

        if sec.footers.iter().any(|f| f.has_page_number) {
            page_args.push("numbering: \"1\"".to_string());
        }

        let _ = writeln!(out, "#set page(\n  {},\n)", page_args.join(",\n  "));

        for h in &sec.headers {
            if !h.text_summary.trim().is_empty() {
                let _ = writeln!(
                    out,
                    "// Word header ({}): {}",
                    h.variant,
                    single_line(&h.text_summary)
                );
            }
        }
        for f in &sec.footers {
            if !f.text_summary.trim().is_empty() {
                let _ = writeln!(
                    out,
                    "// Word footer ({}): {}",
                    f.variant,
                    single_line(&f.text_summary)
                );
            }
        }
    }

    let body_r = &doc.design_system.body_run;
    let mut text_args = Vec::new();
    let fonts = body_r.effective_fonts();
    if !fonts.is_empty() {
        let quoted: Vec<String> = fonts
            .iter()
            .map(|f| format!("\"{}\"", escape_typst_string(f)))
            .collect();
        if quoted.len() == 1 {
            text_args.push(format!("font: {}", quoted[0]));
        } else {
            text_args.push(format!("font: ({})", quoted.join(", ")));
        }
    }
    if let Some(sz) = body_r.size_pt {
        text_args.push(format!("size: {}pt", format_num(sz)));
    }
    if !text_args.is_empty() {
        let _ = writeln!(out, "#set text({})", text_args.join(", "));
    }

    let body_p = &doc.design_system.body_para;
    let mut par_args = Vec::new();
    if body_p.align == Some(HAlign::Justify) {
        par_args.push("justify: true".to_string());
    }
    if let Some(mult) = body_p.line_spacing_mult {
        let leading_em = round2((mult * 0.65).clamp(0.5, 2.0));
        par_args.push(format!("leading: {}em", format_num(leading_em)));
    }
    if let Some(sa) = body_p.space_after_pt
        && sa > 0.5
    {
        par_args.push(format!("spacing: {}pt", format_num(sa)));
    }
    if let Some(chars) = body_p.first_line_chars {
        if chars > 0.0 {
            par_args.push(format!("first-line-indent: {}em", format_num(chars)));
        }
    } else if let Some(pt) = body_p.first_line_indent_pt
        && pt > 1.0
    {
        par_args.push(format!("first-line-indent: {}pt", format_num(pt)));
    }
    if !par_args.is_empty() {
        let _ = writeln!(out, "#set par({})", par_args.join(", "));
    }

    for h in doc.design_system.heading_styles.values() {
        let mut args = Vec::new();
        if let Some(sz) = h.run_style.size_pt {
            args.push(format!("size: {}pt", format_num(sz)));
        }
        if let Some(c) = &h.run_style.color_hex
            && c != "#000000"
        {
            args.push(format!("fill: rgb(\"{c}\")"));
        }
        if !args.is_empty() {
            let _ = writeln!(
                out,
                "#show heading.where(level: {}): set text({})",
                h.level,
                args.join(", ")
            );
        }
        let mut blk_args = Vec::new();
        if let Some(sb) = h.para_style.space_before_pt
            && sb >= 1.0
        {
            blk_args.push(format!("above: {}pt", format_num(sb)));
        }
        if let Some(sa) = h.para_style.space_after_pt
            && sa >= 1.0
        {
            blk_args.push(format!("below: {}pt", format_num(sa)));
        }
        if !blk_args.is_empty() {
            let _ = writeln!(
                out,
                "#show heading.where(level: {}): set block({})",
                h.level,
                blk_args.join(", ")
            );
        }
    }

    if doc
        .design_system
        .heading_styles
        .values()
        .any(|h| h.numbering_pattern.is_some())
    {
        let _ = writeln!(
            out,
            "// Headings in source Word doc use numbering (see context.md); uncomment/adjust as needed:"
        );
        let _ = writeln!(out, "// #set heading(numbering: \"1.1\")");
    }

    out.push('\n');
}

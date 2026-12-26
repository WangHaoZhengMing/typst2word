//! High-signal LLM diagnostic hint generator.

use crate::ir::{DiagnosticHint, DiagnosticSeverity, ExtractedDocument};

pub fn build_diagnostics(doc: &ExtractedDocument) -> Vec<DiagnosticHint> {
    let mut hints = Vec::new();
    let ds = &doc.design_system;

    for asset in &doc.assets {
        if !asset.typst_supported {
            hints.push(DiagnosticHint {
                category: "unsupported_image".to_string(),
                severity: DiagnosticSeverity::Warn,
                location: Some(asset.rel_path.clone()),
                message: format!(
                    "Image '{}' ({}) is not natively supported by Typst; convert to SVG/PNG (e.g. via LibreOffice/Inkscape) before final compilation.",
                    asset.rel_path, asset.ext
                ),
            });
        }
    }

    if !ds.pseudo_headings.is_empty() {
        let total_candidates: usize = ds.pseudo_headings.iter().map(|p| p.count).sum();
        hints.push(DiagnosticHint {
            category: "pseudo_heading".to_string(),
            severity: if ds.stats.headings == 0 {
                DiagnosticSeverity::Warn
            } else {
                DiagnosticSeverity::Info
            },
            location: None,
            message: format!(
                "Detected {} paragraphs across {} distinct visual patterns that look like manual/pseudo headings (larger or bold short lines without Word Heading styles). Consider promoting them to Typst `= / ==` headings.",
                total_candidates,
                ds.pseudo_headings.len()
            ),
        });
    }

    if doc.sections.len() > 1 {
        hints.push(DiagnosticHint {
            category: "multi_section".to_string(),
            severity: DiagnosticSeverity::Info,
            location: None,
            message: format!(
                "Document contains {} Word sections (check page size/orientation/margin/column changes in Section Setup).",
                doc.sections.len()
            ),
        });
    }

    if ds.stats.tracked_insertions > 0 || ds.stats.tracked_deletions > 0 {
        hints.push(DiagnosticHint {
            category: "track_changes".to_string(),
            severity: DiagnosticSeverity::Info,
            location: None,
            message: format!(
                "Document contained Word Track Changes ({} insertions accepted, {} deletions omitted in draft.typ).",
                ds.stats.tracked_insertions, ds.stats.tracked_deletions
            ),
        });
    }

    if !doc.comments.is_empty() {
        hints.push(DiagnosticHint {
            category: "comments".to_string(),
            severity: DiagnosticSeverity::Info,
            location: None,
            message: format!(
                "Extracted {} review comments (see Comments section in context.md).",
                doc.comments.len()
            ),
        });
    }

    let win_fonts: Vec<&str> = ds
        .fonts_used
        .iter()
        .filter(|f| f.substitution_hint.is_some())
        .take(5)
        .map(|f| f.family.as_str())
        .collect();
    if !win_fonts.is_empty() {
        hints.push(DiagnosticHint {
            category: "font_portability".to_string(),
            severity: DiagnosticSeverity::Info,
            location: None,
            message: format!(
                "Document uses system/Office fonts ({}); see Font Mapping in context.md for cross-platform Typst fallbacks.",
                win_fonts.join(", ")
            ),
        });
    }

    hints
}

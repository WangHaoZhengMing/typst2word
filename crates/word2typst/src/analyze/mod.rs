//! Layer 3: Pure IR -> IR normalization, table analysis, design system discovery,
//! pseudo-heading heuristics, and LLM diagnostics.
//!
//! Zero XML parsing, zero `ooxml` imports, zero target format syntax generation.

pub mod design_system;
pub mod diagnostics;
pub mod heuristics;
pub mod normalize;
pub mod table;

use crate::ir::{ExtractedDocument, StyleCatalog};

pub fn analyze_document(doc: &mut ExtractedDocument, catalog: &StyleCatalog) {
    normalize::normalize_document(doc);
    table::analyze_tables(doc);

    let mut ds = design_system::build_design_system(doc, catalog);
    let body_size = ds.body_run.size_pt.unwrap_or(10.5);
    ds.pseudo_headings = heuristics::detect_pseudo_headings(&doc.blocks, body_size);
    doc.design_system = ds;

    doc.hints = diagnostics::build_diagnostics(doc);
}

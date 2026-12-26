//! Clean, idiomatic, guaranteed-compilable Typst draft emitter (`draft.typ`).

pub mod block;
pub mod escape;
pub mod inline;
pub mod math;
pub mod preamble;
pub mod table;

use std::collections::HashSet;

use crate::ir::ExtractedDocument;

pub(crate) struct TypstEmitter<'a> {
    pub doc: &'a ExtractedDocument,
    pub content_width_pt: f32,
    pub used_labels: HashSet<String>,
    pub out: String,
}

impl<'a> TypstEmitter<'a> {
    fn new(doc: &'a ExtractedDocument) -> Self {
        let content_width_pt = doc
            .sections
            .first()
            .map(|s| (s.width_pt - s.margin_left_pt - s.margin_right_pt).max(100.0))
            .unwrap_or(415.0);
        Self {
            doc,
            content_width_pt,
            used_labels: HashSet::new(),
            out: String::with_capacity(16 * 1024),
        }
    }

    pub fn with_sub_buffer<F>(&mut self, f: F) -> String
    where
        F: FnOnce(&mut Self),
    {
        let saved = std::mem::take(&mut self.out);
        f(self);
        std::mem::replace(&mut self.out, saved)
    }
}

pub fn emit_typst_draft(doc: &ExtractedDocument) -> String {
    let mut emitter = TypstEmitter::new(doc);
    preamble::emit_preamble(&mut emitter);

    let body_para = doc.design_system.body_para.clone();
    let content_width_pt = emitter.content_width_pt;
    let mut prev_was_list = false;

    for blk in &doc.blocks {
        let is_list = matches!(blk, crate::ir::Block::ListItem { .. });
        if !is_list && prev_was_list {
            emitter.out.push('\n');
        }
        block::emit_block(&mut emitter, blk, &body_para, false, content_width_pt);
        if !is_list {
            emitter.out.push('\n');
        }
        prev_was_list = is_list;
    }

    emitter.out
}

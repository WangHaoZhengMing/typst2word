//! Semantic + Visual Extractor (`CompiledTypstDocument` -> `DocumentIr`).
//!
//! Combines Typst's realized semantic store (`RealizedSemanticStore`), tag stream
//! (`Tag::Start(elem)`, `Tag::End(loc)`), pre-layout `CellGrid` semantics, and laid-out
//! `Frame` visual items (`TextItem`, `Shape`, `Image`, `GroupItem`, `Link`) to build a
//! target-independent `DocumentIr` with unified `NodeId`/`NodeOrigin` provenance and
//! 1-to-N `ReferenceLayout` measurements.

mod anchors;
mod context;
mod convert;
mod dispatch;
mod elements;
mod flow;
mod fonts;
mod frame_tree;
mod inline;
mod math;
mod page;
mod prescan;

pub use convert::color;
pub(crate) use context::ExtractorContext;

use typst::foundations::StyleChain;
use typst::layout::Point;

use compiler::compile::CompiledTypstDocument;
use compiler::world::TypstWorld;
use ir::{DocumentIr, FontEmbedMode, HAlignIr, PageSetupIr, normalize_document_ir};

use self::page::consolidate_page_sections;

/// Extract a complete, structurally normalized `DocumentIr` from a `CompiledTypstDocument` and `TypstWorld`
/// using the default font embedding mode ([`FontEmbedMode::Subset`]).
pub fn extract_document_ir(compiled: &CompiledTypstDocument, world: &TypstWorld) -> DocumentIr {
    extract_document_ir_with_embed_mode(compiled, world, FontEmbedMode::default())
}

/// Extract a complete, structurally normalized `DocumentIr` with an explicit [`FontEmbedMode`].
pub fn extract_document_ir_with_embed_mode(
    compiled: &CompiledTypstDocument,
    world: &TypstWorld,
    embed_mode: FontEmbedMode,
) -> DocumentIr {
    let mut ctx = ExtractorContext::new(compiled, world);
    let mut doc = ctx.extract(embed_mode);
    normalize_document_ir(&mut doc);
    doc
}

impl<'a> ExtractorContext<'a> {
    pub(crate) fn extract(&mut self, embed_mode: FontEmbedMode) -> DocumentIr {
        self.report.pages_count = self.compiled.document.pages().len();
        self.report.compiler_warnings = self
            .compiled
            .warnings
            .iter()
            .map(|w| w.message.to_string())
            .collect();

        // 1. Index bookmarks for all introspectable elements (`HeadingElem`, `FigureElem`,
        //    `EquationElem`, labelled elements, etc.).
        for elem in self.compiled.all_introspected() {
            if let Some(loc) = elem.location() {
                let bm = format!("_typst_loc_{:x}", loc.hash());
                self.anchors.bookmarks.insert(loc, bm.clone());
                if let Some(lbl) = elem.label() {
                    self.anchors
                        .label_bookmarks
                        .insert(lbl.resolve().as_str().to_string(), bm);
                }
            }
        }

        // 2. Pre-scan all page frames for detached `FrameParent` groups (footnotes & multi-frame continuations).
        for (page_idx, page) in self.compiled.document.pages().iter().enumerate() {
            self.collect_detached_parent_groups(page_idx, &page.frame, Point::zero());
        }

        // 3. Extract footnote bodies from `footnote_raw_groups` (sharing open stack across split pages!).
        self.anchors.footnotes = std::mem::take(&mut self.anchors.footnote_raw_groups)
            .into_iter()
            .map(|(fn_loc, groups)| {
                let mut fn_tree = Vec::new();
                let mut fn_stack = Vec::new();
                for (pos, grp) in groups {
                    self.append_frame_items_to_tree(&grp.frame, pos, &mut fn_tree, &mut fn_stack);
                }
                self.flush_open_stack(&mut fn_tree, &mut fn_stack);
                let blocks = self.extract_footnote_entry_blocks(&fn_tree);
                (fn_loc, blocks)
            })
            .collect();

        // 4. Extract document metadata and per-page setup/styles.
        let metadata = self.extract_metadata();
        let mut page_setups = Vec::new();
        let mut page_styles = Vec::new();
        let mut page_headings = Vec::new();
        let mut active_h1 = None;
        let mut active_h2 = None;
        let saved_groups = self.anchors.logical_child_groups.clone();
        for index in 0..self.compiled.document.pages().len() {
            self.anchors.logical_child_groups = saved_groups.clone();
            let frame = self.compiled.document.pages()[index].frame.clone();
            if let Some(styles) = Self::page_styles_from_frame(&frame) {
                self.doc_styles = styles;
            }
            page_styles.push(self.doc_styles.clone());
            let nodes = self.build_frame_tree(&frame, Point::zero());
            page_headings.push(self.collect_page_active_headings(
                &nodes,
                &mut active_h1,
                &mut active_h2,
            ));
            page_setups.push(self.extract_page_setup(index, &nodes));
        }
        self.anchors.logical_child_groups = saved_groups;
        self.anchors.pending_split_group = None;

        // Consolidate consecutive pages into Word sections.
        let section_plans =
            consolidate_page_sections(&page_setups, &page_styles, &page_headings);

        let mut sections: Vec<_> = section_plans
            .into_iter()
            .map(|(range, setup)| {
                self.current_page_index = range.start;
                if let Some(styles) = page_styles.get(range.start) {
                    self.doc_styles = styles.clone();
                }
                self.layout.content_left_pt = setup.margin_left_pt;
                self.layout.content_top_pt = setup.margin_top_pt;
                self.layout.content_right_pt =
                    (setup.width_pt - setup.margin_right_pt).max(setup.margin_left_pt + 36.0);
                self.layout.content_bottom_pt =
                    (setup.height_pt - setup.margin_bottom_pt).max(setup.margin_top_pt + 36.0);
                self.layout.page_width_pt = setup.width_pt;
                self.layout.mirror_margins = setup.mirror_margins;
                self.layout.page_columns = setup.columns;
                self.layout.active_columns = (setup.columns, 18.0);
                let nodes = self.build_document_frame_tree(range);
                let blocks = self.extract_blocks_from_nodes(&nodes, 0, HAlignIr::Left);
                ir::DocumentSectionIr {
                    page_setup: setup,
                    blocks,
                }
            })
            .collect();

        let (page_setup, blocks) = if !sections.is_empty() {
            let first = sections.remove(0);
            (first.page_setup, first.blocks)
        } else {
            (PageSetupIr::default(), Vec::new())
        };
        let anchors = self.extract_page_line_anchors();
        let font_metrics = self.collect_document_font_metrics();
        let embedded = self.collect_embedded_fonts(embed_mode);
        self.record_host_missing_font_warnings(&font_metrics, &embedded);
        self.report.font_embed_notes = embedded.notes;

        let cjk_latin_spacing = page_styles
            .first()
            .map(|styles| {
                StyleChain::new(styles)
                    .get(typst::text::TextElem::cjk_latin_spacing)
                    .is_auto()
            })
            .unwrap_or(true);

        let mut doc = DocumentIr::default();
        doc.sections = sections;
        doc.metadata = metadata;
        doc.page_setup = page_setup;
        doc.blocks = blocks;
        doc.cjk_latin_spacing = cjk_latin_spacing;
        doc.font_metrics = font_metrics;
        doc.math_font_family = self.fonts.math_font_family.take();
        doc.embedded_fonts = embedded.faces;
        doc.origins = std::mem::take(&mut self.layout.origins);
        doc.reference_layout = std::mem::take(&mut self.layout.reference_layout);
        doc.report = self.report.clone();
        doc.anchors = anchors;
        doc
    }
}

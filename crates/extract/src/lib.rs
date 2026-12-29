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
use typst::layout::{PagebreakElem, Parity, Point};

use compiler::compile::CompiledTypstDocument;
use compiler::ExportWorld;
use ir::{DocumentIr, FontEmbedMode, HAlignIr, PageSetupIr, SectionStartIr, normalize_document_ir};

use self::page::consolidate_page_sections;

/// Extract a complete, structurally normalized `DocumentIr` from a `CompiledTypstDocument` and `ExportWorld`
/// using the default font embedding mode ([`FontEmbedMode::Subset`]).
pub fn extract_document_ir(compiled: &CompiledTypstDocument, world: &dyn ExportWorld) -> DocumentIr {
    extract_document_ir_with_embed_mode(compiled, world, FontEmbedMode::default())
}

/// Extract a complete, structurally normalized `DocumentIr` with an explicit [`FontEmbedMode`].
pub fn extract_document_ir_with_embed_mode(
    compiled: &CompiledTypstDocument,
    world: &dyn ExportWorld,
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
        let num_pages = self.compiled.document.pages().len();
        let mut page_setups = Vec::with_capacity(num_pages);
        let mut page_styles = Vec::with_capacity(num_pages);
        let mut page_headings = Vec::with_capacity(num_pages);
        let mut trailing_parity_breaks: Vec<Option<Parity>> = Vec::with_capacity(num_pages);
        let mut page_is_visually_blank: Vec<bool> = Vec::with_capacity(num_pages);
        let mut active_h1 = None;
        let mut active_h2 = None;
        for index in 0..num_pages {
            let (frame, logical_page_num) = {
                let page = &self.compiled.document.pages()[index];
                (page.frame.clone(), page.number)
            };
            if let Some(styles) = Self::page_styles_from_frame(&frame) {
                self.doc_styles = styles;
            }
            page_styles.push(self.doc_styles.clone());
            let nodes = self.build_page_preview_tree(&frame);
            page_headings.push(self.collect_page_active_headings(
                &nodes,
                &mut active_h1,
                &mut active_h2,
            ));
            let mut setup = self.extract_page_setup(index, &nodes);
            if index == 0 {
                if logical_page_num != 1 {
                    setup.page_number_start = Some(logical_page_num);
                }
            } else {
                let prev_num = self.compiled.document.pages()[index - 1].number;
                if logical_page_num != prev_num.saturating_add(1) {
                    setup.page_number_start = Some(logical_page_num);
                }
            }
            trailing_parity_breaks.push(Self::page_trailing_parity_break(&nodes));
            page_is_visually_blank.push(Self::page_is_blank_visual(&setup, &nodes));
            page_setups.push(setup);
        }

        // Propagate `pagebreak(to: "odd" | "even")` into native Word `SectionStartIr` and
        // drop synthetic parity-padding blank pages inserted by Typst.
        let mut skip_parity_blank = vec![false; num_pages];
        for p in 0..num_pages {
            let Some(parity) = trailing_parity_breaks[p] else {
                continue;
            };
            if p + 1 >= num_pages {
                continue;
            }
            let target_p = if page_is_visually_blank[p + 1] && p + 2 < num_pages {
                skip_parity_blank[p + 1] = true;
                p + 2
            } else {
                p + 1
            };
            page_setups[target_p].section_start = match parity {
                Parity::Odd => SectionStartIr::OddPage,
                Parity::Even => SectionStartIr::EvenPage,
            };
        }

        let mut kept_page_indices = Vec::with_capacity(num_pages);
        let mut kept_setups = Vec::with_capacity(num_pages);
        let mut kept_styles = Vec::with_capacity(num_pages);
        let mut kept_headings = Vec::with_capacity(num_pages);
        for index in 0..num_pages {
            if skip_parity_blank[index] {
                continue;
            }
            kept_page_indices.push(index);
            kept_setups.push(page_setups[index].clone());
            kept_styles.push(page_styles[index].clone());
            kept_headings.push(page_headings[index].clone());
        }

        // Consolidate consecutive pages into Word sections.
        let section_plans =
            consolidate_page_sections(&kept_setups, &kept_styles, &kept_headings);

        let mut sections: Vec<_> = section_plans
            .into_iter()
            .map(|(range, setup)| {
                let first_orig = kept_page_indices.get(range.start).copied().unwrap_or(0);
                self.current_page_index = first_orig;
                if let Some(styles) = kept_styles.get(range.start) {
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
                let orig_slice = kept_page_indices
                    .get(range.clone())
                    .unwrap_or(&[]);
                let blocks = self.extract_section_pages(orig_slice, &page_is_visually_blank);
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

    /// Materialize intentional blank pages before redundant break cleanup. Typst
    /// has already removed weak breaks and parity padding is excluded by the caller.
    fn extract_section_pages(&mut self, pages: &[usize], blank: &[bool]) -> Vec<ir::BlockNode> {
        use ir::BlockNode;
        let mut blocks = Vec::new();
        let mut start = 0;
        while start < pages.len() {
            let empty = blank[pages[start]];
            let end = if empty {
                start + 1
            } else {
                (start + 1..pages.len())
                    .find(|&i| blank[pages[i]])
                    .unwrap_or(pages.len())
            };
            let nodes = self.build_document_frame_tree_for_pages(&pages[start..end]);
            let mut part = self.extract_blocks_from_nodes(&nodes, 0, HAlignIr::Left);
            if empty && part.iter().all(|b| matches!(b, BlockNode::PageBreak)) {
                part.clear();
                part.push(BlockNode::Paragraph {
                    id: ir::NodeId::UNSET,
                    content: Vec::new(),
                    bookmark: None,
                    style: ir::ParagraphStyleIr {
                        line_spacing_pt: Some(1.0),
                        space_after_pt: 0.0,
                        ..Default::default()
                    },
                });
            }
            if start > 0 {
                blocks.push(BlockNode::PageBreak);
            }
            blocks.append(&mut part);
            start = end;
        }
        blocks
    }

    fn page_trailing_parity_break(nodes: &[crate::frame_tree::TreeNode]) -> Option<Parity> {
        use crate::frame_tree::TreeNode;
        fn walk(nodes: &[TreeNode], trailing: &mut Option<Parity>) {
            for node in nodes {
                match node {
                    TreeNode::Text { text, .. } => {
                        if !text.text.trim().is_empty() {
                            *trailing = None;
                        }
                    }
                    TreeNode::Image { .. } => *trailing = None,
                    TreeNode::Shape { shape, .. } => {
                        if shape.fill.is_some() || shape.stroke.is_some() {
                            *trailing = None;
                        }
                    }
                    TreeNode::Group { children, .. } => walk(children, trailing),
                    TreeNode::Element { elem, children, .. } => {
                        if ExtractorContext::is_page_furniture_elem(elem)
                            || elem.is::<typst::layout::HideElem>()
                            || elem.is::<typst::model::FootnoteEntry>()
                        {
                            continue;
                        }
                        if let Some(pb) = elem.to_packed::<PagebreakElem>() {
                            if let Some(p) = pb.to.get(StyleChain::default()) {
                                *trailing = Some(p);
                            }
                            continue;
                        }
                        if elem.is::<typst::layout::BlockElem>()
                            || elem.is::<typst::layout::AlignElem>()
                            || elem.is::<typst::layout::PadElem>()
                            || elem.is::<typst::layout::ColumnsElem>()
                            || elem.is::<typst::model::ParElem>()
                            || elem.is::<typst::pdf::PdfMarkerTag>()
                            || elem.elem().name() == "context"
                        {
                            walk(children, trailing);
                        } else if !elem.is::<typst::layout::VElem>()
                            && !elem.is::<typst::layout::HElem>()
                            && !elem.is::<typst::text::LinebreakElem>()
                            && !elem.is::<typst::layout::ColbreakElem>()
                        {
                            *trailing = None;
                        }
                    }
                    TreeNode::Link { .. } => {}
                }
            }
        }
        let mut trailing = None;
        walk(nodes, &mut trailing);
        trailing
    }

    fn page_is_blank_visual(_setup: &PageSetupIr, nodes: &[crate::frame_tree::TreeNode]) -> bool {
        use crate::frame_tree::TreeNode;
        // Note: Typst's `#pagebreak(to: "odd" | "even")` emits synthetic parity-padding pages whose
        // body frame is empty even when `#set page(header: ..., footer: ...)` still renders running
        // furniture on that page. Because callers only skip pages immediately following an explicit
        // parity break (`trailing_parity_breaks[p]`), checking body visibility alone is safe.
        fn has_visible(nodes: &[TreeNode]) -> bool {
            for node in nodes {
                match node {
                    TreeNode::Text { text, .. } => {
                        if !text.text.trim().is_empty() {
                            return true;
                        }
                    }
                    TreeNode::Image { .. } => return true,
                    TreeNode::Shape { shape, .. } => {
                        if shape.fill.is_some() || shape.stroke.is_some() {
                            return true;
                        }
                    }
                    TreeNode::Group { children, .. } => {
                        if has_visible(children) {
                            return true;
                        }
                    }
                    TreeNode::Element { elem, children, .. } => {
                        if ExtractorContext::is_page_furniture_elem(elem)
                            || elem.is::<typst::layout::HideElem>()
                            || elem.is::<typst::model::FootnoteEntry>()
                            || elem.is::<PagebreakElem>()
                            || elem.is::<typst::layout::ColbreakElem>()
                        {
                            continue;
                        }
                        if elem.is::<typst::layout::BlockElem>()
                            || elem.is::<typst::layout::AlignElem>()
                            || elem.is::<typst::layout::PadElem>()
                            || elem.is::<typst::layout::ColumnsElem>()
                            || elem.is::<typst::model::ParElem>()
                            || elem.is::<typst::pdf::PdfMarkerTag>()
                            || elem.elem().name() == "context"
                        {
                            if has_visible(children) {
                                return true;
                            }
                        } else if !elem.is::<typst::layout::VElem>()
                            && !elem.is::<typst::layout::HElem>()
                            && !elem.is::<typst::text::LinebreakElem>()
                        {
                            return true;
                        }
                    }
                    TreeNode::Link { .. } => {}
                }
            }
            false
        }
        !has_visible(nodes)
    }
}

//! Block-level dispatch: routes `TreeNode`s and `Content` elements to their
//! dedicated extractors in `elements/` and `flow`.
//!
//! The order of checks in `extract_element_block` matters (artifacts and
//! unsupported elements first, CeTZ before generic layout containers, ...), so it
//! is kept as one explicit, routing-only `if` chain.

use typst::foundations::{Content, StyleChain};
use typst::introspection::Location;
use typst::layout::{
    AlignElem, ColbreakElem, ColumnsElem, GridElem, HideElem, LayoutElem, PadElem, PagebreakElem,
    Point, StackElem, VElem,
};
use typst::math::EquationElem;
use typst::model::{
    BibliographyElem, EnumElem, FigureElem, FootnoteEntry, HeadingElem, ListElem, OutlineElem,
    OutlineEntry, ParElem, QuoteElem, TableElem, TermsElem, TitleElem,
};
use typst::pdf::{ArtifactElem, ArtifactKind, PdfMarkerTag};
use typst::text::{RawElem, RawLine};
use typst::visualize::ImageElem;

use compiler::compile::is_cetz_span;
use crate::ExtractorContext;
use crate::frame_tree::TreeNode;
use ir::{BlockNode, HAlignIr, TableKindIr};

impl<'a> ExtractorContext<'a> {
    pub(crate) fn extract_block_from_node(
        &mut self,
        node: &TreeNode,
        blocks: &mut Vec<BlockNode>,
        list_level: usize,
        inherited_align: HAlignIr,
    ) {
        match node {
            TreeNode::Group {
                group,
                pos,
                children,
            } => {
                self.with_scope(|ctx| {
                    ctx.scope.group_origin_offset += *pos;
                    ctx.extract_group_block(
                        group,
                        *pos,
                        children,
                        blocks,
                        list_level,
                        inherited_align,
                    );
                });
            }
            TreeNode::Shape { shape, span, pos } => {
                if let Some(shape_ir) =
                    self.extract_raw_shape_item(shape, *span, *pos, Vec::new(), inherited_align)
                {
                    blocks.push(self.shape_ir_to_block(shape_ir, 20.0, inherited_align));
                }
            }
            TreeNode::Image {
                image,
                size,
                span,
                pos: _,
            } => {
                if let Some(img_ir) = self.extract_image_item(image, *size, *span, inherited_align)
                {
                    self.report.images_count += 1;
                    blocks.push(BlockNode::ImageBlock(img_ir));
                }
            }
            TreeNode::Element {
                elem,
                loc,
                pos,
                children,
            } => {
                self.with_scope(|ctx| {
                    if ctx.compiled.semantics.get(*loc).is_some() {
                        ctx.scope.active_scope_loc = Some(*loc);
                    }
                    let start = blocks.len();
                    ctx.extract_element_block(
                        elem,
                        *loc,
                        *pos,
                        children,
                        blocks,
                        list_level,
                        inherited_align,
                    );
                    if elem.label().is_some()
                        && (elem.is::<TableElem>()
                            || elem.is::<GridElem>()
                            || elem.is::<typst::layout::BlockElem>())
                        && let Some(name) = ctx.anchors.bookmarks.get(loc)
                    {
                        // Anchor to the first real paragraph, including the first table cell.
                        // A standalone carrier paragraph would change layout.
                        for block in &mut blocks[start..] {
                            if place_bookmark(block, name) {
                                break;
                            }
                        }
                    }
                });
            }
            TreeNode::Text { .. } | TreeNode::Link { .. } => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn extract_element_block(
        &mut self,
        elem: &Content,
        loc: Location,
        pos: Point,
        children: &[TreeNode],
        blocks: &mut Vec<BlockNode>,
        list_level: usize,
        inherited_align: HAlignIr,
    ) {
        // 1. Skip page furniture artifacts (headers, footers, page decorations) and footnote entries.
        if let Some(artifact) = elem.to_packed::<ArtifactElem>() {
            match artifact.kind.get(StyleChain::default()) {
                ArtifactKind::Header
                | ArtifactKind::Footer
                | ArtifactKind::Page
                | ArtifactKind::Background
                | ArtifactKind::Watermark
                | ArtifactKind::PageNumber
                | ArtifactKind::LineNumber
                | ArtifactKind::Bates
                | ArtifactKind::PaginationOther => return,
                ArtifactKind::Other | ArtifactKind::Layout | ArtifactKind::Redaction => {}
            }
        }
        if elem.is::<FootnoteEntry>() {
            return;
        }

        // 2. Unsupported elements (`AttachElem`, `HtmlElem`, `FrameElem`, `SkewElem`, `RepeatElem`) & `HideElem`.
        if let Some(unsupported) = self.check_unsupported_element(elem, loc) {
            blocks.push(BlockNode::UnsupportedBlock(unsupported));
            return;
        }
        if elem.is::<HideElem>() {
            return;
        }

        // 3. CeTZ canvas (`LayoutElem` or `ContextElem` inside `@preview/cetz`).
        if (elem.is::<LayoutElem>() || elem.elem().name() == "context")
            && (is_cetz_span(elem.span()) || Self::contains_cetz_shapes_recursive(children))
            && let Some(canvas) = self.extract_cetz_canvas(children, None, inherited_align)
        {
            self.report.cetz_canvases_count += 1;
            blocks.push(BlockNode::CetzCanvas(canvas));
            return;
        }

        // 4. Title (`#title[...]`).
        if elem.is::<TitleElem>() {
            self.extract_title_block(elem.span(), loc, children, blocks);
            return;
        }

        // 5. Heading (`= Heading`, `== Subheading`).
        if let Some(heading) = elem.to_packed::<HeadingElem>() {
            self.extract_heading_block(heading, loc, children, blocks, inherited_align);
            return;
        }

        // 6. Paragraph (`ParElem`).
        if let Some(par) = elem.to_packed::<ParElem>() {
            self.extract_paragraph_block(par, loc, children, blocks, list_level, inherited_align);
            return;
        }

        // 7. Lists (`ListElem`, `EnumElem`, `TermsElem`) & orphaned cross-page list markers.
        if let Some(list) = elem.to_packed::<ListElem>() {
            self.extract_list_block(list, loc, children, blocks, list_level);
            return;
        }
        if let Some(en) = elem.to_packed::<EnumElem>() {
            self.extract_enum_block(en, loc, children, blocks, list_level);
            return;
        }
        if let Some(terms) = elem.to_packed::<TermsElem>() {
            self.extract_terms_block(terms, loc, children, blocks, list_level);
            return;
        }
        if let Some(marker) = elem.to_packed::<PdfMarkerTag>()
            && self.try_extract_orphaned_list_marker(marker, children, blocks, list_level)
        {
            return;
        }

        // 8. Table (`TableElem`) and Grid (`GridElem`).
        if let Some(table) = elem.to_packed::<TableElem>() {
            let summary = table
                .summary
                .get_cloned(self.scoped_style_chain(Some(loc)))
                .map(|s| s.to_string());
            if let Some(table_ir) = self.extract_table_or_grid(
                table.grid.as_deref(),
                elem.span(),
                Some(loc),
                pos,
                TableKindIr::SemanticTable,
                summary,
                children,
                list_level,
                inherited_align,
            ) {
                self.report.tables_count += 1;
                blocks.push(BlockNode::Table(table_ir));
                return;
            }
        }
        if let Some(grid) = elem.to_packed::<GridElem>()
            && let Some(table_ir) = self.extract_table_or_grid(
                grid.grid.as_deref(),
                elem.span(),
                Some(loc),
                pos,
                TableKindIr::LayoutGrid,
                None,
                children,
                list_level,
                inherited_align,
            )
        {
            self.report.tables_count += 1;
            blocks.push(BlockNode::Table(table_ir));
            return;
        }

        // 9. Block Quote (`QuoteElem`).
        if let Some(quote) = elem.to_packed::<QuoteElem>()
            && quote.block.get(self.scoped_style_chain(Some(loc)))
        {
            self.extract_quote_block(quote, loc, children, blocks, list_level, inherited_align);
            return;
        }

        // 10. Fenced / Block Code (`RawElem`) or Cross-Page Split `RawLine`.
        //     When a `#show raw(block: true)` rule (e.g. `codelst`, `codly`) replaces the raw
        //     block with a line-numbered `table` or `grid`, let it fall through to generic
        //     container extraction so the styled box and multi-column table are preserved.
        if let Some(raw) = elem.to_packed::<RawElem>()
            && raw.block.get(self.scoped_style_chain(Some(loc)))
            && !Self::contains_table_or_grid(children)
        {
            let code_block = self.extract_code_block(raw, loc, children);
            self.report.code_blocks_count += 1;
            blocks.push(code_block);
            return;
        }
        if let Some(raw_line) = elem.to_packed::<RawLine>() {
            self.extract_orphan_raw_line_block(raw_line, loc, children, blocks);
            return;
        }

        // 11. Figure (`FigureElem`).
        if let Some(fig) = elem.to_packed::<FigureElem>() {
            let fig_block = self.extract_figure(fig, loc, children, list_level);
            self.report.figures_count += 1;
            blocks.push(fig_block);
            return;
        }

        // 12. Equation (`EquationElem`).
        if let Some(eq) = elem.to_packed::<EquationElem>() {
            let eq_ir = self.extract_equation(eq, loc, children);
            self.report.equations_count += 1;
            blocks.push(BlockNode::EquationBlock(eq_ir));
            return;
        }

        // 13. Native Shapes & Transforms (`RotateElem`, `ScaleElem`, `MoveElem`, `RectElem`, ...).
        if self.try_extract_shape_block(elem, pos, children, blocks, list_level, inherited_align) {
            return;
        }

        // 14. Image (`ImageElem`).
        if let Some(img_elem) = elem.to_packed::<ImageElem>()
            && let Some(img_ir) = self.extract_image_elem(img_elem, children, inherited_align)
        {
            self.report.images_count += 1;
            blocks.push(BlockNode::ImageBlock(img_ir));
            return;
        }

        // 15. Outline (`OutlineElem`, orphaned `OutlineEntry`) & Bibliography (`BibliographyElem`).
        if let Some(outline) = elem.to_packed::<OutlineElem>() {
            use typst::foundations::NativeElement as _;
            let chain = self.scoped_style_chain(Some(loc));
            let depth = (outline.target.get_cloned(chain).0 == HeadingElem::ELEM.select())
                .then(|| outline.depth.get(chain).map_or(9, |d| d.get()));
            let outline_block = self.extract_outline(children, depth);
            blocks.push(outline_block);
            return;
        }
        if elem.is::<OutlineEntry>() {
            let mut entries = Vec::new();
            let synthetic_node = TreeNode::Element {
                elem: elem.clone(),
                loc,
                pos,
                children: children.to_vec(),
            };
            self.collect_outline_entries(&synthetic_node, &mut entries);
            if !entries.is_empty() {
                if let Some(BlockNode::Outline {
                    entries: prev_entries,
                    ..
                }) = blocks.last_mut()
                {
                    prev_entries.extend(entries);
                } else {
                    blocks.push(BlockNode::Outline {
                        heading_depth: None,
                        title: None,
                        entries,
                    });
                }
            }
            return;
        }
        if elem.is::<BibliographyElem>() {
            let bib_block = self.extract_bibliography(loc, children);
            blocks.push(bib_block);
            return;
        }

        // 16. Explicit Pagebreak / Colbreak.
        if elem.is::<PagebreakElem>() {
            blocks.push(BlockNode::PageBreak);
            return;
        }
        if elem.is::<ColbreakElem>() {
            blocks.push(BlockNode::ColumnBreak);
            return;
        }
        if let Some(v) = elem.to_packed::<VElem>() {
            self.extract_v_elem_pagebreak(v, loc, pos, blocks);
            return;
        }

        // 17. Layout Containers (`AlignElem`, `PadElem`, `ColumnsElem`).
        if let Some(al) = elem.to_packed::<AlignElem>() {
            self.extract_align_container(al, loc, children, blocks, list_level);
            return;
        }
        if let Some(pad) = elem.to_packed::<PadElem>() {
            self.extract_pad_container(pad, loc, children, blocks, list_level, inherited_align);
            return;
        }
        if let Some(cols_elem) = elem.to_packed::<ColumnsElem>() {
            self.extract_columns_container(
                cols_elem,
                loc,
                children,
                blocks,
                list_level,
                inherited_align,
            );
            return;
        }
        if let Some(stack_elem) = elem.to_packed::<StackElem>() {
            self.extract_stack_container(
                stack_elem,
                loc,
                pos,
                children,
                blocks,
                list_level,
                inherited_align,
            );
            return;
        }

        // 18. Generic container fallback (recurse into children), honoring `BlockElem`
        // styled containers (`fill`/`stroke`), unstyled `inset` padding (`#block(inset: ...)[...]`),
        // explicit-height empty spacer blocks, `sticky`, and `breakable: false`.
        blocks.extend(self.extract_generic_container_block(
            elem,
            loc,
            pos,
            children,
            list_level,
            inherited_align,
        ));
    }
}

fn place_bookmark(block: &mut BlockNode, name: &str) -> bool {
    match block {
        BlockNode::Paragraph { content, .. } | BlockNode::Heading { content, .. } => {
            content.insert(0, ir::InlineNode::Bookmark(name.to_string()));
            true
        }
        BlockNode::Container(c) => c.body.iter_mut().any(|b| place_bookmark(b, name)),
        BlockNode::Table(t) => t
            .rows
            .iter_mut()
            .flat_map(|r| &mut r.cells)
            .flat_map(|c| &mut c.blocks)
            .any(|b| place_bookmark(b, name)),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use compiler::{CompiledTypstDocument, TypstWorld};
    use ir::BlockNode;

    use crate::extract_document_ir;

    #[test]
    fn outline_with_repeat_dot_leader_across_pages_emits_no_unsupported_blocks() {
        let mut src = String::from(
            r#"
#set page(paper: "a4", margin: 72pt)
#show outline.entry: it => link(
  it.element.location(),
  it.indented(
    it.prefix(),
    [#it.body() #box(width: 1fr, repeat([.])) #it.page()],
  ),
)
#outline(title: [Contents])
#pagebreak()
"#,
        );
        // Emit enough headings so the outline itself spans > 1 page.
        for i in 1..=65 {
            src.push_str(&format!("= Section {i}\nBody {i}.\n"));
        }

        let world = TypstWorld::from_str(&src, None);
        let compiled = CompiledTypstDocument::compile(&world).expect("compile");
        let doc = extract_document_ir(&compiled, &world);

        assert!(
            doc.report.unsupported_elements.is_empty(),
            "outline repeat must not emit unsupported elements: {:?}",
            doc.report.unsupported_elements
        );
        let has_unsupported_block = doc
            .blocks
            .iter()
            .chain(doc.sections.iter().flat_map(|s| s.blocks.iter()))
            .any(|b| matches!(b, BlockNode::UnsupportedBlock(_)));
        assert!(
            !has_unsupported_block,
            "multi-page outline must not produce UnsupportedBlock"
        );

        let entry_count: usize = doc
            .blocks
            .iter()
            .chain(doc.sections.iter().flat_map(|s| s.blocks.iter()))
            .filter_map(|b| match b {
                BlockNode::Outline { entries, .. } => Some(entries.len()),
                _ => None,
            })
            .sum();
        assert_eq!(entry_count, 65, "all 65 outline entries must be extracted");
    }
}

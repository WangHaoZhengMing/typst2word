//! `list` / `enum` / `terms` -> `BlockNode::List` / `Enum` / `Terms`.

use typst::foundations::{Packed, StyleChain};
use typst::introspection::Location;
use typst::model::{EnumElem, ListElem, ParElem, TermsElem};
use typst::pdf::{ArtifactElem, PdfMarkerTagKind};

use crate::ExtractorContext;
use crate::frame_tree::TreeNode;
use ir::{
    BlockLayoutSpanIr, BlockNode, EnumItemIr, HAlignIr, ListItemIr, NextBlockKindIr,
    NextBlockLayoutMeasureIr, SemanticRoleIr, TermItemIr, InlineNode, TextRunIr,
};

/// Shared intermediate item extracted from `PdfMarkerTagKind::ListItemLabel` + `ListItemBody`
/// before specializing into `ListItemIr` (bullet list) or `EnumItemIr` (numbered list).
struct RawExtractedListItem {
    marker_text: String,
    marker_runs: Vec<TextRunIr>,
    marker_width_pt: f64,
    blocks: Vec<BlockNode>,
    first_y: Option<(usize, f64, f64)>,
    last_y: Option<(usize, f64, f64)>,
}

impl<'a> ExtractorContext<'a> {
    /// A flattened block can contain whole lists. Its last paragraph may
    /// belong to the last item, including an item in a nested list.
    pub(crate) fn visit_flow_paragraphs(
        blocks: &mut [BlockNode],
        trailing: bool,
        visit: &mut impl FnMut(&mut ir::ParagraphStyleIr, bool),
    ) {
        let len = blocks.len();
        for (index, block) in blocks.iter_mut().enumerate() {
            let last = trailing && index + 1 == len;
            match block {
                BlockNode::Paragraph { style, .. } => visit(style, last),
                BlockNode::List { items, .. } => {
                    let count = items.len();
                    for (i, item) in items.iter_mut().enumerate() {
                        Self::visit_flow_paragraphs(&mut item.blocks, last && i + 1 == count, visit);
                    }
                }
                BlockNode::Enum { items, .. } => {
                    let count = items.len();
                    for (i, item) in items.iter_mut().enumerate() {
                        Self::visit_flow_paragraphs(&mut item.blocks, last && i + 1 == count, visit);
                    }
                }
                _ => {}
            }
        }
    }

    /// `ListElem` -> `BlockNode::List`.
    pub(crate) fn extract_list_block(
        &mut self,
        list: &Packed<ListElem>,
        loc: Location,
        children: &[TreeNode],
        blocks: &mut Vec<BlockNode>,
        list_level: usize,
    ) {
        let id = self.alloc_node_with_fragments(
            list.span(),
            Some(loc),
            Some(SemanticRoleIr::List),
            children,
        );
        let (tight, spacing_pt, indent_pt, body_indent_pt, items, max_label_w_pt, fallback) =
            self.with_parent_node(id, |ctx| {
                let chain = ctx.scoped_style_chain(Some(loc));
                let default_font_pt =
                    Self::resolve_length_pt(chain.get(typst::text::TextElem::size).0, 11.0);
                let tight = list.tight.get(chain);
                let spacing_pt =
                    Self::resolve_list_spacing_pt(list.spacing.get(chain), tight, chain);
                let mut indent_pt =
                    Self::resolve_length_pt(list.indent.get(chain), default_font_pt);
                if list_level == 0
                    && let Some(vis_indent) = ctx.node_left_offset_in_column(children)
                    && vis_indent <= 48.0
                {
                    indent_pt = indent_pt.max(vis_indent);
                }
                let body_indent_pt =
                    Self::resolve_length_pt(list.body_indent.get(chain), default_font_pt);
                let (items, max_label_w_pt) = ctx.extract_list_items(children, list_level);
                let fallback = if items.is_empty() && !children.is_empty() {
                    Some(ctx.extract_blocks_from_nodes(children, list_level, HAlignIr::Left))
                } else {
                    None
                };
                (
                    tight,
                    spacing_pt,
                    indent_pt,
                    body_indent_pt,
                    items,
                    max_label_w_pt,
                    fallback,
                )
            });
        if let Some(fallback) = fallback {
            blocks.extend(fallback);
            return;
        }
        let label_w = if max_label_w_pt > 0.5 {
            max_label_w_pt
        } else {
            6.0
        };
        let hanging_pt = (label_w + body_indent_pt).max(10.0);
        if !items.is_empty() {
            self.report.lists_count += 1;
            blocks.push(BlockNode::List {
                id,
                items,
                tight,
                level: list_level,
                spacing_pt,
                indent_pt,
                hanging_pt,
            });
        }
    }

    /// `EnumElem` -> `BlockNode::Enum`.
    pub(crate) fn extract_enum_block(
        &mut self,
        en: &Packed<EnumElem>,
        loc: Location,
        children: &[TreeNode],
        blocks: &mut Vec<BlockNode>,
        list_level: usize,
    ) {
        let id = self.alloc_node_with_fragments(
            en.span(),
            Some(loc),
            Some(SemanticRoleIr::Enum),
            children,
        );
        let (tight, spacing_pt, indent_pt, body_indent_pt, items, max_label_w_pt, fallback) =
            self.with_parent_node(id, |ctx| {
                let chain = ctx.scoped_style_chain(Some(loc));
                let default_font_pt =
                    Self::resolve_length_pt(chain.get(typst::text::TextElem::size).0, 11.0);
                let tight = en.tight.get(chain);
                let spacing_pt =
                    Self::resolve_list_spacing_pt(en.spacing.get(chain), tight, chain);
                let mut indent_pt =
                    Self::resolve_length_pt(en.indent.get(chain), default_font_pt);
                if list_level == 0
                    && let Some(vis_indent) = ctx.node_left_offset_in_column(children)
                    && vis_indent <= 48.0
                {
                    indent_pt = indent_pt.max(vis_indent);
                }
                let body_indent_pt =
                    Self::resolve_length_pt(en.body_indent.get(chain), default_font_pt);
                let (items, max_label_w_pt) =
                    ctx.extract_enum_items(en, Some(loc), children, list_level);
                let fallback = if items.is_empty() && !children.is_empty() {
                    Some(ctx.extract_blocks_from_nodes(children, list_level, HAlignIr::Left))
                } else {
                    None
                };
                (
                    tight,
                    spacing_pt,
                    indent_pt,
                    body_indent_pt,
                    items,
                    max_label_w_pt,
                    fallback,
                )
            });
        if let Some(fallback) = fallback {
            blocks.extend(fallback);
            return;
        }
        let label_w = if max_label_w_pt > 0.5 {
            max_label_w_pt
        } else {
            11.0
        };
        let hanging_pt = (label_w + body_indent_pt).max(15.0);
        if !items.is_empty() {
            self.report.lists_count += 1;
            blocks.push(BlockNode::Enum {
                id,
                items,
                tight,
                level: list_level,
                spacing_pt,
                indent_pt,
                hanging_pt,
            });
        }
    }

    fn resolve_list_spacing_pt(
        spacing: typst::foundations::Smart<typst::layout::Length>,
        tight: bool,
        chain: StyleChain,
    ) -> Option<f64> {
        let default_font_pt =
            Self::resolve_length_pt(chain.get(typst::text::TextElem::size).0, 11.0);
        let leading_pt =
            Self::resolve_length_pt(chain.get(typst::model::ParElem::leading), default_font_pt);
        let raw_pt = match spacing {
            typst::foundations::Smart::Custom(len) => Self::resolve_length_pt(len, default_font_pt),
            typst::foundations::Smart::Auto if !tight => {
                match chain.get(typst::layout::BlockElem::above) {
                    typst::foundations::Smart::Custom(typst::layout::Spacing::Rel(rel)) => {
                        Self::resolve_length_pt(rel.abs, default_font_pt)
                    }
                    _ => Self::resolve_length_pt(
                        chain.get(typst::model::ParElem::spacing),
                        default_font_pt,
                    ),
                }
            }
            typst::foundations::Smart::Auto => return None,
        };
        Some((raw_pt - leading_pt).max(0.0))
    }

    /// `TermsElem` -> `BlockNode::Terms`.
    pub(crate) fn extract_terms_block(
        &mut self,
        terms: &Packed<TermsElem>,
        loc: Location,
        children: &[TreeNode],
        blocks: &mut Vec<BlockNode>,
        list_level: usize,
    ) {
        let id = self.alloc_node_with_fragments(
            terms.span(),
            Some(loc),
            Some(SemanticRoleIr::Terms),
            children,
        );
        let (tight, items, fallback) = self.with_parent_node(id, |ctx| {
            let chain = ctx.scoped_style_chain(Some(loc));
            let tight = terms.tight.get(chain);
            let items = ctx.extract_term_items(children, list_level);
            let fallback = if items.is_empty() && !children.is_empty() {
                Some(ctx.extract_blocks_from_nodes(children, list_level, HAlignIr::Left))
            } else {
                None
            };
            (tight, items, fallback)
        });
        if let Some(fallback) = fallback {
            blocks.extend(fallback);
            return;
        }
        if !items.is_empty() {
            self.report.lists_count += 1;
            blocks.push(BlockNode::Terms { id, items, tight });
        }
    }

    pub(crate) fn extract_list_items(
        &mut self,
        children: &[TreeNode],
        list_level: usize,
    ) -> (Vec<ListItemIr>, f64) {
        let (raw_items, max_label_w_pt) = self.extract_raw_list_items(children, list_level, "•");
        let items = raw_items
            .into_iter()
            .map(|raw| ListItemIr {
                marker: raw.marker_text,
                marker_runs: raw.marker_runs,
                blocks: raw.blocks,
            })
            .collect();
        (items, max_label_w_pt)
    }

    pub(crate) fn extract_enum_items(
        &mut self,
        en: &Packed<EnumElem>,
        loc_opt: Option<Location>,
        children: &[TreeNode],
        list_level: usize,
    ) -> (Vec<EnumItemIr>, f64) {
        let chain = self.scoped_style_chain(loc_opt);
        let start_num = en.start.get(chain).unwrap_or(1);
        let (number_align, _) = Self::alignment_to_ir(typst::foundations::Smart::Custom(
            en.number_align.get(chain),
        ));
        let mut counter = start_num;
        let (raw_items, max_label_w_pt) = self.extract_raw_list_items(children, list_level, "1.");
        let items = raw_items
            .into_iter()
            .map(|raw| {
                let parsed_num = raw
                    .marker_text
                    .trim_matches(|c: char| !c.is_ascii_digit())
                    .parse::<u64>()
                    .ok()
                    .or(Some(counter));
                counter = counter.saturating_add(1);
                let mut item = EnumItemIr {
                    number: parsed_num,
                    marker_text: raw.marker_text,
                    marker_runs: raw.marker_runs,
                    marker_align: number_align,
                    marker_offset_pt: 0.0,
                    blocks: raw.blocks,
                };
                item.widen_marker_column(max_label_w_pt - raw.marker_width_pt);
                item
            })
            .collect();
        (items, max_label_w_pt)
    }

    pub(crate) fn list_marker_runs(&mut self, children: &[TreeNode]) -> Vec<TextRunIr> {
        self.extract_inlines_flat_with_bold(children, false)
            .into_iter()
            .filter_map(|node| match node {
                InlineNode::Text(run) => Some(run),
                _ => None,
            })
            .collect()
    }

    pub(crate) fn list_body_align(&self) -> HAlignIr {
        if self.scoped_style_chain(None).get(ParElem::justify) {
            HAlignIr::Justify
        } else {
            HAlignIr::Left
        }
    }

    fn extract_raw_list_items(
        &mut self,
        children: &[TreeNode],
        list_level: usize,
        default_marker: &str,
    ) -> (Vec<RawExtractedListItem>, f64) {
        let mut items = Vec::new();
        let mut current_marker = default_marker.to_string();
        let mut marker_runs = Vec::new();
        let mut marker_width_pt = 0.0;
        let body_align = self.list_body_align();
        let right_inset = self.layout.parent_node_stack.last()
            .and_then(|id| self.layout.origins.get(id))
            .and_then(|origin| origin.typst_location)
            .and_then(|loc| self.layout.list_right_insets.get(&loc).copied());
        let mut max_label_w_pt = 0.0_f64;

        let mut flat_markers = Vec::new();
        Self::collect_pdf_marker_elements(children, &mut flat_markers);

        for (kind, marker_children) in flat_markers {
            match kind {
                PdfMarkerTagKind::ListItemLabel => {
                    let (_, _, w_pt, _) = Self::estimate_nodes_bbox(&marker_children);
                    max_label_w_pt = max_label_w_pt.max(w_pt);
                    marker_width_pt = w_pt;
                    marker_runs = self.list_marker_runs(&marker_children);
                    let txt = Self::nodes_to_plain_text(&marker_children)
                        .trim()
                        .to_string();
                    if !txt.is_empty() {
                        current_marker = txt;
                    }
                }
                PdfMarkerTagKind::ListItemBody => {
                    let first_y = self.nodes_first_page_top_y(&marker_children);
                    let last_y = self.nodes_last_page_bottom_y(&marker_children);
                    let mut blocks = self.extract_blocks_from_nodes(
                        &marker_children,
                        list_level + 1,
                        body_align,
                    );
                    // Short, untagged item bodies often end well before the
                    // column edge. Their unused width is not a right inset.
                    if let [BlockNode::Paragraph { id, style, .. }] = blocks.as_mut_slice()
                        && self.layout.origins.get(id).is_some_and(|o| o.typst_location.is_none())
                        && self.layout.reference_layout.get(id)
                            .and_then(|layout| layout.paragraph_lines.as_ref())
                            .is_some_and(|lines| lines.line_count == 1)
                    {
                        style.right_indent_pt = 0.0;
                    }
                    if let Some(inset) = right_inset {
                        Self::visit_flow_paragraphs(&mut blocks, true, &mut |style, _| {
                            style.right_indent_pt += inset;
                        });
                    }
                    items.push(RawExtractedListItem {
                        marker_text: current_marker.clone(),
                        marker_runs: std::mem::take(&mut marker_runs),
                        marker_width_pt,
                        blocks,
                        first_y,
                        last_y,
                    });
                }
                _ => {}
            }
        }

        for i in 0..items.len().saturating_sub(1) {
            let span_a = BlockLayoutSpanIr::from_start_end(items[i].first_y, items[i].last_y);
            let span_b =
                BlockLayoutSpanIr::from_start_end(items[i + 1].first_y, items[i + 1].last_y);
            let measure = NextBlockLayoutMeasureIr {
                kind: NextBlockKindIr::ListItemSibling {
                    list_level,
                    active_columns: self.layout.active_columns.0,
                    prev_item_block_count: items[i].blocks.len(),
                    next_item_starts_with_paragraph: matches!(
                        items[i + 1].blocks.first(),
                        Some(BlockNode::Paragraph { .. })
                    ),
                },
                span: span_b,
                prev_font_pt: 11.0,
                next_font_pt: 11.0,
            };
            self.record_trailing_transition_on_last_block(&mut items[i].blocks, span_a, measure);
        }

        (items, max_label_w_pt)
    }

    pub(crate) fn extract_term_items(
        &mut self,
        children: &[TreeNode],
        list_level: usize,
    ) -> Vec<TermItemIr> {
        let mut items = Vec::new();
        let mut term_bodies = Vec::new();
        Self::collect_pdf_marker_elements(children, &mut term_bodies);

        for (kind, body_children) in term_bodies {
            if matches!(kind, PdfMarkerTagKind::TermsItemBody) {
                let mut term_inlines = Vec::new();
                let mut desc_nodes = Vec::new();
                for child in body_children {
                    if Self::is_pdf_marker(&child, |k| {
                        matches!(k, PdfMarkerTagKind::TermsItemLabel)
                    }) {
                        if let TreeNode::Element {
                            children: lbl_children,
                            ..
                        } = &child
                        {
                            term_inlines = self.extract_inlines_flat(lbl_children);
                        }
                    } else if let TreeNode::Element { elem, .. } = &child
                        && elem.is::<ArtifactElem>()
                    {
                        // Skip the separator artifact between term and description.
                        continue;
                    } else {
                        desc_nodes.push(child);
                    }
                }
                let description =
                    self.extract_blocks_from_nodes(&desc_nodes, list_level + 1, HAlignIr::Left);
                items.push(TermItemIr {
                    term: term_inlines,
                    description,
                });
            }
        }

        items
    }
}

#[cfg(test)]
mod tests {
    use compiler::{TypstWorld, compile_world};
    use ir::{BlockNode, InlineNode};

    use crate::extract_document_ir;

    fn collect_text(blocks: &[BlockNode], out: &mut String) {
        for b in blocks {
            match b {
                BlockNode::Paragraph { content, .. } => {
                    for inl in content {
                        if let InlineNode::Text(r) = inl {
                            out.push_str(&r.text);
                        }
                    }
                }
                BlockNode::Table(t) => {
                    for r in &t.rows {
                        for c in &r.cells {
                            collect_text(&c.blocks, out);
                        }
                    }
                }
                BlockNode::Container(c) => collect_text(&c.body, out),
                BlockNode::List { items, .. } => {
                    for it in items {
                        collect_text(&it.blocks, out);
                    }
                }
                BlockNode::Enum { items, .. } => {
                    for it in items {
                        collect_text(&it.blocks, out);
                    }
                }
                _ => {}
            }
        }
    }

    #[test]
    fn custom_grid_show_list_falls_back_without_dropping_items() {
        let src = r#"
#set page(width: 400pt, height: 400pt)
#show list: it => {
  grid(
    columns: (auto, 1fr),
    column-gutter: 0.5em,
    ..it.children.map(child => ([•], child.body)).flatten(),
  )
}
- Custom alpha item
- Custom beta item
"#;
        let world = TypstWorld::from_str(src, None);
        let compiled = compile_world(&world).expect("compile");
        let doc = extract_document_ir(&compiled, &world);
        let mut all_text = String::new();
        collect_text(&doc.blocks, &mut all_text);
        assert!(
            all_text.contains("Custom alpha item") && all_text.contains("Custom beta item"),
            "custom show-list content must not be dropped: {all_text:?}"
        );
    }
}

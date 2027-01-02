//! Block-level flow orchestration:
//! - `mod.rs`: walking `TreeNode` sequences and coalescing stray inline nodes into paragraphs
//! - `spacing.rs`: inter-block vertical spacing measurements and adjustments
//! - `merge.rs`: merging cross-page split styled container blocks and orphaned list markers

mod merge;
mod spacing;

use typst::foundations::StyleChain;
use typst::layout::{GridElem, GroupItem};
use typst::math::EquationElem;
use typst::model::{
    CiteGroup, DirectLinkElem, EmphElem, EnumElem, FigureElem, FootnoteElem, FootnoteEntry,
    HeadingElem, LinkElem, LinkMarker, ListElem, ParElem, RefElem, StrongElem, TableElem,
    TermsElem,
};
use typst::pdf::{ArtifactElem, PdfMarkerTag};
use typst::syntax::Span;
use typst::text::{
    HighlightElem, OverlineElem, RawElem, SmallcapsElem, StrikeElem, SubElem, SuperElem,
    UnderlineElem,
};
use typst::visualize::LineElem;

use compiler::compile::is_cetz_span;
use crate::ExtractorContext;
use crate::frame_tree::TreeNode;
use crate::inline::ActiveInlineState;
use ir::{BlockNode, HAlignIr, ParagraphStyleIr, SemanticRoleIr};

impl<'a> ExtractorContext<'a> {
    pub(crate) fn extract_blocks_from_nodes(
        &mut self,
        nodes: &[TreeNode],
        list_level: usize,
        inherited_align: HAlignIr,
    ) -> Vec<BlockNode> {
        let coalesced_storage = crate::elements::table::coalesce_split_table_fragments(nodes);
        let nodes = coalesced_storage.as_deref().unwrap_or(nodes);
        let mut blocks = Vec::new();
        let mut stray_inlines: Vec<TreeNode> = Vec::new();
        let mut block_source_spans: Vec<(
            usize,
            Option<(usize, f64, f64)>,
            Option<(usize, f64, f64)>,
        )> = Vec::new();

        let mut idx = 0;
        while idx < nodes.len() {
            let node = &nodes[idx];
            if self.is_footnote_separator_node(nodes, idx) {
                idx += 1;
                continue;
            }
            if matches!(blocks.last(), Some(BlockNode::CodeBlock { .. }))
                && stray_inlines.is_empty()
                && matches!(node, TreeNode::Element { elem, .. } if elem.is::<typst::text::LinebreakElem>())
            {
                idx += 1;
                continue;
            }
            if Self::is_stray_inline_node_at(nodes, idx, !stray_inlines.is_empty()) {
                stray_inlines.push(node.clone());
                idx += 1;
                continue;
            }
            if !stray_inlines.is_empty() {
                let is_raw_line = matches!(
                    node,
                    TreeNode::Element { elem, .. } if elem.is::<typst::text::RawLine>()
                );
                if is_raw_line {
                    let only_breaks = stray_inlines.iter().all(|n| {
                        matches!(n, TreeNode::Element { elem, .. } if elem.is::<typst::text::LinebreakElem>())
                    });
                    if !only_breaks {
                        let mut runs = Vec::new();
                        Self::collect_raw_line_runs(&stray_inlines, &mut runs);
                        if !runs.is_empty() {
                            self.append_or_create_orphan_raw_line(
                                Span::detached(),
                                None,
                                &stray_inlines,
                                runs,
                                &mut blocks,
                            );
                        }
                    }
                    stray_inlines.clear();
                } else {
                    let first_y = self.nodes_first_page_top_y(&stray_inlines);
                    let last_y = self.nodes_last_page_bottom_y(&stray_inlines);
                    let before_len = blocks.len();
                    self.flush_stray_inlines(&mut stray_inlines, &mut blocks, inherited_align);
                    if blocks.len() > before_len {
                        block_source_spans.push((blocks.len() - 1, first_y, last_y));
                    }
                }
            }
            if list_level == 0
                && self.scope.active_group_bounds_pt.is_none()
                && let Some((consumed, run_page_idx, mut placed_block)) =
                    self.try_extract_placed_page_run(&nodes[idx..], list_level, inherited_align)
            {
                let will_pagebreak = self.should_insert_pagebreak_after_placed_run(
                    &nodes[idx + consumed..],
                    run_page_idx,
                );
                let next_is_break = self
                    .peek_next_non_ignorable_node(&nodes[idx + consumed..])
                    .is_some_and(|n| {
                        matches!(
                            n,
                            TreeNode::Element { elem, .. }
                                if elem.is::<typst::layout::PagebreakElem>()
                                    || elem.is::<typst::layout::ColbreakElem>()
                        )
                    });
                let has_same_page_flow = !will_pagebreak
                    && !next_is_break
                    && self
                        .peek_next_non_ignorable_node(&nodes[idx + consumed..])
                        .is_some();
                if has_same_page_flow
                    && let BlockNode::Paragraph { content, .. } = &mut placed_block
                {
                    for inl in content.iter_mut() {
                        match inl {
                            ir::InlineNode::ImageInline(img) => img.placed_behind_text = true,
                            ir::InlineNode::ShapeInline(sh) if sh.body.is_empty() => {
                                sh.placed_behind_text = true;
                            }
                            _ => {}
                        }
                    }
                }
                blocks.push(placed_block);
                if will_pagebreak && !matches!(blocks.last(), Some(BlockNode::PageBreak)) {
                    blocks.push(BlockNode::PageBreak);
                }
                idx += consumed;
                continue;
            }
            let before_len = blocks.len();
            let only_placed_before = list_level == 0
                && self.scope.active_region_height_pt.is_none()
                && self.scope.active_group_bounds_pt.is_none()
                && blocks.iter().any(Self::is_zero_flow_placed_carrier)
                && blocks
                    .iter()
                    .all(|b| Self::is_zero_flow_placed_carrier(b) || matches!(b, BlockNode::PageBreak));
            self.extract_block_from_node(node, &mut blocks, list_level, inherited_align);
            if blocks.len() > before_len {
                let single_slice = std::slice::from_ref(node);
                let first_y = self.nodes_first_page_top_y(single_slice);
                let last_y = self.nodes_last_page_bottom_y(single_slice);
                let mut span_idx = blocks.len() - 1;
                if only_placed_before
                    && let Some((_, top_y, _)) = first_y
                    && !matches!(blocks[before_len], BlockNode::PageBreak)
                    && !matches!(
                        &blocks[before_len],
                        BlockNode::Paragraph { content, style, .. }
                            if content.is_empty() && style.line_spacing_pt.is_some()
                    )
                {
                    let page_va_top = self
                        .scoped_style_chain(None)
                        .get(typst::layout::AlignElem::alignment)
                        .y()
                        .is_none_or(|y| y == typst::layout::VAlignment::Top);
                    let existing_before = match &blocks[before_len] {
                        BlockNode::Paragraph { style, .. } => style.space_before_pt,
                        _ => 0.0,
                    };
                    let top_gap = (top_y - self.layout.content_top_pt - existing_before).max(0.0);
                    let max_gap = self.current_page_content_height_pt() * 0.85;
                    if page_va_top && (8.0..max_gap).contains(&top_gap) {
                        blocks.insert(
                            before_len,
                            BlockNode::Paragraph {
                                id: ir::NodeId::UNSET,
                                content: Vec::new(),
                                style: ir::ParagraphStyleIr {
                                    line_spacing_pt: Some(top_gap),
                                    space_before_pt: 0.0,
                                    space_after_pt: 0.0,
                                    resolved_font_size_pt: None,
                                    ..Default::default()
                                },
                                bookmark: None,
                            },
                        );
                        span_idx += 1;
                    }
                }
                block_source_spans.push((span_idx, first_y, last_y));
            }
            idx += 1;
        }

        if !stray_inlines.is_empty() {
            let first_y = self.nodes_first_page_top_y(&stray_inlines);
            let last_y = self.nodes_last_page_bottom_y(&stray_inlines);
            let before_len = blocks.len();
            self.flush_stray_inlines(&mut stray_inlines, &mut blocks, inherited_align);
            if blocks.len() > before_len {
                block_source_spans.push((blocks.len() - 1, first_y, last_y));
            }
        }

        self.record_inter_block_pdf_gaps(&mut blocks, &block_source_spans);
        blocks
    }

    fn node_contains_footnote_entry(node: &TreeNode) -> bool {
        match node {
            TreeNode::Element { elem, children, .. } => {
                elem.is::<FootnoteEntry>()
                    || children.iter().any(Self::node_contains_footnote_entry)
            }
            TreeNode::Group { children, .. } => {
                children.iter().any(Self::node_contains_footnote_entry)
            }
            _ => false,
        }
    }

    fn node_has_text_or_image(node: &TreeNode) -> bool {
        match node {
            TreeNode::Text { .. } | TreeNode::Image { .. } => true,
            TreeNode::Element { children, .. } | TreeNode::Group { children, .. } => {
                children.iter().any(Self::node_has_text_or_image)
            }
            _ => false,
        }
    }

    fn node_horizontal_rule_info(node: &TreeNode) -> (bool, bool) {
        match node {
            TreeNode::Shape { shape, span, .. } => {
                let sz = shape.geometry.bbox(None).size();
                let is_horiz = sz.y.to_pt().abs() <= 2.0 && sz.x.to_pt().abs() > 20.0;
                (is_horiz, is_horiz && span.is_detached())
            }
            TreeNode::Element { elem, children, .. } => {
                let is_artifact = elem.is::<ArtifactElem>();
                let is_line = elem.is::<LineElem>();
                let mut any_horiz = is_line;
                let mut any_detached = is_line && elem.span().is_detached();
                for ch in children {
                    let (ch_h, ch_d) = Self::node_horizontal_rule_info(ch);
                    any_horiz |= ch_h;
                    any_detached |= ch_d;
                }
                (any_horiz, any_horiz && (is_artifact || any_detached))
            }
            TreeNode::Group { children, .. } => {
                let mut any_horiz = false;
                let mut any_detached = false;
                for ch in children {
                    let (ch_h, ch_d) = Self::node_horizontal_rule_info(ch);
                    any_horiz |= ch_h;
                    any_detached |= ch_d;
                }
                (any_horiz, any_detached)
            }
            _ => (false, false),
        }
    }

    fn is_footnote_separator_node(&self, nodes: &[TreeNode], idx: usize) -> bool {
        let node = &nodes[idx];
        if let TreeNode::Element { elem, .. } = node
            && elem.is::<LineElem>()
            && nodes
                .get(idx + 1)
                .is_some_and(Self::node_contains_footnote_entry)
        {
            return true;
        }
        if self.anchors.footnote_top_y_by_page.is_empty() || Self::node_has_text_or_image(node) {
            return false;
        }
        let (has_horiz_rule, is_artifact_or_detached) = Self::node_horizontal_rule_info(node);
        if !has_horiz_rule || !is_artifact_or_detached {
            return false;
        }
        let slice = std::slice::from_ref(node);
        if let (Some((p1, top_y, _)), Some((p2, bot_y, _))) = (
            self.nodes_first_page_top_y(slice),
            self.nodes_last_page_bottom_y(slice),
        ) && p1 == p2
            && (bot_y - top_y).abs() <= 2.5
            && let Some(&fn_top_y) = self.anchors.footnote_top_y_by_page.get(&p1)
        {
            let gap_to_fn = fn_top_y - bot_y;
            if (-2.0..=28.0).contains(&gap_to_fn) {
                return true;
            }
        }
        false
    }

    pub(crate) fn is_stray_inline_node_at(
        nodes: &[TreeNode],
        idx: usize,
        has_preceding_inline: bool,
    ) -> bool {
        let node = &nodes[idx];
        if Self::is_stray_inline_node(node) {
            return true;
        }
        if let TreeNode::Group {
            group, children, ..
        } = node
            && Self::is_inline_box_group(group, children)
        {
            let prev_same_line = has_preceding_inline
                && idx > 0
                && Self::nodes_share_horizontal_line(&nodes[idx - 1], node);
            let next_same_line = nodes.get(idx + 1).is_some_and(|n| {
                (Self::is_stray_inline_node(n)
                    || matches!(
                        n,
                        TreeNode::Group {
                            group: g,
                            children: c,
                            ..
                        } if Self::is_inline_box_group(g, c)
                    ))
                    && Self::nodes_share_horizontal_line(node, n)
            });
            if prev_same_line || next_same_line || group.frame.size().y.to_pt() <= 4.0 {
                return true;
            }
        }
        if let Some((x, y)) = Self::small_inline_shape_pos(node) {
            let prev_same_row = idx > 0
                && has_preceding_inline
                && Self::small_inline_shape_pos(&nodes[idx - 1])
                    .is_some_and(|(px, py)| (y - py).abs() <= 10.0 && (x - px).abs() > 1.0);
            let next_same_row = nodes
                .get(idx + 1)
                .and_then(Self::small_inline_shape_pos)
                .is_some_and(|(nx, ny)| (y - ny).abs() <= 10.0 && (nx - x).abs() > 1.0);
            if prev_same_row || next_same_row {
                return true;
            }
        }
        false
    }

    fn small_inline_shape_pos(node: &TreeNode) -> Option<(f64, f64)> {
        if let TreeNode::Element {
            elem,
            pos,
            children,
            ..
        } = node
            && Self::is_native_shape_elem(elem)
            && !elem.is::<LineElem>()
        {
            for ch in children {
                if let TreeNode::Shape { shape, .. } = ch {
                    let sz = shape.geometry.bbox(None).size();
                    if sz.x.to_pt().abs() <= 26.0 && sz.y.to_pt().abs() <= 26.0 {
                        return Some((pos.x.to_pt(), pos.y.to_pt()));
                    }
                }
            }
        }
        None
    }

    fn nodes_share_horizontal_line(a: &TreeNode, b: &TreeNode) -> bool {
        let (ax, ay, aw, ah) = Self::estimate_nodes_bbox(std::slice::from_ref(a));
        let (bx, by, bw, bh) = Self::estimate_nodes_bbox(std::slice::from_ref(b));
        if aw <= 0.0 || bw <= 0.0 || ah <= 0.0 || bh <= 0.0 {
            return false;
        }
        let y_overlap = (ay + ah).min(by + bh) - ay.max(by);
        let min_h = ah.min(bh);
        let x_overlap = (ax + aw).min(bx + bw) - ax.max(bx);
        let min_w = aw.min(bw);
        y_overlap >= (min_h * 0.4).max(2.5) && (ah > 28.0 || bh > 28.0 || x_overlap <= min_w * 0.5)
    }

    pub(crate) fn is_inline_box_group(group: &GroupItem, children: &[TreeNode]) -> bool {
        let sz = group.frame.size();
        if sz.y.to_pt() > 26.0 || sz.x.to_pt() <= 0.0 || sz.x.to_pt() > 300.0 {
            return false;
        }
        !(Self::is_cetz_group_nodes(children)
            || Self::is_direct_table_or_code_container(children)
            || Self::contains_block_elements(children))
    }

    fn contains_block_elements(nodes: &[TreeNode]) -> bool {
        for node in nodes {
            match node {
                TreeNode::Element { elem, children, .. } => {
                    if elem.is::<ParElem>()
                        || elem.is::<HeadingElem>()
                        || elem.is::<TableElem>()
                        || elem.is::<GridElem>()
                        || elem.is::<ListElem>()
                        || elem.is::<EnumElem>()
                        || elem.is::<TermsElem>()
                        || elem.is::<FigureElem>()
                        || elem.is::<LineElem>()
                        || elem.is::<PdfMarkerTag>()
                        || (elem.is::<EquationElem>()
                            && elem
                                .to_packed::<EquationElem>()
                                .unwrap()
                                .block
                                .get(StyleChain::default()))
                        || (elem.is::<RawElem>()
                            && elem
                                .to_packed::<RawElem>()
                                .unwrap()
                                .block
                                .get(StyleChain::default()))
                    {
                        return true;
                    }
                    if Self::contains_block_elements(children) {
                        return true;
                    }
                }
                TreeNode::Group { children, .. } => {
                    if Self::contains_block_elements(children) {
                        return true;
                    }
                }
                _ => {}
            }
        }
        false
    }

    pub(crate) fn is_stray_inline_node(node: &TreeNode) -> bool {
        match node {
            TreeNode::Text { .. } | TreeNode::Link { .. } => true,
            TreeNode::Element { elem, children, .. } => {
                elem.is::<typst::introspection::CounterDisplayElem>() || elem.is::<StrongElem>()
                    || elem.is::<EmphElem>()
                    || elem.is::<UnderlineElem>()
                    || elem.is::<StrikeElem>()
                    || elem.is::<OverlineElem>()
                    || elem.is::<HighlightElem>()
                    || elem.is::<SubElem>()
                    || elem.is::<SuperElem>()
                    || elem.is::<SmallcapsElem>()
                    || elem.is::<LinkMarker>()
                    || elem.is::<LinkElem>()
                    || elem.is::<DirectLinkElem>()
                    || elem.is::<RefElem>()
                    || elem.is::<CiteGroup>()
                    || elem.is::<FootnoteElem>()
                    || (elem.is::<EquationElem>()
                        && !elem
                            .to_packed::<EquationElem>()
                            .unwrap()
                            .block
                            .get(StyleChain::default()))
                    || (elem.is::<RawElem>()
                        && !elem
                            .to_packed::<RawElem>()
                            .unwrap()
                            .block
                            .get(StyleChain::default()))
                    || (elem.is::<typst::layout::BoxElem>()
                        && !Self::contains_block_elements(children))
                    || elem.is::<typst::text::LinebreakElem>()
                    || elem.is::<typst::layout::HElem>()
                    || (elem.elem().name() == "context"
                        && !is_cetz_span(elem.span())
                        && !Self::contains_cetz_shapes_recursive(children)
                        && !children.is_empty()
                        && children.iter().all(Self::is_stray_inline_node))
            }
            _ => false,
        }
    }

    pub(crate) fn flush_stray_inlines(
        &mut self,
        stray: &mut Vec<TreeNode>,
        blocks: &mut Vec<BlockNode>,
        align: HAlignIr,
    ) {
        let mut eff_align = if let Some(explicit) = Self::find_explicit_align_elem(stray) {
            explicit
        } else if align != HAlignIr::Left {
            align
        } else {
            self.infer_node_halign(stray).unwrap_or(HAlignIr::Left)
        };

        let mut line_spans: Vec<(f64, f64, f64)> = Vec::new();
        Self::collect_line_x_spans(stray, typst::layout::Point::zero(), &mut line_spans);
        line_spans.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        let (
            chain_justify,
            chain_linebreaks,
            chain_font_pt,
            chain_leading,
            chain_spacing,
            chain_locale,
            chain_dir,
        ) = {
            let chain = self.scoped_style_chain(None);
            let justify = chain.get(ParElem::justify);
            let linebreaks = match chain.get(ParElem::linebreaks) {
                typst::foundations::Smart::Custom(typst::model::Linebreaks::Optimized) => {
                    ir::LinebreaksIr::Optimized
                }
                typst::foundations::Smart::Custom(typst::model::Linebreaks::Simple) => {
                    ir::LinebreaksIr::Simple
                }
                typst::foundations::Smart::Auto => ir::LinebreaksIr::Auto,
            };
            let font_pt =
                Self::resolve_length_pt(chain.get(typst::text::TextElem::size).0, 11.0);
            let leading = chain.get(ParElem::leading);
            let spacing = chain.get(ParElem::spacing);
            let lang = chain.get(typst::text::TextElem::lang);
            let region = chain.get(typst::text::TextElem::region);
            let locale = (lang.as_str() != "en" || region.is_some()).then(|| {
                ir::LocaleIr::new(lang.as_str(), region.map(|r| r.as_str().to_string()))
            });
            let dir = (chain.resolve(typst::text::TextElem::dir) == typst::layout::Dir::RTL)
                .then_some(ir::TextDirIr::Rtl);
            (justify, linebreaks, font_pt, leading, spacing, locale, dir)
        };

        if line_spans.len() >= 2 && eff_align == HAlignIr::Left {
            let non_final = &line_spans[..line_spans.len() - 1];
            let r0 = non_final[0].2;
            let min_flush_span = if chain_justify { 100.0 } else { 200.0 };
            let multi_flush = non_final.len() >= 2
                && non_final.iter().all(|(_, _, rx)| (*rx - r0).abs() <= 1.2)
                && (r0 - non_final[0].1) >= min_flush_span;
            let expected_right = self
                .scope
                .active_group_bounds_pt
                .map(|(_, gr)| gr)
                .unwrap_or(self.layout.content_right_pt);
            let right_margin_flush = (expected_right - r0).abs() <= 1.5
                && (r0 - non_final[0].1) >= min_flush_span;
            if multi_flush || right_margin_flush {
                eff_align = HAlignIr::Justify;
            }
        }

        let mut inlines = Vec::new();
        let mut state = ActiveInlineState {
            scope_loc: self.scope.active_scope_loc,
            ..Default::default()
        };
        let mut last_y: Option<f64> = None;
        let mut last_x_end: Option<f64> = None;
        self.extract_inlines_from_nodes(
            stray,
            &mut inlines,
            &mut state,
            &mut last_y,
            &mut last_x_end,
        );

        let (first_line_indent_pt, hanging_indent_pt, left_indent_pt, right_indent_pt) = self
            .resolve_paragraph_indents(eff_align, 0, 0.0, 0.0, stray, &mut inlines);
        let base_font_pt = inlines
            .iter()
            .find_map(|inl| match inl {
                ir::InlineNode::Text(r) => r.font_size_pt,
                ir::InlineNode::EquationInline(eq) => eq.font_size_pt,
                _ => None,
            })
            .unwrap_or(chain_font_pt)
            .max(6.0);
        let par_em_pt = if base_font_pt >= 15.0 {
            chain_font_pt
        } else {
            base_font_pt
        };
        // Always populate `line_spacing_pt` and resolved paragraph metrics — even for
        // single-line stray paragraphs (e.g. inside `#box`, list items, or table cells) —
        // so `word-construct` computes a calibrated `w:line` instead of falling back to
        // Word's oversized uncalibrated CJK single-line height (`1.82x` on `PingFang SC`).
        let line_leading_pt = Self::resolve_length_pt(chain_leading, par_em_pt);
        let default_leading_pt = Self::resolve_length_pt(chain_leading, chain_font_pt);
        let default_spacing_pt = Self::resolve_length_pt(chain_spacing, chain_font_pt);
        let (explicit_top_edge_pt, explicit_line_step_pt) = self
            .resolve_explicit_text_edge_metrics(
                stray,
                state.scope_loc.or(self.scope.active_scope_loc),
                par_em_pt,
                line_leading_pt,
            );
        let (id, mut para_lines) = if !inlines.is_empty() {
            let id = self.alloc_node_with_fragments(
                Span::detached(),
                None,
                Some(SemanticRoleIr::Paragraph),
                stray,
            );
            let para_lines = self.collect_paragraph_line_metrics(id, stray, base_font_pt);
            self.record_inline_shape_line_contexts(stray, &inlines, base_font_pt);
            (id, para_lines)
        } else {
            (ir::NodeId::UNSET, None)
        };
        if let Some(step_pt) = explicit_line_step_pt
            && let Some(ref mut pl) = para_lines
            && pl.uniform_baseline_step_pt.is_none()
        {
            pl.uniform_baseline_step_pt = Some(step_pt);
        }
        stray.clear();
        if !inlines.is_empty() {
            if let Some(pl) = para_lines {
                self.layout
                    .reference_layout
                    .entry(id)
                    .or_default()
                    .paragraph_lines = Some(pl);
            }
            self.report.paragraphs_count += 1;
            let mut style = ParagraphStyleIr::default()
                .with_align(eff_align)
                .with_spacing(0.0, (default_spacing_pt - default_leading_pt).max(0.0));
            style.first_line_indent_pt = first_line_indent_pt;
            style.hanging_indent_pt = hanging_indent_pt;
            style.left_indent_pt = left_indent_pt;
            style.right_indent_pt = right_indent_pt;
            style.line_spacing_pt = Some(line_leading_pt);
            style.justify = eff_align == HAlignIr::Justify;
            style.linebreaks = chain_linebreaks;
            style.ends_with_explicit_linebreak =
                matches!(inlines.last(), Some(ir::InlineNode::LineBreak));
            style.resolved_font_size_pt = Some(base_font_pt);
            style.resolved_default_font_size_pt = Some(chain_font_pt);
            style.resolved_par_spacing_pt = Some(default_spacing_pt);
            style.resolved_par_leading_pt = Some(default_leading_pt);
            style.explicit_top_edge_pt = explicit_top_edge_pt;
            style.locale = chain_locale;
            style.dir = chain_dir;
            blocks.push(BlockNode::Paragraph {
                id,
                content: inlines,
                style,
                bookmark: None,
            });
        }
    }
}

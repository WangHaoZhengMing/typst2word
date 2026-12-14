//! Semantic inline `#box(...)` (`BoxElem`) extraction:
//! - Materialized `Packed<BoxElem>` + `StyleChain` -> exact `fill`, 4-side `borders`, `inset` (+ `outset`),
//!   `radius`, and `baseline` without reverse-engineering laid-out geometry.
//! - Unstyled wrapper boxes (`#box(baseline: 30%, circle(...))`) -> propagate `baseline_shift_pt`.
//! - Bottom-stroked blanks (`#box(width: 96pt, stroke: (bottom: 0.6pt))[...]`) -> underlined inline runs.
//! - Tight 1-line pills (`#box(fill: ..., inset: (x: 4pt, y: 1pt))[ACTIVE]`) -> inline `<w:shd>`/`<w:bdr>` runs.
//! - Spatial boxes (rounded, padded, partial-border, or multi-line) -> `InlineNode::ShapeInline(ShapeIr)`.

mod pill;
mod props;

use typst::foundations::Packed;
use typst::introspection::Location;
use typst::layout::{BoxElem, GroupItem, Point};
use typst::syntax::Span;

use crate::ExtractorContext;
use crate::frame_tree::TreeNode;
use crate::inline::ActiveInlineState;
use ir::{BlockNode, HAlignIr, InlineNode, SemanticRoleIr, ShapeIr, ShapeKindIr, TextRunIr};

use self::props::ResolvedBoxProps;

impl<'a> ExtractorContext<'a> {
    /// Extract a materialized `Packed<BoxElem>` directly from its resolved `StyleChain`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn extract_inline_box_element(
        &mut self,
        box_elem: &Packed<BoxElem>,
        loc: Location,
        pos: Point,
        children: &[TreeNode],
        out: &mut Vec<InlineNode>,
        state: &mut ActiveInlineState,
        last_y: &mut Option<f64>,
        last_x_end: &mut Option<f64>,
    ) {
        // Locate the laid-out child `Group` frame if Typst wrapped this `#box` in a group.
        let group_entry = children.iter().find_map(|c| match c {
            TreeNode::Group {
                group,
                pos: gpos,
                children: gchildren,
            } => Some((group, *gpos, gchildren.as_slice())),
            _ => None,
        });

        let (box_pos, box_w_pt, box_h_pt) = if let Some((group, gpos, _)) = group_entry {
            (gpos, group.frame.size().x.to_pt(), group.frame.size().y.to_pt())
        } else {
            let (_, _, w, h) = Self::estimate_nodes_bbox(children);
            (pos, w.max(0.0), h.max(0.0))
        };

        let (has_tiling_fill, props) =
            self.resolve_box_elem_props(box_elem, loc, box_w_pt, box_h_pt);

        if has_tiling_fill {
            let unsup = self.record_unsupported_paint("box.fill", box_elem.span());
            out.push(InlineNode::UnsupportedInline(unsup));
        }

        // 1. Unstyled wrapper `#box(...)` (no fill and no borders, e.g. `#box(baseline: 30%, circle(...))`
        //    or `#box(image(...))`): extract inner inlines normally, collapse box-scoped `#h(1fr)`
        //    distribution into `tracking_pt` / fixed horizontal spacers, and propagate baseline shift.
        if props.fill.is_none() && !props.borders.has_any() {
            let start_idx = out.len();
            self.extract_inlines_from_nodes(children, out, state, last_y, last_x_end);
            Self::collapse_box_fr_tabs(out, start_idx, children, box_w_pt);
            if let Some(shift) = props.text_baseline_shift_pt {
                Self::apply_box_baseline_shift_to_inlines(&mut out[start_idx..], shift);
            }
            return;
        }

        // Preserve horizontal gap before an inline box sitting on the same line as preceding text.
        if let (Some(prev_y), Some(prev_x_end)) = (*last_y, *last_x_end)
            && (box_pos.y.to_pt() - prev_y).abs() <= 12.0
        {
            let gap_pt = box_pos.x.to_pt() - prev_x_end;
            if gap_pt > 2.0 {
                out.push(InlineNode::HorizontalSpace {
                    width_pt: gap_pt,
                    weak: false,
                });
            }
        }

        let content_offset = group_entry.map_or(Point::zero(), |(_, gpos, _)| gpos);
        let raw_inner = group_entry.map_or(children, |(_, _, gc)| gc);
        let (content_children, shape_nodes) = Self::split_box_bg_and_content(raw_inner);
        self.emit_resolved_inline_box(
            box_elem.span(),
            Some(loc),
            box_pos,
            content_offset,
            children,
            &content_children,
            &shape_nodes,
            props,
            out,
            state,
            last_y,
            last_x_end,
        );
    }

    /// Fallback for untagged `GroupItem` frames carrying background/border shapes without an outer `BoxElem`.
    pub(crate) fn try_extract_inline_box_group(
        &mut self,
        group: &GroupItem,
        pos: Point,
        children: &[TreeNode],
        out: &mut Vec<InlineNode>,
        state: &mut ActiveInlineState,
        last_y: &mut Option<f64>,
        last_x_end: &mut Option<f64>,
    ) -> bool {
        let Some((span, content_children, shape_nodes, props)) =
            Self::resolve_inline_box_group_props(group, children)
        else {
            return false;
        };
        self.emit_resolved_inline_box(
            span,
            None,
            pos,
            Point::zero(),
            children,
            &content_children,
            &shape_nodes,
            props,
            out,
            state,
            last_y,
            last_x_end,
        );
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_resolved_inline_box(
        &mut self,
        span: Span,
        loc_opt: Option<Location>,
        pos: Point,
        content_offset: Point,
        all_nodes: &[TreeNode],
        content_children: &[TreeNode],
        shape_nodes: &[TreeNode],
        props: ResolvedBoxProps,
        out: &mut Vec<InlineNode>,
        state: &mut ActiveInlineState,
        last_y: &mut Option<f64>,
        last_x_end: &mut Option<f64>,
    ) {
        let is_bottom_line_only = props.is_bottom_line_only();

        let inner_text = Self::nodes_to_plain_text(content_children);
        if inner_text.trim().is_empty() {
            if is_bottom_line_only
                && let Some(ul) = props.borders.bottom
            {
                Self::emit_empty_bottom_underline_blank(pos, props.width_pt, ul, out, last_x_end);
                return;
            }
            let mut inner_y = None;
            let mut inner_x = None;
            self.extract_inlines_from_nodes(shape_nodes, out, state, &mut inner_y, &mut inner_x);
            *last_x_end = Some(pos.x.to_pt() + props.width_pt);
            return;
        }

        // Route between spatial container boxes (`InlineNode::ShapeInline`) and tight 1-line badges:
        // - Bottom-underline blanks stay inline runs with `<w:u>`.
        // - Tight 1-line pills (no radius, small inset, uniform/no stroke) stay inline `<w:shd>`/`<w:bdr>` runs.
        // - Rounded, padded, partial-border, or multi-line boxes become `InlineNode::ShapeInline(ShapeIr)`.
        if !is_bottom_line_only {
            let (distinct_lines, font_sz) = Self::count_inline_box_lines(content_children);
            let has_partial_border = props.uniform_stroke.is_none() && props.borders.has_any();
            // Require `props.height_pt >= font_sz * 0.85` because Word's `<wps:wsp>` hard-clips
            // `<w:txbxContent>` to `[0, cy]`, whereas Typst boxes with collapsed `top-edge`/`bounds`
            // heights (`clip: false`) let glyphs extend outside the box frame.
            let is_spatial_box = props.height_pt >= font_sz * 0.85
                && (distinct_lines >= 2
                    || has_partial_border
                    || props.corner_radius_pt.is_some_and(|r| r >= 1.5)
                    || props.inset.top >= 4.0
                    || props.inset.bottom >= 4.0
                    || props.inset.left >= 6.0
                    || props.inset.right >= 6.0
                    || props.height_pt > font_sz * 1.65);

            if is_spatial_box && (props.fill.is_some() || props.borders.has_any()) {
                let id = self.alloc_node_with_fragments(
                    span,
                    loc_opt,
                    Some(SemanticRoleIr::Container),
                    all_nodes,
                );

                // Guard `container_inset_pt` so inner paragraphs do not treat the box's own
                // horizontal `inset` as an extra `left_indent_pt`.
                let mut body_blocks = self.with_scope(|ctx| {
                    let box_pad_x = props.inset.left + props.inset.right + 3.0;
                    ctx.scope.container_inset_pt += box_pad_x;
                    ctx.scope.active_group_bounds_pt = Some((0.0, props.width_pt));
                    ctx.scope.active_avail_width_pt =
                        Some((props.width_pt - box_pad_x).max(20.0));
                    ctx.scope.group_origin_offset += content_offset;
                    ctx.layout.parent_node_stack.push(id);
                    let blocks =
                        ctx.extract_blocks_from_nodes(content_children, 0, HAlignIr::Left);
                    ctx.layout.parent_node_stack.pop();
                    blocks
                });

                if !body_blocks.is_empty() {
                    if let Some(BlockNode::Paragraph { style, .. }) = body_blocks.last_mut() {
                        style.space_after_pt = 0.0;
                    }
                    self.report.shapes_count += 1;
                    out.push(InlineNode::ShapeInline(ShapeIr {
                        id,
                        kind: ShapeKindIr::Rect,
                        width_pt: props.width_pt,
                        height_pt: props.height_pt,
                        fill: props.fill,
                        fill_rule_even_odd: false,
                        stroke: props.uniform_stroke,
                        borders: props.borders,
                        corner_radius_pt: props.corner_radius_pt,
                        inset: props.inset,
                        rotation_deg: 0.0,
                        scale_x: 1.0,
                        scale_y: 1.0,
                        body: body_blocks,
                        align: HAlignIr::Left,
                        placed_offset_pt: None,
                        placed_page_relative: false,
                        placed_behind_text: false,
                        baseline_shift_pt: props.shape_baseline_shift_pt,
                    }));
                    *last_y = Some(pos.y.to_pt());
                    *last_x_end = Some(pos.x.to_pt() + props.width_pt);
                    return;
                }
            }
        }

        self.emit_pill_or_underline_inlines(
            pos,
            content_children,
            props,
            out,
            state,
            last_x_end,
        );
    }

    fn sum_box_text_width_pt(nodes: &[TreeNode]) -> f64 {
        let mut total = 0.0;
        for node in nodes {
            match node {
                TreeNode::Text { text, .. } if !text.text.is_empty() => {
                    total += text.width().to_pt();
                }
                TreeNode::Element { children, .. } | TreeNode::Group { children, .. } => {
                    total += Self::sum_box_text_width_pt(children);
                }
                _ => {}
            }
        }
        total
    }

    fn collapse_box_fr_tabs(
        out: &mut Vec<InlineNode>,
        start_idx: usize,
        children: &[TreeNode],
        box_w_pt: f64,
    ) {
        if box_w_pt <= 1.0 {
            return;
        }
        let slice = &out[start_idx..];
        let tab_count = slice
            .iter()
            .filter(|inl| matches!(inl, InlineNode::Tab))
            .count();
        if tab_count == 0 {
            return;
        }
        let extra_space_w: f64 = slice
            .iter()
            .filter_map(|inl| match inl {
                InlineNode::HorizontalSpace { width_pt, .. } => Some(*width_pt),
                _ => None,
            })
            .sum();
        let total_text_w = Self::sum_box_text_width_pt(children) + extra_space_w;
        let gap_pt = ((box_w_pt - total_text_w) / tab_count as f64).max(0.0);

        let mut single_char_runs: Vec<&TextRunIr> = Vec::new();
        let mut can_merge_distributed_chars = true;
        for inl in slice {
            match inl {
                InlineNode::Tab => {}
                InlineNode::Text(r) if r.text.is_empty() => {}
                InlineNode::Text(r) if r.text.chars().count() == 1 => {
                    single_char_runs.push(r);
                }
                _ => {
                    can_merge_distributed_chars = false;
                    break;
                }
            }
        }

        if can_merge_distributed_chars
            && single_char_runs.len() >= 2
            && tab_count == single_char_runs.len() - 1
        {
            let first = single_char_runs[0];
            let uniform_style = single_char_runs.iter().skip(1).all(|r| {
                r.font_family == first.font_family
                    && r.font_size_pt == first.font_size_pt
                    && r.bold == first.bold
                    && r.italic == first.italic
                    && r.underline == first.underline
                    && r.strike == first.strike
                    && r.overline == first.overline
                    && r.color == first.color
                    && r.highlight == first.highlight
                    && r.border == first.border
                    && r.script == first.script
                    && r.smallcaps == first.smallcaps
                    && r.is_code == first.is_code
                    && r.text_outline == first.text_outline
                    && r.locale == first.locale
            });
            if uniform_style {
                let mut merged = first.clone();
                merged.text = single_char_runs.iter().map(|r| r.text.as_str()).collect();
                if gap_pt > 0.05 {
                    merged.tracking_pt = Some(merged.tracking_pt.unwrap_or(0.0) + gap_pt);
                }
                out.splice(start_idx.., [InlineNode::Text(merged)]);
                return;
            }
        }

        for inl in &mut out[start_idx..] {
            if matches!(inl, InlineNode::Tab) {
                *inl = InlineNode::HorizontalSpace {
                    width_pt: gap_pt,
                    weak: false,
                };
            }
        }
    }

    pub(super) fn apply_box_baseline_shift_to_inlines(inlines: &mut [InlineNode], shift_pt: f64) {
        for inline in inlines {
            match inline {
                InlineNode::ShapeInline(shape) if shape.baseline_shift_pt.is_none() => {
                    shape.baseline_shift_pt = Some(shift_pt);
                }
                InlineNode::Text(run) => {
                    // In `TextRunIr`, positive `baseline_shift_pt` follows Typst `text(baseline: ...)`
                    // (downward shift), matching `BoxElem::baseline`.
                    run.baseline_shift_pt = Some(run.baseline_shift_pt.unwrap_or(0.0) + shift_pt);
                }
                InlineNode::Link { content, .. }
                | InlineNode::Ref { content, .. }
                | InlineNode::Citation { content, .. } => {
                    Self::apply_box_baseline_shift_to_inlines(content, shift_pt);
                }
                _ => {}
            }
        }
    }
}

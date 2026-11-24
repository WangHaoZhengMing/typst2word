use typst::layout::Point;

use crate::ExtractorContext;
use crate::frame_tree::TreeNode;
use crate::inline::ActiveInlineState;
use ir::{InlineNode, MathNodeIr, StrokeIr, TextRunIr};

use super::props::ResolvedBoxProps;

impl<'a> ExtractorContext<'a> {
    pub(super) fn emit_empty_bottom_underline_blank(
        pos: Point,
        width_pt: f64,
        ul: StrokeIr,
        out: &mut Vec<InlineNode>,
        last_x_end: &mut Option<f64>,
    ) {
        let sz_pt = 9.0;
        let space_w_pt = sz_pt * 0.25;
        let count = (width_pt / space_w_pt).round().max(1.0) as usize;
        out.push(InlineNode::Text(TextRunIr {
            text: "\u{00A0}".repeat(count),
            font_family: Some("Times New Roman".to_string()),
            font_size_pt: Some(sz_pt),
            underline: Some(ul),
            ..Default::default()
        }));
        *last_x_end = Some(pos.x.to_pt() + width_pt);
    }

    pub(super) fn emit_pill_or_underline_inlines(
        &mut self,
        pos: Point,
        content_children: &[TreeNode],
        props: ResolvedBoxProps,
        out: &mut Vec<InlineNode>,
        state: &mut ActiveInlineState,
        last_x_end: &mut Option<f64>,
    ) {
        let is_bottom_line_only = props.is_bottom_line_only();
        // Tight single-line pill or bottom-underlined fill-in-the-blank field.
        let prev_hl = state.highlight.clone();
        let prev_bdr = state.border.clone();
        let prev_ul = state.underline.clone();
        if is_bottom_line_only {
            state.underline = props.borders.bottom.clone();
        } else {
            if let Some(f) = props.fill {
                let (_, font_sz) = Self::count_inline_box_lines(content_children);
                if props.height_pt >= font_sz * 0.65 {
                    state.highlight = Some(f);
                }
            }
            if let Some(st) = props.uniform_stroke {
                state.border = Some(st);
            }
        }

        let start_idx = out.len();
        let mut inner_y = None;
        let mut inner_x = None;
        if is_bottom_line_only
            && let Some(ref ul) = props.borders.bottom
        {
            let (min_x, _min_y, text_w, _text_h) = Self::estimate_nodes_bbox(content_children);
            let mut box_inlines = Vec::new();
            self.extract_inlines_from_nodes(
                content_children,
                &mut box_inlines,
                state,
                &mut inner_y,
                &mut inner_x,
            );
            // `state.underline` emits `<w:u>` on `TextRunIr`, whereas OMML `EquationInline`
            // ignores `<w:u>`; wrap inline equations inside a bottom-stroked `#box` with an
            // OMML bottom bar (`<m:bar><m:barPr><m:pos m:val="bot"/></m:barPr>`) so the
            // fill-in underline continues smoothly under inline math and `#ce(...)` formulas.
            Self::apply_bottom_bar_to_equations(&mut box_inlines);
            let sz_pt = box_inlines
                .iter()
                .find_map(|n| match n {
                    InlineNode::Text(r) => r.font_size_pt,
                    InlineNode::EquationInline(eq) => eq.font_size_pt,
                    _ => None,
                })
                .unwrap_or(9.0);
            let space_w_pt = (sz_pt * 0.25).max(1.5);
            if min_x.is_finite() && min_x > 2.0 {
                let lead_count = ((min_x - 1.0).max(0.0) / space_w_pt).floor() as usize;
                if lead_count > 0 {
                    out.push(InlineNode::Text(TextRunIr {
                        text: "\u{00A0}".repeat(lead_count),
                        font_family: Some("Times New Roman".to_string()),
                        font_size_pt: Some(sz_pt),
                        underline: Some(ul.clone()),
                        ..Default::default()
                    }));
                }
            }
            out.extend(box_inlines);
            let used_end_x = if min_x.is_finite() {
                (min_x + text_w).max(0.0)
            } else {
                text_w.max(0.0)
            };
            if props.width_pt - used_end_x > 2.0 {
                let trail_count =
                    ((props.width_pt - used_end_x - 1.5).max(0.0) / space_w_pt).floor() as usize;
                if trail_count > 0 {
                    out.push(InlineNode::Text(TextRunIr {
                        text: "\u{00A0}".repeat(trail_count),
                        font_family: Some("Times New Roman".to_string()),
                        font_size_pt: Some(sz_pt),
                        underline: Some(ul.clone()),
                        ..Default::default()
                    }));
                }
            }
        } else {
            self.extract_inlines_from_nodes(
                content_children,
                out,
                state,
                &mut inner_y,
                &mut inner_x,
            );
        }

        if let Some(shift) = props.text_baseline_shift_pt {
            Self::apply_box_baseline_shift_to_inlines(&mut out[start_idx..], shift);
        }

        state.highlight = prev_hl;
        state.border = prev_bdr;
        state.underline = prev_ul;
        *last_x_end = Some(pos.x.to_pt() + props.width_pt);
    }

    pub(super) fn count_inline_box_lines(nodes: &[TreeNode]) -> (usize, f64) {
        let mut ys = Vec::new();
        let mut first_sz = None;
        Self::collect_box_line_ys(nodes, Point::zero(), &mut ys, &mut first_sz);
        ys.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let font_sz = first_sz.unwrap_or(11.0).max(6.0);
        let mut distinct = 0usize;
        let mut prev_y: Option<f64> = None;
        for y in ys {
            if prev_y.is_none_or(|py| (y - py).abs() > font_sz * 0.45) {
                distinct += 1;
                prev_y = Some(y);
            }
        }
        (distinct, font_sz)
    }

    fn collect_box_line_ys(
        nodes: &[TreeNode],
        offset: Point,
        ys: &mut Vec<f64>,
        first_sz: &mut Option<f64>,
    ) {
        for node in nodes {
            match node {
                TreeNode::Text { text, pos, .. } if !text.text.trim().is_empty() => {
                    if first_sz.is_none() {
                        *first_sz = Some(text.size.to_pt());
                    }
                    ys.push((offset + *pos).y.to_pt());
                }
                TreeNode::Element { children, .. } => {
                    Self::collect_box_line_ys(children, offset, ys, first_sz);
                }
                TreeNode::Group { children, pos, .. } => {
                    Self::collect_box_line_ys(children, offset + *pos, ys, first_sz);
                }
                _ => {}
            }
        }
    }

    fn apply_bottom_bar_to_equations(inlines: &mut [InlineNode]) {
        for inline in inlines {
            match inline {
                InlineNode::EquationInline(eq) if !eq.body.is_empty() => {
                    let already_underlined = matches!(
                        eq.body.as_slice(),
                        [MathNodeIr::Bar {
                            pos_bottom: true,
                            ..
                        }]
                    );
                    if !already_underlined {
                        let inner = MathNodeIr::Sequence(std::mem::take(&mut eq.body));
                        eq.body.push(MathNodeIr::Bar {
                            pos_bottom: true,
                            body: Box::new(inner),
                        });
                    }
                }
                InlineNode::Link { content, .. }
                | InlineNode::Ref { content, .. }
                | InlineNode::Citation { content, .. }
                | InlineNode::Field { content, .. } => {
                    Self::apply_bottom_bar_to_equations(content);
                }
                _ => {}
            }
        }
    }
}

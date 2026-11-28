//! `GroupItem` classification, styled/placed/canvas delegation, and regular layout group
//! unwrapping with horizontal offset and keep-together propagation.

use typst::layout::{GroupItem, Point};

use crate::ExtractorContext;
use crate::frame_tree::TreeNode;
use ir::{BlockNode, HAlignIr};

impl<'a> ExtractorContext<'a> {
    pub(crate) fn extract_group_block(
        &mut self,
        group: &GroupItem,
        pos: Point,
        children: &[TreeNode],
        blocks: &mut Vec<BlockNode>,
        list_level: usize,
        inherited_align: HAlignIr,
    ) {
        // 1. Standalone 2D vector canvas group (CeTZ, Lilaq, Fletcher, custom vector diagrams).
        if (Self::is_cetz_group_nodes(children) || Self::is_vector_canvas_group(group, children))
            && let Some(canvas) =
                self.extract_cetz_canvas(children, Some(group.frame.size()), inherited_align)
        {
            self.report.cetz_canvases_count += 1;
            blocks.push(BlockNode::CetzCanvas(canvas));
            return;
        }

        // 2. Styled `block(...)` or `box(...)` container with fill or border stroke.
        if let Some(mut styled_box) = self.try_extract_styled_container_group(
            group,
            pos,
            children,
            list_level,
            inherited_align,
        ) {
            self.apply_group_left_offset(
                group,
                pos,
                list_level,
                std::slice::from_mut(&mut styled_box),
            );
            blocks.push(styled_box);
            return;
        }

        // 2.5. 2D `#place(dx, dy, ...)` positioned canvas group (`#block(width: 100%, height: ...)[ #place(...) ]`).
        if let Some(placed_para) =
            self.try_extract_placed_canvas_group(group, children, list_level, inherited_align)
        {
            blocks.push(placed_para);
            return;
        }

        // 3. Regular layout group: extract inner blocks and propagate horizontal offset.
        //    Transform any enclosing narrowed bounds (e.g. from `BlockElem(inset: ...)` or
        //    `PadElem`) into `group`'s local coordinate frame `(0.0 .. gw)` so child tables and
        //    paragraphs do not double-count or lose outer horizontal insets.
        let gw = group.frame.size().x.to_pt();
        let mut inner = self.with_scope(|ctx| {
            if gw > 20.0 {
                let gx = pos.x.to_pt();
                ctx.scope.active_group_bounds_pt = match ctx.scope.active_group_bounds_pt {
                    Some((cur_l, cur_r)) => {
                        let ll = (cur_l - gx).clamp(0.0, gw);
                        let lr = (cur_r - gx).clamp(ll, gw);
                        if lr - ll >= 20.0 {
                            Some((ll, lr))
                        } else {
                            Some((0.0, gw))
                        }
                    }
                    None => Some((0.0, gw)),
                };
                ctx.scope.active_avail_width_pt =
                    Some(ctx.scope.active_avail_width_pt.map_or(gw, |av| av.min(gw)));
            }
            ctx.extract_blocks_from_nodes(children, list_level, inherited_align)
        });
        if inner.len() == 1
            && let Some(BlockNode::CodeBlock { fill, stroke, .. }) = inner.first_mut()
            && fill.is_none()
            && stroke.is_none()
        {
            let (f, s) = Self::find_code_block_box_style(children);
            *fill = f;
            *stroke = s;
        }
        self.apply_group_left_offset(group, pos, list_level, &mut inner);
        let group_h_pt = group.frame.size().y.to_pt();
        if inner.len() >= 2
            && let Some(BlockNode::Paragraph { id, style, .. }) = inner.last_mut()
        {
            if style.resolved_par_spacing_pt.is_some() && !id.is_unset() {
                self.layout
                    .reference_layout
                    .entry(*id)
                    .or_default()
                    .flow
                    .get_or_insert_with(Default::default)
                    .in_multi_block_group_tail = true;
            } else if (1.5..6.0).contains(&style.space_after_pt) {
                style.space_after_pt = 6.05;
            }
        }
        if group_h_pt >= 15.0 && inner.len() >= 2 {
            let last_idx = inner.len() - 1;
            let keep_all = group_h_pt <= 240.0 && inner.len() <= 6;
            for (idx, b) in inner.iter_mut().enumerate() {
                if let BlockNode::Paragraph { style, .. } = b {
                    style.breakable = false;
                    if idx == 0 || (keep_all && idx < last_idx) {
                        style.sticky = true;
                    }
                }
            }
        }
        blocks.extend(inner);
    }
}

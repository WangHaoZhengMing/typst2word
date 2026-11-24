//! `#place(dx, dy, ...)` 2D positioned canvas group extraction.

use typst::layout::{GroupItem, PlaceElem};
use typst::syntax::Span;
use typst::visualize::ImageElem;

use crate::ExtractorContext;
use crate::frame_tree::TreeNode;
use ir::{
    BlockNode, BordersIr, HAlignIr, InlineNode, NodeId, ParagraphStyleIr, SemanticRoleIr,
    ShapeIr, ShapeKindIr, SidesPtIr,
};

impl<'a> ExtractorContext<'a> {
    fn unwrap_placed_child(mut node: &TreeNode) -> &TreeNode {
        while let TreeNode::Element { elem, children, .. } = node {
            if elem.is::<ImageElem>() || Self::is_native_shape_elem(elem) || children.len() != 1 {
                break;
            }
            node = &children[0];
        }
        node
    }

    pub(crate) fn try_extract_placed_canvas_group(
        &mut self,
        group: &GroupItem,
        children: &[TreeNode],
        list_level: usize,
        inherited_align: HAlignIr,
    ) -> Option<BlockNode> {
        let gw_pt = group.frame.size().x.to_pt();
        let gh_pt = group.frame.size().y.to_pt();
        let all_explicit_place = children.len() >= 2
            && children.iter().all(|ch| {
                matches!(ch, TreeNode::Element { elem, .. } if elem.is::<PlaceElem>())
            });
        if gw_pt < 120.0
            || gh_pt < 24.0
            || (!all_explicit_place && (gw_pt < 200.0 || gh_pt < 40.0 || children.len() < 3))
        {
            return None;
        }

        // Check if children represent 2D `#place(dx, dy)` items (overlapping Y spans with distinct X offsets >= 60pt).
        let mut item_boxes: Vec<(f64, f64, f64, f64)> = Vec::new();
        for raw_ch in children {
            match Self::unwrap_placed_child(raw_ch) {
                TreeNode::Group { group: cg, pos, .. } => {
                    item_boxes.push((
                        pos.x.to_pt(),
                        pos.y.to_pt(),
                        cg.frame.size().x.to_pt(),
                        cg.frame.size().y.to_pt(),
                    ));
                }
                TreeNode::Element { elem, pos, children: ec, .. } => {
                    if elem.is::<ImageElem>() {
                        let (bx, by, bw, bh) = Self::estimate_nodes_bbox(ec);
                        item_boxes.push((bx, by, bw.max(10.0), bh.max(2.0)));
                    } else if Self::is_native_shape_elem(elem) {
                        let (bx, by, bw, bh) =
                            Self::estimate_nodes_bbox(std::slice::from_ref(raw_ch));
                        let (bx, by, bw, bh) = if bx.is_finite() && by.is_finite() {
                            (bx, by, bw, bh)
                        } else {
                            (pos.x.to_pt(), pos.y.to_pt(), 10.0, 2.0)
                        };
                        item_boxes.push((bx, by, bw.max(10.0), bh.max(2.0)));
                    } else {
                        return None;
                    }
                }
                _ => return None,
            }
        }

        let has_2d_overlap = item_boxes.iter().enumerate().any(|(i, &(xa, ya, _wa, ha))| {
            item_boxes.iter().skip(i + 1).any(|&(xb, yb, _wb, hb)| {
                (xa - xb).abs() >= 60.0
                    && (xa >= 60.0 || xb >= 60.0)
                    && ya < yb + hb - 2.0
                    && yb < ya + ha - 2.0
            })
        });
        if !all_explicit_place && !has_2d_overlap {
            return None;
        }

        let mut inlines: Vec<InlineNode> = Vec::new();
        // Invisible inline spacer reserving `gh_pt` vertical height in normal flow.
        inlines.push(InlineNode::ShapeInline(ShapeIr {
            id: NodeId::UNSET,
            kind: ShapeKindIr::Rect,
            width_pt: 1.0,
            height_pt: gh_pt,
            fill: None,
            fill_rule_even_odd: false,
            stroke: None,
            borders: BordersIr::default(),
            corner_radius_pt: None,
            inset: SidesPtIr::zero(),
            rotation_deg: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            body: Vec::new(),
            align: HAlignIr::Left,
            placed_offset_pt: None,
            baseline_shift_pt: None,
        }));

        for raw_ch in children {
            match Self::unwrap_placed_child(raw_ch) {
                TreeNode::Element {
                    elem,
                    pos,
                    children: ec,
                    ..
                } if elem.is::<ImageElem>() => {
                    if let Some(img_elem) = elem.to_packed::<ImageElem>()
                        && let Some(mut img_ir) =
                            self.extract_image_elem(img_elem, ec, HAlignIr::Left)
                    {
                        let img_pos = ec
                            .iter()
                            .find_map(|n| match n {
                                TreeNode::Image { pos: ip, .. } => Some(*ip),
                                _ => None,
                            })
                            .unwrap_or(*pos);
                        img_ir.placed_offset_pt = Some((img_pos.x.to_pt(), img_pos.y.to_pt()));
                        self.report.images_count += 1;
                        inlines.push(InlineNode::ImageInline(img_ir));
                    }
                }
                TreeNode::Element {
                    elem,
                    pos,
                    children: ec,
                    ..
                } if Self::is_native_shape_elem(elem) => {
                    if let Some(mut shape_ir) = self.extract_native_shape_elem(
                        elem,
                        *pos,
                        ec,
                        list_level,
                        HAlignIr::Left,
                        0.0,
                        (1.0, 1.0),
                    ) {
                        let (bx, by, _, _) =
                            Self::estimate_nodes_bbox(std::slice::from_ref(raw_ch));
                        let off = if bx.is_finite() && by.is_finite() {
                            (bx, by)
                        } else {
                            let sh_pos = ec
                                .iter()
                                .find_map(|n| match n {
                                    TreeNode::Shape { pos: sp, .. } => Some(*sp),
                                    _ => None,
                                })
                                .unwrap_or(*pos);
                            (sh_pos.x.to_pt(), sh_pos.y.to_pt())
                        };
                        shape_ir.placed_offset_pt = Some(off);
                        self.report.shapes_count += 1;
                        inlines.push(InlineNode::ShapeInline(shape_ir));
                    }
                }
                TreeNode::Group {
                    group: cg,
                    pos: cpos,
                    children: cchildren,
                } => {
                    let cw_pt = cg.frame.size().x.to_pt();
                    let ch_pt = cg.frame.size().y.to_pt();
                    let sub_blocks = self.with_scope(|ctx| {
                        ctx.scope.active_group_bounds_pt = Some((0.0, cw_pt));
                        ctx.extract_blocks_from_nodes(cchildren, list_level, inherited_align)
                    });
                    self.report.shapes_count += 1;
                    inlines.push(InlineNode::ShapeInline(ShapeIr {
                        id: NodeId::UNSET,
                        kind: ShapeKindIr::Rect,
                        width_pt: cw_pt.max(20.0),
                        height_pt: (ch_pt + 20.0).max(24.0),
                        fill: None,
                        fill_rule_even_odd: false,
                        stroke: None,
                        borders: BordersIr::default(),
                        corner_radius_pt: None,
                        inset: SidesPtIr::zero(),
                        rotation_deg: 0.0,
                        scale_x: 1.0,
                        scale_y: 1.0,
                        body: sub_blocks,
                        align: HAlignIr::Left,
                        placed_offset_pt: Some((cpos.x.to_pt(), cpos.y.to_pt())),
                        baseline_shift_pt: None,
                    }));
                }
                _ => {}
            }
        }

        let id = self.alloc_node_with_fragments(
            Span::detached(),
            None,
            Some(SemanticRoleIr::Paragraph),
            children,
        );
        Some(BlockNode::Paragraph {
            id,
            content: inlines,
            style: ParagraphStyleIr {
                align: HAlignIr::Left,
                space_before_pt: 0.0,
                space_after_pt: 0.0,
                line_spacing_pt: None,
                ..Default::default()
            },
            bookmark: None,
        })
    }
}

use typst::foundations::{Packed, Resolve};
use typst::introspection::Location;
use typst::layout::{Abs, BoxElem, GroupItem};
use typst::pdf::ArtifactElem;
use typst::syntax::Span;
use typst::visualize::{CurveItem, Geometry, Paint};

use crate::ExtractorContext;
use crate::color::paint_to_hex;
use crate::frame_tree::TreeNode;
use ir::{BordersIr, ColorHex, SidesPtIr, StrokeIr};

/// Exact resolved visual/geometric properties of a Typst `#box(...)`.
pub(crate) struct ResolvedBoxProps {
    pub(crate) width_pt: f64,
    pub(crate) height_pt: f64,
    pub(crate) fill: Option<ColorHex>,
    pub(crate) borders: BordersIr,
    pub(crate) uniform_stroke: Option<StrokeIr>,
    pub(crate) corner_radius_pt: Option<f64>,
    pub(crate) inset: SidesPtIr,
    /// Baseline shift for `InlineNode::ShapeInline`: includes `outset.bottom` because `<wp:inline>`
    /// sits its bottom edge on the paragraph baseline while `outset.bottom` extends below it.
    pub(crate) shape_baseline_shift_pt: Option<f64>,
    /// Baseline shift for inline text runs (`TextRunIr`), excluding `outset.bottom`.
    pub(crate) text_baseline_shift_pt: Option<f64>,
}

impl ResolvedBoxProps {
    pub(crate) fn is_bottom_line_only(&self) -> bool {
        self.fill.is_none()
            && self.borders.bottom.is_some()
            && self.borders.top.is_none()
            && self.borders.left.is_none()
            && self.borders.right.is_none()
    }
}

impl<'a> ExtractorContext<'a> {
    /// Resolve all `BoxElem` fields while borrowing `StyleChain`, dropping `chain` before `&mut self` calls.
    pub(crate) fn resolve_box_elem_props(
        &self,
        box_elem: &Packed<BoxElem>,
        loc: Location,
        box_w_pt: f64,
        box_h_pt: f64,
    ) -> (bool, ResolvedBoxProps) {
        let chain = self.scoped_style_chain(Some(loc));
        let has_tiling_fill = matches!(box_elem.fill.get_ref(chain), Some(Paint::Tiling(_)));
        let fill = box_elem.fill.get_ref(chain).as_ref().and_then(paint_to_hex);

        let resolved_stroke = box_elem.stroke.resolve(chain);
        let side_to_stroke = |side: &Option<Option<typst::visualize::Stroke<Abs>>>| {
            side.as_ref()
                .and_then(|o| o.as_ref())
                .map(Self::abs_stroke_to_ir)
        };
        let borders = BordersIr {
            top: side_to_stroke(&resolved_stroke.top),
            bottom: side_to_stroke(&resolved_stroke.bottom),
            left: side_to_stroke(&resolved_stroke.left),
            right: side_to_stroke(&resolved_stroke.right),
        };
        let uniform_stroke = if borders.top.is_some()
            && borders.top == borders.bottom
            && borders.top == borders.left
            && borders.top == borders.right
        {
            borders.top.clone()
        } else {
            None
        };

        let baseline_pos = box_elem.baseline.get(chain);
        let shift_pt = baseline_pos
            .shift()
            .resolve(chain)
            .relative_to(Abs::pt(box_h_pt.max(0.0)))
            .to_pt();
        let at_pt = match baseline_pos.at() {
            typst::foundations::Smart::Auto => 0.0,
            typst::foundations::Smart::Custom(typst::layout::VAlignment::Bottom) => 0.0,
            typst::foundations::Smart::Custom(typst::layout::VAlignment::Horizon) => {
                box_h_pt.max(0.0) * 0.5
            }
            typst::foundations::Smart::Custom(typst::layout::VAlignment::Top) => {
                box_h_pt.max(0.0)
            }
        };
        let resolved_baseline = at_pt + shift_pt;
        let text_baseline_shift_pt = (resolved_baseline.abs() > 0.1).then_some(resolved_baseline);

        let resolved_inset = box_elem.inset.resolve(chain);
        let resolved_outset = box_elem.outset.resolve(chain);
        let resolve_h = |opt: Option<typst::layout::Rel<Abs>>| {
            opt.map_or(0.0, |r| {
                r.relative_to(Abs::pt(box_w_pt.max(0.0))).to_pt().max(0.0)
            })
        };
        let resolve_v = |opt: Option<typst::layout::Rel<Abs>>| {
            opt.map_or(0.0, |r| {
                r.relative_to(Abs::pt(box_h_pt.max(0.0))).to_pt().max(0.0)
            })
        };
        let outset = SidesPtIr {
            top: resolve_v(resolved_outset.top),
            bottom: resolve_v(resolved_outset.bottom),
            left: resolve_h(resolved_outset.left),
            right: resolve_h(resolved_outset.right),
        };
        let inset = SidesPtIr {
            top: resolve_v(resolved_inset.top) + outset.top,
            bottom: resolve_v(resolved_inset.bottom) + outset.bottom,
            left: resolve_h(resolved_inset.left) + outset.left,
            right: resolve_h(resolved_inset.right) + outset.right,
        };
        let raw_shape_shift = resolved_baseline + outset.bottom;
        let shape_baseline_shift_pt = (raw_shape_shift.abs() > 0.1).then_some(raw_shape_shift);

        let visual_w_pt = box_w_pt + outset.left + outset.right;
        let visual_h_pt = box_h_pt + outset.top + outset.bottom;
        let min_side_pt = visual_w_pt.min(visual_h_pt).max(0.0);
        let resolved_radius = box_elem.radius.resolve(chain);
        let max_r = [
            resolved_radius.top_left,
            resolved_radius.top_right,
            resolved_radius.bottom_left,
            resolved_radius.bottom_right,
        ]
        .into_iter()
        .flatten()
        .map(|r| r.relative_to(Abs::pt(min_side_pt)).to_pt())
        .fold(0.0_f64, f64::max);
        let corner_radius_pt = (max_r > 0.1).then_some(max_r.min(min_side_pt * 0.5));

        (
            has_tiling_fill,
            ResolvedBoxProps {
                width_pt: visual_w_pt,
                height_pt: visual_h_pt,
                fill,
                borders,
                uniform_stroke,
                corner_radius_pt,
                inset,
                shape_baseline_shift_pt,
                text_baseline_shift_pt,
            },
        )
    }

    /// Collect background shapes from an untagged `GroupItem` and resolve box/bottom-line properties.
    /// Returns `None` if no background/border shapes are present.
    pub(super) fn resolve_inline_box_group_props(
        group: &GroupItem,
        children: &[TreeNode],
    ) -> Option<(Span, Vec<TreeNode>, Vec<TreeNode>, ResolvedBoxProps)> {
        let mut bg_shapes = Vec::new();
        for child in children {
            match child {
                TreeNode::Shape {
                    shape,
                    span,
                    pos: spos,
                } => bg_shapes.push((*spos, shape.clone(), *span)),
                TreeNode::Element {
                    elem,
                    children: achildren,
                    pos: apos,
                    ..
                } if elem.is::<ArtifactElem>() => {
                    for ac in achildren {
                        if let TreeNode::Shape {
                            shape,
                            span,
                            pos: spos,
                        } = ac
                        {
                            bg_shapes.push((*apos + *spos, shape.clone(), *span));
                        }
                    }
                }
                _ => {}
            }
        }
        if bg_shapes.is_empty() {
            return None;
        }

        let box_w_pt = group.frame.size().x.to_pt();
        let box_h_pt = group.frame.size().y.to_pt();
        let (content_children, shape_nodes) = Self::split_box_bg_and_content(children);

        // Only treat non-`Line` shapes as bottom-underline rules when the box has text height
        // (`>= 6pt`) and the thin rule sits along the bottom edge; `2pt` progress bars stay shapes.
        let is_bottom_line_only = bg_shapes.len() == 1 && {
            let (spos, ref s, _) = bg_shapes[0];
            let b = s.geometry.bbox(None);
            let sz = b.size();
            matches!(s.geometry, Geometry::Line(_))
                || (box_h_pt >= 6.0
                    && sz.y.to_pt().abs() <= 2.5
                    && sz.x.to_pt().abs() >= 6.0
                    && (spos.y + b.min.y).to_pt() >= box_h_pt - 3.5)
        };
        let (fill, borders, uniform_stroke) = if is_bottom_line_only {
            let s = &bg_shapes[0].1;
            let bottom = s.stroke.as_ref().map(Self::fixed_stroke_to_ir).or_else(|| {
                let color = s
                    .fill
                    .as_ref()
                    .and_then(paint_to_hex)
                    .unwrap_or_else(|| "000000".to_string());
                let th = s.geometry.bbox(None).size().y.to_pt().abs().clamp(0.5, 2.5);
                Some(StrokeIr {
                    color,
                    thickness_pt: th,
                    ..Default::default()
                })
            });
            (
                None,
                BordersIr {
                    bottom,
                    ..Default::default()
                },
                None,
            )
        } else {
            let f = bg_shapes
                .iter()
                .find_map(|(_, s, _)| s.fill.as_ref().and_then(paint_to_hex));
            let st = bg_shapes
                .iter()
                .find_map(|(_, s, _)| s.stroke.as_ref().map(Self::fixed_stroke_to_ir));
            (f, BordersIr::splat(st.clone()), st)
        };

        // Union `(0..box_w_pt, 0..box_h_pt)` with `bg_shapes` bboxes to capture `#box(outset: ...)`.
        let mut min_vis_x = 0.0_f64;
        let mut min_vis_y = 0.0_f64;
        let mut max_vis_x = box_w_pt.max(0.0);
        let mut max_vis_y = box_h_pt.max(0.0);
        for (spos, s, _) in &bg_shapes {
            let b = s.geometry.bbox(None);
            min_vis_x = min_vis_x.min((spos.x + b.min.x).to_pt());
            min_vis_y = min_vis_y.min((spos.y + b.min.y).to_pt());
            max_vis_x = max_vis_x.max((spos.x + b.max.x).to_pt());
            max_vis_y = max_vis_y.max((spos.y + b.max.y).to_pt());
        }
        let visual_w_pt = (max_vis_x - min_vis_x).max(box_w_pt).max(0.0);
        let visual_h_pt = (max_vis_y - min_vis_y).max(box_h_pt).max(0.0);
        let outset_top = (-min_vis_y).max(0.0);
        let outset_bottom = (max_vis_y - box_h_pt.max(0.0)).max(0.0);

        let corner_radius_pt = bg_shapes.iter().find_map(|(_, s, _)| {
            if let Geometry::Curve(curve) = &s.geometry
                && let Some(CurveItem::Move(p)) = curve.0.first()
            {
                let rx = p.x.to_pt();
                let ry = p.y.to_pt();
                if rx > 0.5 && ry.abs() < 0.5 && rx <= visual_w_pt * 0.5 {
                    return Some(rx);
                } else if ry > 0.5 && rx.abs() < 0.5 && ry <= visual_h_pt * 0.5 {
                    return Some(ry);
                }
            }
            None
        });
        let (min_x, _, _, _) = Self::estimate_nodes_bbox(&content_children);
        let pad_x = if !content_children.is_empty() && min_x.is_finite() {
            (min_x - min_vis_x).clamp(0.0, 24.0)
        } else {
            0.0
        };
        let (pad_top, pad_bottom) = if outset_top > 0.1 || outset_bottom > 0.1 {
            (outset_top, outset_bottom)
        } else {
            (pad_x.min(12.0), pad_x.min(12.0))
        };
        let span = bg_shapes
            .first()
            .map(|(_, _, sp)| *sp)
            .unwrap_or_else(Span::detached);
        let props = ResolvedBoxProps {
            width_pt: visual_w_pt,
            height_pt: visual_h_pt,
            fill,
            borders,
            uniform_stroke,
            corner_radius_pt,
            inset: SidesPtIr {
                top: pad_top,
                bottom: pad_bottom,
                left: pad_x,
                right: pad_x,
            },
            shape_baseline_shift_pt: (outset_bottom > 0.1).then_some(outset_bottom),
            text_baseline_shift_pt: None,
        };

        Some((span, content_children, shape_nodes, props))
    }

    pub(crate) fn split_box_bg_and_content(children: &[TreeNode]) -> (Vec<TreeNode>, Vec<TreeNode>) {
        let mut content_children = Vec::new();
        let mut shape_nodes = Vec::new();
        for child in children {
            match child {
                TreeNode::Shape { .. } => shape_nodes.push(child.clone()),
                TreeNode::Element { elem, .. } if elem.is::<ArtifactElem>() => {
                    shape_nodes.push(child.clone());
                }
                other => content_children.push(other.clone()),
            }
        }
        (content_children, shape_nodes)
    }
}

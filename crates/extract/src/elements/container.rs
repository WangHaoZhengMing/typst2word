//! Styled container groups (`#block(fill: ..., stroke: ...)[...]`) ->
//! semantic `BlockNode::Container`, 2-row `TableKindIr::StyledContainer`, or `BlockNode::ShapeBlock`.

use typst::foundations::{Content, Packed, SequenceElem, Smart, StyleChain, StyledElem};
use typst::introspection::Location;
use typst::layout::{Abs, BlockBody, BlockElem, GridCell, GroupItem, Point, Size, Spacing, VElem};
use typst::model::{ParElem, ParbreakElem, TableCell};
use typst::pdf::ArtifactElem;
use typst::syntax::Span;
use typst::text::{SpaceElem, TextElem};
use typst::visualize::{CurveItem, Geometry};

use crate::color::{paint_is_transparent, paint_to_hex};
use crate::ExtractorContext;
use crate::frame_tree::TreeNode;
use ir::{
    BlockNode, BordersIr, ContainerIr, ContainerStyleIr, DashPatternIr, HAlignIr,
    ParagraphStyleIr, SemanticRoleIr, ShapeIr, ShapeKindIr, SidesPtIr, StrokeIr, TableCellIr,
    TableIr, TableKindIr, TableRowIr, VAlignIr,
};

/// Exact resolved fill and per-side border styles from a semantic `BlockElem`.
pub(crate) struct SemanticContainerStyle {
    pub(crate) fill: Option<String>,
    pub(crate) borders: BordersIr,
    pub(crate) uniform_stroke: Option<StrokeIr>,
    inset: SidesPtIr,
    explicit_height_pt: Option<f64>,
    trailing_space_fr: Option<f64>,
}

/// The layout engine consumes fractional space. Inspect the original block
/// body while we still have it, skipping only transparent wrappers and spaces.
/// A nested block's spacer belongs to that block, not to its parent.
fn last_flow_child(content: &Content) -> Option<&Content> {
    if let Some(seq) = content.to_packed::<SequenceElem>() {
        seq.children.iter().rev().find_map(last_flow_child)
    } else if let Some(styled) = content.to_packed::<StyledElem>() {
        last_flow_child(&styled.child)
    } else {
        (!content.is::<SpaceElem>() && !content.is::<ParbreakElem>()).then_some(content)
    }
}

fn trailing_fraction(blk: &Packed<BlockElem>, ch: StyleChain) -> Option<f64> {
    let BlockBody::Content(body) = blk.body.get_ref(ch).as_ref()? else {
        return None;
    };
    let v = last_flow_child(body)?.to_packed::<VElem>()?;
    match v.amount {
        Spacing::Fr(fr) if fr.get() > 0.0 && !v.weak.get(ch) => Some(fr.get()),
        _ => None,
    }
}

/// Fold horizontal rules around a flush, same-width frame into its cell borders.
/// A second parallel rule spaced by one stroke width makes a double border.
/// Keep independent inset, filled, rounded, or differently coloured boxes nested.
fn fold_frame_borders(outer: &mut ContainerIr) {
    let [BlockNode::Container(inner)] = outer.body.as_mut_slice() else {
        return;
    };
    let (Some(w), Some(iw), Some(h), Some(ih)) = (
        outer.width_pt,
        inner.width_pt,
        outer.height_pt,
        inner.height_pt,
    ) else {
        return;
    };
    let edges = &outer.style.borders;
    let mut combined = inner.style.borders.clone();
    if edges.left.is_some()
        || edges.right.is_some()
        || combined.left.is_none()
        || combined.right.is_none()
        || outer.style.fill.is_some()
        || inner.style.fill.is_some()
        || outer.style.corner_radius_pt.is_some()
        || inner.style.corner_radius_pt.is_some()
        || (w - iw).abs() > 0.1
        || inner.left_indent_pt.abs() > 0.1
        || inner.align != outer.align
    {
        return;
    }

    let mut expected_gap = 0.0;
    let mut paired = false;
    for (rule, edge) in [
        (&edges.top, &mut combined.top),
        (&edges.bottom, &mut combined.bottom),
    ] {
        let Some(rule) = rule else { continue };
        if let Some(existing) = edge {
            if existing.double || existing.dash != DashPatternIr::Solid || existing != rule {
                return;
            }
            existing.double = true;
            expected_gap += 2.0 * rule.thickness_pt;
            paired = true;
        } else {
            *edge = Some(rule.clone());
        }
    }
    let gap = h - ih;
    let single_width = edges
        .top
        .iter()
        .chain(&edges.bottom)
        .map(|s| s.thickness_pt)
        .sum::<f64>();
    if (paired && (gap - expected_gap).abs() > 0.1)
        || (!paired && (gap < -0.1 || gap > 2.0 * single_width + 0.1))
    {
        return;
    }
    outer.style.borders = combined;
    outer.style.inset = inner.style.inset;
    outer.trailing_space_fr = outer.trailing_space_fr.or(inner.trailing_space_fr);
    outer.breakable &= inner.breakable;
    outer.sticky |= inner.sticky;
    outer.body = std::mem::take(&mut inner.body);
}

/// Extract the artwork of an otherwise empty rule before a thin group can
/// become an inline shape and acquire paragraph spacing.
fn single_rule_width(nodes: &[TreeNode], thickness: f64) -> Option<f64> {
    match nodes {
        [
            TreeNode::Group {
                group, children, ..
            },
        ] if group.frame.size().y.to_pt() <= 3.0 * thickness.max(1.0) => {
            single_rule_width(children, thickness)
        }
        [TreeNode::Element { elem, children, .. }] if elem.is::<ArtifactElem>() => {
            single_rule_width(children, thickness)
        }
        [TreeNode::Shape { shape, .. }] => {
            let size = shape.geometry.bbox(None).size();
            (size.y.to_pt() <= thickness + 0.1 && size.x.to_pt() > 12.0).then(|| size.x.to_pt())
        }
        _ => None,
    }
}

impl<'a> ExtractorContext<'a> {
    fn resolve_block_elem_box_style(
        blk: &Packed<BlockElem>,
        ch: StyleChain,
        inset: SidesPtIr,
        explicit_height_pt: Option<f64>,
    ) -> Option<SemanticContainerStyle> {
        let fill = blk.fill.get_ref(ch).as_ref().and_then(paint_to_hex);
        let resolved_stroke = blk.stroke.resolve(ch);
        let side_to_stroke = |side: &Option<Option<typst::visualize::Stroke<Abs>>>| {
            side.as_ref()
                .and_then(|o| o.as_ref())
                .filter(|s| !s.paint.as_ref().custom().is_some_and(paint_is_transparent))
                .map(Self::abs_stroke_to_ir)
        };
        let borders = BordersIr {
            top: side_to_stroke(&resolved_stroke.top),
            bottom: side_to_stroke(&resolved_stroke.bottom),
            left: side_to_stroke(&resolved_stroke.left),
            right: side_to_stroke(&resolved_stroke.right),
        };
        let has_any_border = borders.top.is_some()
            || borders.bottom.is_some()
            || borders.left.is_some()
            || borders.right.is_some();
        if fill.is_none() && !has_any_border {
            return None;
        }
        let uniform_stroke = if borders.top.is_some()
            && borders.top == borders.bottom
            && borders.top == borders.left
            && borders.top == borders.right
        {
            borders.top.clone()
        } else {
            None
        };
        Some(SemanticContainerStyle {
            fill,
            borders,
            uniform_stroke,
            inset,
            explicit_height_pt,
            trailing_space_fr: trailing_fraction(blk, ch),
        })
    }

    pub(crate) fn try_extract_styled_container_group(
        &mut self,
        group: &GroupItem,
        pos: Point,
        children: &[TreeNode],
        list_level: usize,
        inherited_align: HAlignIr,
    ) -> Option<BlockNode> {
        self.try_extract_styled_container_nodes(
            Some(group.frame.size()),
            Span::detached(),
            None,
            true,
            false,
            pos,
            children,
            list_level,
            inherited_align,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn try_extract_styled_container_nodes(
        &mut self,
        frame_size: Option<Size>,
        span: Span,
        loc_opt: Option<Location>,
        breakable: bool,
        sticky: bool,
        _pos: Point,
        children: &[TreeNode],
        list_level: usize,
        inherited_align: HAlignIr,
        semantic_style: Option<&SemanticContainerStyle>,
    ) -> Option<BlockNode> {
        // Check if this container starts with background/border `Shape` items (e.g. `#block(fill: ..., stroke: ...)[...]`)
        // AND is not a raw table/grid cell or CeTZ canvas.
        if Self::is_direct_table_or_code_container(children)
            || Self::is_cetz_group_nodes(children)
            || Self::is_vector_canvas_nodes(children)
        {
            return None;
        }

        let mut bg_shapes = Vec::new();
        let mut content_nodes = Vec::new();
        for child in children {
            match child {
                TreeNode::Shape { shape, span, pos } => {
                    bg_shapes.push((*pos, shape.clone(), *span));
                }
                TreeNode::Element {
                    elem,
                    children: achildren,
                    pos,
                    ..
                } if elem.is::<ArtifactElem>() => {
                    for ac in achildren {
                        if let TreeNode::Shape {
                            shape,
                            span,
                            pos: spos,
                        } = ac
                        {
                            bg_shapes.push((*pos + *spos, shape.clone(), *span));
                        }
                    }
                }
                other => content_nodes.push(other.clone()),
            }
        }

        if bg_shapes.is_empty() || content_nodes.is_empty() {
            return None;
        }

        let mut max_w_pt = 0.0_f64;
        let mut max_h_pt = 0.0_f64;
        let mut main_fill = None;
        let mut stroke = None;
        let mut top_border: Option<StrokeIr> = None;
        let mut bottom_border: Option<StrokeIr> = None;
        let mut left_accent_border: Option<StrokeIr> = None;
        let mut right_border: Option<StrokeIr> = None;

        let min_shape_x = bg_shapes
            .iter()
            .map(|(p, _, _)| p.x.to_pt())
            .reduce(f64::min)
            .unwrap_or(0.0);

        for (spos, s, _) in &bg_shapes {
            let b = s.geometry.bbox(None);
            let sw = b.size().x.to_pt().abs();
            let sh = b.size().y.to_pt().abs();
            // Opposite edges can share a drawing origin. Measure the actual outline,
            // removing subtraction noise so page fragments compare equal to tagged strokes.
            let thickness = |pt: f64| (pt.max(0.25) * 1e6).round() / 1e6;
            if sw > max_w_pt {
                max_w_pt = sw;
            }
            if sh > max_h_pt {
                max_h_pt = sh;
            }
            if sw > 12.0 && sh > 6.0 {
                // Keep the first large background fill shape; Typst emits filled border-outline
                // curves (e.g. non-uniform rounded strokes) after the background fill, which
                // must never overwrite `main_fill`.
                if main_fill.is_none()
                    && let Some(f) = s.fill.as_ref().and_then(paint_to_hex)
                {
                    main_fill = Some(f);
                }
                if stroke.is_none() {
                    stroke = s.stroke.as_ref().map(Self::fixed_stroke_to_ir);
                }
            } else if sw > 12.0 && sh <= 6.0 {
                let border_stroke = s
                    .stroke
                    .as_ref()
                    .map(Self::fixed_stroke_to_ir)
                    .or_else(|| {
                        s.fill.as_ref().and_then(paint_to_hex).map(|c| StrokeIr {
                            color: c,
                            thickness_pt: thickness(sh),
                            dash: DashPatternIr::Solid,
                            ..Default::default()
                        })
                    });
                if let Some(st) = border_stroke {
                    let sy = spos.y.to_pt() + b.min.y.to_pt();
                    if sy <= 3.0 {
                        top_border = Some(st);
                    } else {
                        bottom_border = Some(st);
                    }
                }
            } else if (0.3..=12.0).contains(&sw) && sh > 6.0 {
                let border_stroke = s
                    .stroke
                    .as_ref()
                    .map(Self::fixed_stroke_to_ir)
                    .or_else(|| {
                        s.fill.as_ref().and_then(paint_to_hex).map(|c| StrokeIr {
                            color: c,
                            thickness_pt: thickness(sw),
                            dash: DashPatternIr::Solid,
                            ..Default::default()
                        })
                    });
                if let Some(st) = border_stroke {
                    let x = (spos.x + b.min.x).to_pt();
                    let is_left = frame_size.map_or((x - min_shape_x).abs() <= 4.0, |size| {
                        x + sw / 2.0 < size.x.to_pt() / 2.0
                    });
                    if is_left {
                        left_accent_border = Some(st);
                    } else {
                        right_border = Some(st);
                    }
                }
            }
        }

        if let Some(sem) = semantic_style {
            main_fill = sem.fill.clone();
            stroke = sem.uniform_stroke.clone();
            if stroke.is_none() {
                top_border = sem.borders.top.clone();
                bottom_border = sem.borders.bottom.clone();
                left_accent_border = sem.borders.left.clone();
                right_border = sem.borders.right.clone();
            } else {
                top_border = None;
                bottom_border = None;
                left_accent_border = None;
                right_border = None;
            }
        }

        let fill = main_fill;
        let has_partial_border = top_border.is_some()
            || bottom_border.is_some()
            || left_accent_border.is_some()
            || right_border.is_some();
        if fill.is_none() && stroke.is_none() && !has_partial_border {
            return None;
        }

        let has_box_sides = fill.is_some()
            || stroke.is_some()
            || left_accent_border.is_some()
            || right_border.is_some();

        let mut line_starts = Vec::new();
        Self::collect_line_left_edges(&content_nodes, Point::zero(), &mut line_starts);
        Self::collect_shape_left_edges(&content_nodes, Point::zero(), &mut line_starts);
        // Preserve genuine `0pt` left insets (e.g. `#block(fill: luma(230))[...]`) rather than
        // filtering out `< 2.0pt` lines and falling back to an indented first line or a synthetic pad.
        let raw_min_left = line_starts
            .iter()
            .map(|(_, lx)| if min_shape_x > 10.0 { *lx - min_shape_x } else { *lx })
            .filter(|&lx| lx >= -0.5)
            .reduce(f64::min);
        let inferred_pad = if has_box_sides {
            match raw_min_left {
                Some(lx) if lx < 2.0 => 0.0,
                Some(lx) => lx.clamp(2.0, 24.0),
                None => 0.0,
            }
        } else {
            0.0
        };
        let v_pad = if has_box_sides {
            if inferred_pad < 2.0 {
                0.0
            } else {
                inferred_pad.clamp(4.0, 12.0)
            }
        } else {
            2.0
        };

        let width_pt = frame_size
            .map(|sz| sz.x.to_pt())
            .unwrap_or(max_w_pt)
            .max(40.0);
        let height_pt = frame_size
            .map(|sz| sz.y.to_pt())
            .unwrap_or(max_h_pt)
            .max(20.0);

        // Do not assume vertical padding equals horizontal `inset.x` when the laid-out height has
        // near-zero vertical margin around `content_h` (e.g. `#block(height: 100%, inset: (x: 1em))`).
        // `estimate_nodes_bbox` includes full glyph ascender/descender (~5.8pt beyond Typst's
        // `cap-height..baseline` text box), so only clamp when `height_pt <= content_h + 6.0`.
        let (_, _, _, content_h) = Self::estimate_nodes_bbox(&content_nodes);
        let v_pad = if has_box_sides && content_h > 0.5 && height_pt <= content_h + 6.0 {
            ((height_pt - content_h).max(0.0) * 0.5).min(v_pad)
        } else {
            v_pad
        };

        let has_full_width_child_group = content_nodes.iter().any(|n| {
            let mut cur = n;
            while let TreeNode::Element { children, .. } = cur {
                if children.len() == 1 {
                    cur = &children[0];
                } else {
                    break;
                }
            }
            matches!(
                cur,
                TreeNode::Group { group, pos, .. }
                    if pos.x.to_pt().abs() <= 2.0
                        && (group.frame.size().x.to_pt() - width_pt).abs() <= 4.0
            )
        });
        let id = self.alloc_node_with_fragments(
            span,
            loc_opt,
            Some(SemanticRoleIr::Container),
            children,
        );
        let mut body_blocks = self.with_scope(|ctx| {
            let container_pad_x = if !has_full_width_child_group && has_box_sides {
                2.0 * inferred_pad + 3.0
            } else {
                0.0
            };
            if container_pad_x > 0.0 {
                ctx.scope.container_inset_pt += container_pad_x;
            }
            ctx.scope.active_group_bounds_pt = Some((0.0, width_pt));
            ctx.scope.active_avail_width_pt = Some((width_pt - container_pad_x).max(20.0));
            ctx.with_parent_node(id, |ctx| {
                ctx.extract_blocks_from_nodes(&content_nodes, list_level, inherited_align)
            })
        });

        if body_blocks.is_empty() {
            return None;
        }

        // When all body text blocks are horizontally centered, `line_starts`'s `min_x` reflects
        // centering whitespace `(width - text_w) / 2`, NOT box padding. Similarly, when every
        // paragraph is single-line with a global `first_line_indent_pt`, `raw_min_left` equals
        // `actual_inset + first_line_indent_pt`, so subtract `first_line_indent_pt` to avoid
        // double-counting first-line indent as box padding.
        let all_body_centered = !body_blocks.is_empty()
            && body_blocks.iter().all(|b| match b {
                BlockNode::Paragraph { style, .. } => style.align == HAlignIr::Center,
                BlockNode::Heading { align, .. } | BlockNode::Title { align, .. } => {
                    *align == HAlignIr::Center
                }
                _ => false,
            });
        let para_blocks: Vec<f64> = body_blocks
            .iter()
            .filter_map(|b| match b {
                BlockNode::Paragraph { style, .. } => Some(style.first_line_indent_pt),
                _ => None,
            })
            .collect();
        let single_line_first_indent = if !all_body_centered
            && !para_blocks.is_empty()
            && line_starts.len() <= para_blocks.len()
            && para_blocks.iter().all(|&fl| fl > 0.5)
        {
            para_blocks.into_iter().reduce(f64::min).unwrap_or(0.0)
        } else {
            0.0
        };
        let horiz_pad = if all_body_centered {
            inferred_pad.min(2.0)
        } else if single_line_first_indent > 0.5 {
            raw_min_left
                .map(|lx| (lx - single_line_first_indent).max(0.0).min(24.0))
                .unwrap_or(0.0)
        } else {
            inferred_pad
        };
        let eff_v_pad = if single_line_first_indent > 0.5 {
            if horiz_pad < 2.0 {
                0.0
            } else {
                v_pad.min(horiz_pad)
            }
        } else {
            v_pad
        };

        let inset = SidesPtIr {
            top: if has_box_sides || top_border.is_some() {
                eff_v_pad
            } else {
                0.0
            },
            bottom: if has_box_sides || bottom_border.is_some() {
                eff_v_pad
            } else {
                0.0
            },
            left: horiz_pad,
            right: horiz_pad,
        };

        let corner_radius_pt = bg_shapes.iter().find_map(|(_, s, _)| {
            if let Geometry::Curve(curve) = &s.geometry
                && let Some(CurveItem::Move(p)) = curve.0.first()
            {
                let rx = p.x.to_pt();
                let ry = p.y.to_pt();
                if rx > 0.5 && ry.abs() < 0.5 && rx <= width_pt * 0.5 {
                    return Some(rx);
                } else if ry > 0.5 && rx.abs() < 0.5 && ry <= height_pt * 0.5 {
                    return Some(ry);
                }
            }
            None
        });

        // When a sharp-cornered container wraps only a single `CodeBlock` (`#block(fill: ...)[```...```]`),
        // transfer `(fill, stroke)` directly onto `CodeBlock` so it stays a native breakable code block.
        if body_blocks.len() == 1
            && corner_radius_pt.is_none()
            && !(has_partial_border && stroke.is_none())
            && let Some(BlockNode::CodeBlock {
                fill: code_fill,
                stroke: code_stroke,
                ..
            }) = body_blocks.first_mut()
        {
            if code_fill.is_none() {
                *code_fill = fill;
            }
            if code_stroke.is_none() {
                *code_stroke = stroke;
            }
            return body_blocks.pop();
        }

        let has_distinct_header_bar = match body_blocks.first() {
            Some(BlockNode::ShapeBlock(hdr)) => {
                hdr.fill.is_some() && hdr.fill != fill && (hdr.width_pt - width_pt).abs() <= 6.0
            }
            Some(BlockNode::Container(hdr_c)) => {
                hdr_c.style.fill.is_some() && hdr_c.style.fill != fill
            }
            Some(BlockNode::Table(hdr_tbl)) => {
                hdr_tbl.kind == TableKindIr::StyledContainer
                    && hdr_tbl.rows.len() == 1
                    && hdr_tbl.rows[0].cells.len() == 1
                    && hdr_tbl.rows[0].cells[0].fill.is_some()
                    && hdr_tbl.rows[0].cells[0].fill != fill
            }
            _ => false,
        };

        // Allow any rounded container fragment that fits within the page's drawable content area
        // (Typst already splits cross-page breakable `BlockElem`s into per-page `GroupItem` fragments).
        let max_single_page_box_h_pt = (self.current_page_content_height_pt() - 12.0).max(120.0);
        let can_use_rounded_shape_box = corner_radius_pt.is_some_and(|r| r > 0.5)
            && !(has_partial_border && stroke.is_none())
            && !has_distinct_header_bar
            && height_pt <= max_single_page_box_h_pt
            && body_blocks.iter().all(|b| {
                matches!(
                    b,
                    BlockNode::Paragraph { .. }
                        | BlockNode::Heading { .. }
                        | BlockNode::Title { .. }
                        | BlockNode::EquationBlock(_)
                        | BlockNode::Table(_)
                        | BlockNode::Container(_)
                        | BlockNode::List { .. }
                        | BlockNode::Enum { .. }
                        | BlockNode::CodeBlock { .. }
                        | BlockNode::UnsupportedBlock(_)
                )
            });

        // Sharp-cornered breakable `#block(fill/stroke)[...]` containers should lower to native
        // auto-height `BlockNode::Container` (`StyledContainer` `<w:tbl>`) so Word never clips
        // tall CJK/math lines inside fixed-height DrawingML textboxes and can break across pages.
        // Only rounded boxes (`corner_radius_pt > 0.5`) require DrawingML `roundRect`.
        let needs_table_container = !can_use_rounded_shape_box
            && (breakable
                || (has_partial_border && stroke.is_none())
                || body_blocks.iter().any(|b| {
                    !matches!(
                        b,
                        BlockNode::Paragraph { .. }
                            | BlockNode::Heading { .. }
                            | BlockNode::EquationBlock(_)
                    )
                })
                || body_blocks.len() > 3);

        if needs_table_container {
            let cell_borders = if has_partial_border && stroke.is_none() {
                BordersIr {
                    top: top_border,
                    bottom: bottom_border,
                    left: left_accent_border,
                    right: right_border,
                }
            } else {
                BordersIr {
                    top: top_border.or_else(|| stroke.clone()),
                    bottom: bottom_border.or_else(|| stroke.clone()),
                    left: left_accent_border.or_else(|| stroke.clone()),
                    right: right_border.or_else(|| stroke.clone()),
                }
            };

            // Detect 2-part card container (`#block(inset: 0pt, fill: F_body)[ #block(fill: F_hdr)[...] #block[...]]`)
            let header_bar = match body_blocks.first() {
                Some(BlockNode::ShapeBlock(hdr))
                    if hdr.fill.is_some()
                        && hdr.fill != fill
                        && (hdr.width_pt - width_pt).abs() <= 6.0 =>
                {
                    let Some(BlockNode::ShapeBlock(hdr)) = body_blocks.remove(0).into() else {
                        unreachable!()
                    };
                    Some((hdr.fill, hdr.inset, hdr.stroke, hdr.body))
                }
                Some(BlockNode::Container(hdr_c))
                    if hdr_c.style.fill.is_some() && hdr_c.style.fill != fill =>
                {
                    let BlockNode::Container(hdr_c) = body_blocks.remove(0) else {
                        unreachable!()
                    };
                    Some((
                        hdr_c.style.fill,
                        hdr_c.style.inset,
                        hdr_c.style.borders.bottom,
                        hdr_c.body,
                    ))
                }
                Some(BlockNode::Table(hdr_tbl))
                    if hdr_tbl.kind == TableKindIr::StyledContainer
                        && hdr_tbl.rows.len() == 1
                        && hdr_tbl.rows[0].cells.len() == 1
                        && hdr_tbl.rows[0].cells[0].fill.is_some()
                        && hdr_tbl.rows[0].cells[0].fill != fill =>
                {
                    let BlockNode::Table(mut hdr_tbl) = body_blocks.remove(0) else {
                        unreachable!()
                    };
                    let cell = hdr_tbl.rows.remove(0).cells.remove(0);
                    Some((cell.fill, cell.inset, cell.borders.bottom, cell.blocks))
                }
                _ => None,
            };

            if let Some((hdr_fill, hdr_inset, hdr_stroke, hdr_blocks)) = header_bar {
                self.report.tables_count += 1;
                let divider = hdr_stroke.or_else(|| stroke.clone());
                let hdr_cell = TableCellIr {
                    x: 0,
                    y: 0,
                    colspan: 1,
                    rowspan: 1,
                    fill: hdr_fill,
                    borders: BordersIr {
                        top: cell_borders.top.clone(),
                        left: cell_borders.left.clone(),
                        right: cell_borders.right.clone(),
                        bottom: divider.clone(),
                    },
                    inset: SidesPtIr {
                        top: 4.5,
                        bottom: 4.5,
                        left: hdr_inset.left.clamp(6.0, 12.0),
                        right: hdr_inset.right.clamp(6.0, 12.0),
                    },
                    halign: inherited_align,
                    valign: VAlignIr::Center,
                    is_header_cell: false,
                    blocks: hdr_blocks,
                };
                let mut rows = vec![TableRowIr {
                    height_pt: None,
                    is_header: false,
                    is_footer: false,
                    cells: vec![hdr_cell],
                }];
                if !body_blocks.is_empty() {
                    let body_cell = TableCellIr {
                        x: 0,
                        y: 1,
                        colspan: 1,
                        rowspan: 1,
                        fill,
                        borders: BordersIr {
                            top: divider,
                            left: cell_borders.left,
                            right: cell_borders.right,
                            bottom: cell_borders.bottom,
                        },
                        inset,
                        halign: inherited_align,
                        valign: VAlignIr::Top,
                        is_header_cell: false,
                        blocks: body_blocks,
                    };
                    rows.push(TableRowIr {
                        height_pt: None,
                        is_header: false,
                        is_footer: false,
                        cells: vec![body_cell],
                    });
                }
                let row_heights_pt = vec![0.0; rows.len()];
                return Some(BlockNode::Table(TableIr {
                    id,
                    kind: TableKindIr::StyledContainer,
                    cols: vec![ir::TableColTrackIr::Fixed { width_pt }],
                    row_heights_pt,
                    header_rows: 0,
                    footer_rows: 0,
                    rows,
                    align: inherited_align,
                    left_indent_pt: 0.0,
                    summary: None,
                }));
            }

            // Neither the empty space in a sized frame nor an indented first
            // line measures the frame's own padding.
            let inset = if let Some(sem) = semantic_style
                && (sem.trailing_space_fr.is_some()
                    || sem.explicit_height_pt.is_some()
                    || (cell_borders.left.is_some()
                        && cell_borders.right.is_some()
                        && cell_borders.top.is_none()
                        && cell_borders.bottom.is_none()))
            {
                sem.inset
            } else {
                inset
            };
            let mut container = ContainerIr {
                id,
                style: ContainerStyleIr {
                    fill,
                    borders: cell_borders,
                    corner_radius_pt,
                    inset,
                },
                width_pt: Some(width_pt),
                height_pt: Some(frame_size.map_or(height_pt, |size| size.y.to_pt())),
                explicit_height_pt: semantic_style.and_then(|s| s.explicit_height_pt),
                trailing_space_fr: semantic_style.and_then(|s| s.trailing_space_fr),
                align: inherited_align,
                left_indent_pt: 0.0,
                breakable,
                sticky,
                body: body_blocks,
            };
            fold_frame_borders(&mut container);
            return Some(BlockNode::Container(container));
        }

        self.report.shapes_count += 1;
        Some(BlockNode::ShapeBlock(ShapeIr {
            id,
            kind: ShapeKindIr::Rect,
            width_pt,
            height_pt,
            fill,
            fill_rule_even_odd: false,
            stroke: stroke.clone(),
            borders: BordersIr::splat(stroke),
            corner_radius_pt,
            inset,
            rotation_deg: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            body: body_blocks,
            align: inherited_align,
            placed_offset_pt: None,
            placed_page_relative: false,
            placed_behind_text: false,
            baseline_shift_pt: None,
        }))
    }

    pub(crate) fn is_direct_table_or_code_container(nodes: &[TreeNode]) -> bool {
        // Only skip raw `TableCell` / `GridCell` wrappers; styled `#block(...)` containers wrapping
        // `RawElem` (e.g. macOS-style `#coder` cards) must be extracted as containers so their
        // background shape is not left behind as a separate empty `ShapeBlock`.
        for node in nodes {
            if let TreeNode::Element { elem, .. } = node
                && (elem.is::<TableCell>() || elem.is::<GridCell>())
            {
                return true;
            }
        }
        false
    }

    fn collect_shape_left_edges(
        nodes: &[TreeNode],
        offset: Point,
        lines: &mut Vec<(f64, f64)>,
    ) {
        for node in nodes {
            match node {
                TreeNode::Shape { pos, .. } => {
                    let x = (offset.x + pos.x).to_pt();
                    let y = (offset.y + pos.y).to_pt();
                    if x >= 2.0 {
                        if let Some(existing) = lines.iter_mut().find(|(ly, _)| (*ly - y).abs() < 3.0) {
                            existing.1 = existing.1.min(x);
                        } else {
                            lines.push((y, x));
                        }
                    }
                }
                TreeNode::Group { pos, children, .. } => {
                    Self::collect_shape_left_edges(children, offset + *pos, lines);
                }
                TreeNode::Element { children, .. } => {
                    Self::collect_shape_left_edges(children, offset, lines);
                }
                _ => {}
            }
        }
    }

    pub(crate) fn extract_generic_container_block(
        &mut self,
        elem: &Content,
        loc: Location,
        pos: Point,
        children: &[TreeNode],
        list_level: usize,
        inherited_align: HAlignIr,
    ) -> Vec<BlockNode> {
        let blk_props = elem.to_packed::<BlockElem>().map(|blk| {
            let ch = self.scoped_style_chain(Some(loc));
            let base_font_pt = Self::resolve_length_pt(ch.get(TextElem::size).0, 11.0);
            let avail_h = self.current_page_content_height_pt();
            let (cur_l, cur_r) = self
                .scope
                .active_group_bounds_pt
                .unwrap_or((self.layout.content_left_pt, self.layout.content_right_pt));
            let avail_w = (cur_r - cur_l).max(20.0);
            let explicit_h_pt = match blk.height.get(ch) {
                typst::layout::Sizing::Rel(rel) => {
                    let h = Self::resolve_length_pt(rel.abs, base_font_pt)
                        + rel.rel.get() * avail_h;
                    (h > 0.5).then_some(h)
                }
                _ => None,
            };
            let below_pt = match blk.below.get(ch) {
                Smart::Custom(typst::layout::Spacing::Rel(rel)) => {
                    Self::resolve_length_pt(rel.abs, base_font_pt) + rel.rel.get() * avail_h
                }
                _ => Self::resolve_length_pt(ch.get(ParElem::spacing), base_font_pt),
            };
            let resolved_inset = blk.inset.resolve(ch);
            let resolve_side = |rel_opt: Option<typst::layout::Rel<Abs>>, ref_len: f64| {
                rel_opt.map_or(0.0, |rel| rel.abs.to_pt() + rel.rel.get() * ref_len)
            };
            let inset = SidesPtIr {
                left: resolve_side(resolved_inset.left, avail_w),
                right: resolve_side(resolved_inset.right, avail_w),
                top: resolve_side(resolved_inset.top, avail_h),
                bottom: resolve_side(resolved_inset.bottom, avail_h),
            };
            let semantic_style = Self::resolve_block_elem_box_style(blk, ch, inset, explicit_h_pt);
            let has_fill_or_stroke = semantic_style.is_some()
                || blk.fill.get_ref(ch).is_some()
                || blk
                    .stroke
                    .resolve(ch)
                    .iter()
                    .any(|s| s.as_ref().is_some_and(|o| o.is_some()));
            // Only unstyled `#block(inset: ...)` wrappers need `#pad`-equivalent child padding;
            // styled blocks (`fill` / `stroke`) bake their `inset` into per-page `ShapeBlock` /
            // `Container` fragments, so re-applying `inset` would double-offset multi-page boxes.
            let inset_pt = if has_fill_or_stroke {
                (0.0, 0.0, 0.0, 0.0)
            } else {
                (inset.left, inset.right, inset.top, inset.bottom)
            };
            (
                blk.breakable.get(ch),
                blk.sticky.get(ch),
                explicit_h_pt,
                below_pt,
                inset_pt,
                semantic_style,
            )
        });
        if blk_props.is_some()
            && Self::is_vector_canvas_nodes(children)
            && let Some(canvas) = self.extract_cetz_canvas(children, None, inherited_align)
        {
            self.report.cetz_canvases_count += 1;
            return vec![BlockNode::CetzCanvas(canvas)];
        }
        if let Some((breakable, sticky, _, _, _, ref semantic_style)) = blk_props {
            if let Some(sem) = semantic_style
                && sem.fill.is_none()
                && sem.borders.left.is_none()
                && sem.borders.right.is_none()
                && let Some(stroke) = sem.borders.top.as_ref().xor(sem.borders.bottom.as_ref())
                && let Some(length_pt) = single_rule_width(children, stroke.thickness_pt)
            {
                let id = self.alloc_node_with_fragments(
                    elem.span(),
                    Some(loc),
                    Some(SemanticRoleIr::Shape),
                    children,
                );
                self.report.shapes_count += 1;
                return vec![BlockNode::HorizontalRule {
                    id,
                    length_pt,
                    stroke: stroke.clone(),
                    align: inherited_align,
                    left_indent_pt: 0.0,
                }];
            }
            if let Some(styled_box) = self.try_extract_styled_container_nodes(
                None,
                elem.span(),
                Some(loc),
                breakable,
                sticky,
                pos,
                children,
                list_level,
                inherited_align,
                semantic_style.as_ref(),
            ) {
                return vec![styled_box];
            }
            if semantic_style.is_some()
                && children.len() == 1
                && let TreeNode::Group {
                    group,
                    pos: gpos,
                    children: gchildren,
                } = &children[0]
                && let Some(mut styled_box) = self.try_extract_styled_container_nodes(
                    Some(group.frame.size()),
                    elem.span(),
                    Some(loc),
                    breakable,
                    sticky,
                    *gpos,
                    gchildren,
                    list_level,
                    inherited_align,
                    semantic_style.as_ref(),
                )
            {
                self.apply_group_left_offset(
                    group,
                    *gpos,
                    list_level,
                    std::slice::from_mut(&mut styled_box),
                );
                return vec![styled_box];
            }
        }
        let mut child_blocks = self.with_scope(|ctx| {
            if let Some((_, _, _, _, (in_l, in_r, _, _), _)) = blk_props
                && (in_l.abs() > 0.1 || in_r.abs() > 0.1)
            {
                let (cur_l, cur_r) = ctx
                    .scope
                    .active_group_bounds_pt
                    .unwrap_or((ctx.layout.content_left_pt, ctx.layout.content_right_pt));
                let nl = cur_l + in_l;
                let nr = (cur_r - in_r).max(nl + 20.0);
                ctx.scope.active_group_bounds_pt = Some((nl, nr));
                let cur_avail = ctx.current_available_width_pt();
                ctx.scope.active_avail_width_pt = Some((cur_avail - in_l - in_r).max(20.0));
            }
            ctx.extract_blocks_from_nodes(children, list_level, inherited_align)
        });
        // Preserve unstyled empty spacer blocks with explicit height (`#block(height: H)[ ]`)
        // as exact-height empty paragraphs. Moderate or unbreakable spacers store `H` directly
        // in `line_spacing_pt` (`w:lineRule="exact"`) so Word's `compatibilityMode=15` margin
        // collapsing (`max(prev.w:after, next.w:before)`) cannot swallow the spacer's height;
        // tall breakable spacers (`> 48pt`) keep `1pt` line + `H - 1pt` `space_after` so Word
        // does not treat multi-line answer regions as unbreakable giant line boxes.
        if child_blocks.is_empty()
            && let Some((breakable, sticky, Some(h_pt), below_pt, _, _)) = blk_props
        {
            let id = self.alloc_node_with_fragments(
                elem.span(),
                Some(loc),
                Some(SemanticRoleIr::Paragraph),
                children,
            );
            let mut style = ParagraphStyleIr::default();
            style.align = inherited_align;
            style.breakable = breakable;
            style.sticky = sticky;
            if !breakable || h_pt <= 48.0 {
                style.line_spacing_pt = Some(h_pt.max(1.0));
                style.space_after_pt = 0.0;
            } else {
                style.line_spacing_pt = Some(1.0);
                style.space_after_pt = (h_pt - 1.0).max(0.0);
            }
            style.resolved_par_spacing_pt = Some(below_pt.max(0.0));
            return vec![BlockNode::Paragraph {
                id,
                content: Vec::new(),
                style,
                bookmark: None,
            }];
        }
        if let Some((breakable, sticky, height, _, (in_l, in_r, in_t, in_b), sem)) = blk_props {
            if let Some(sem) = sem {
                // Cross-page blocks have one semantic tag around several
                // anonymous page groups. Restore the enclosing constraints
                // before the fragments are rejoined by IR normalization.
                if (sem.trailing_space_fr.is_some() || height.is_some())
                    && child_blocks.iter().all(|b| matches!(b, BlockNode::Container(_)))
                {
                    for block in &mut child_blocks {
                        if let BlockNode::Container(c) = block {
                            c.style.inset = sem.inset;
                            c.explicit_height_pt = height;
                            c.trailing_space_fr = sem.trailing_space_fr;
                        }
                    }
                }
            } else if let Some(h) = height
                && let [BlockNode::Paragraph { id, style, content, .. }] = child_blocks.as_mut_slice()
                && !content.is_empty()
                && self.layout.reference_layout.get(id)
                    .and_then(|l| l.paragraph_lines)
                    .is_none_or(|lines| lines.line_count == 1)
            {
                style.explicit_block_height_pt = Some(h);
            } else if let Some(height_pt) = height
                && let (Some(first), Some(last)) = (child_blocks.first(), child_blocks.last())
                && child_blocks.iter().all(|block| {
                    block.node_id().is_set()
                        && matches!(block, BlockNode::Paragraph { .. } | BlockNode::Heading { .. })
                })
            {
                let layout = self.layout.reference_layout.entry(last.node_id()).or_default();
                layout.fixed_text_block = Some(ir::FixedTextBlockIr {
                    first: first.node_id(),
                    height_pt,
                });
            }
            self.apply_padding_to_child_blocks(&mut child_blocks, in_l, in_r, in_t, in_b);
            let unbreakable = !breakable;
            if sticky || unbreakable {
                Self::visit_flow_paragraphs(&mut child_blocks, true, &mut |style, last| {
                    if unbreakable {
                        style.breakable = false;
                    }
                    style.sticky |= if last { sticky } else { unbreakable };
                });
            }
        }
        child_blocks
    }
}

#[cfg(test)]
mod tests {
    use compiler::{CompiledTypstDocument, TypstWorld};
    use ir::BlockNode;

    #[test]
    fn non_uniform_rounded_callout_preserves_fill_and_all_four_borders() {
        let src = r##"
#set page(paper: "a4", margin: 2cm)
#let callout(title, body, bg: rgb("#EFF6FF"), bd: rgb("#13294B")) = {
  block(
    width: 100%,
    fill: bg,
    stroke: (left: 3pt + bd, rest: 0.4pt + rgb("#CBD5E1")),
    radius: (right: 3pt),
    inset: (x: 10pt, y: 8pt),
    breakable: true,
    [
      #text(weight: "bold", fill: bd)[#title]
      #v(2pt)
      #body
    ],
  )
}
#callout("标题", [正文说明内容], bg: rgb("#EFF6FF"), bd: rgb("#13294B"))
#grid(
  columns: (1fr, 1fr),
  gutter: 12pt,
  callout("左卡片", [内容A], bg: rgb("#F8FAFC"), bd: rgb("#DC2626")),
  callout("右卡片", [内容B], bg: rgb("#F8FAFC"), bd: rgb("#007AFF")),
)
"##;
        let world = TypstWorld::from_str(src, None);
        let compiled = CompiledTypstDocument::compile(&world).expect("compile");
        let doc = crate::extract_document_ir(&compiled, &world);

        fn collect_containers<'a>(
            blocks: &'a [BlockNode],
            out: &mut Vec<&'a ir::ContainerIr>,
        ) {
            for b in blocks {
                match b {
                    BlockNode::Container(c) => {
                        out.push(c);
                        collect_containers(&c.body, out);
                    }
                    BlockNode::Table(t) => {
                        for r in &t.rows {
                            for cell in &r.cells {
                                collect_containers(&cell.blocks, out);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }

        let mut containers = Vec::new();
        collect_containers(&doc.blocks, &mut containers);
        for s in &doc.sections {
            collect_containers(&s.blocks, &mut containers);
        }
        assert_eq!(
            containers.len(),
            3,
            "expected 3 callout containers, got blocks: {:#?}",
            doc.blocks
        );

        let expected = [
            ("EFF6FF", "13294B"),
            ("F8FAFC", "DC2626"),
            ("F8FAFC", "007AFF"),
        ];
        for (idx, (exp_fill, exp_left)) in expected.iter().enumerate() {
            let st = &containers[idx].style;
            assert_eq!(
                st.fill.as_deref(),
                Some(*exp_fill),
                "callout #{idx} fill must not be overwritten by border curve color"
            );
            let left = st.borders.left.as_ref().expect("left accent border");
            assert_eq!(left.color, *exp_left);
            assert!((left.thickness_pt - 3.0).abs() < 0.1);
            for (side_name, side) in [
                ("top", &st.borders.top),
                ("right", &st.borders.right),
                ("bottom", &st.borders.bottom),
            ] {
                let border = side
                    .as_ref()
                    .unwrap_or_else(|| panic!("callout #{idx} missing {side_name} border"));
                assert_eq!(border.color, "CBD5E1");
                assert!((border.thickness_pt - 0.4).abs() < 0.1);
            }
        }
    }
}

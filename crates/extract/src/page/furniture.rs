//! Header and footer artifact extraction, spacing normalization, and indent reconciliation.

use typst::foundations::StyleChain;
use typst::layout::Point;
use typst::pdf::{ArtifactElem, ArtifactKind};

use crate::ExtractorContext;
use crate::frame_tree::TreeNode;
use ir::{BlockNode, HAlignIr};

impl<'a> ExtractorContext<'a> {
    pub(super) fn zero_header_footer_paragraph_spacing(&mut self, blocks: &mut Vec<BlockNode>) {
        for block in blocks.iter_mut() {
            if let BlockNode::Paragraph {
                id, content, style, ..
            } = block
            {
                if !id.is_unset() {
                    self.layout.reference_layout.remove(id);
                }
                style.space_before_pt = 0.0;
                style.space_after_pt = 0.0;
                style.resolved_par_spacing_pt = None;
                style.resolved_par_leading_pt = None;
                if content.is_empty() {
                    style.line_spacing_pt = None;
                }
            }
        }
        // Drop furniture slots consisting solely of empty spacer paragraphs (e.g. `#block(height: 100%)[]`).
        if blocks.iter().all(|b| {
            matches!(
                b,
                BlockNode::Paragraph {
                    content,
                    bookmark: None,
                    ..
                } if content.is_empty()
            )
        }) {
            blocks.clear();
        }
    }

    /// When an outer transparent full-bleed wrapper `Group` at `x = 0` pulls a header/footer
    /// table or paragraph all the way to `-margin_left_pt` even though its visible content starts
    /// further right (e.g. `#pad(x: 20pt)` inside `#pad(x: -40pt)`), restore `left_indent_pt` to
    /// match the actual laid-out `vis_min_x`.
    pub(super) fn reconcile_furniture_left_indent(
        blocks: &mut [BlockNode],
        vis_min_x: f64,
        margin_left_pt: f64,
    ) {
        if !vis_min_x.is_finite() || vis_min_x < 0.0 {
            return;
        }
        for block in blocks.iter_mut() {
            match block {
                BlockNode::Table(t) if t.align == HAlignIr::Left => {
                    let mut col0_has_content = false;
                    let mut col0_left_aligned = true;
                    let mut col0_inset_left = f64::INFINITY;
                    for row in &t.rows {
                        if let Some(cell) = row.cells.first().filter(|c| c.x == 0 && !c.blocks.is_empty()) {
                            col0_has_content = true;
                            if !matches!(cell.halign, HAlignIr::Left | HAlignIr::Justify) {
                                col0_left_aligned = false;
                            }
                            col0_inset_left = col0_inset_left.min(cell.inset.left);
                        }
                    }
                    if col0_has_content && col0_left_aligned {
                        let inset = if col0_inset_left.is_finite() {
                            col0_inset_left
                        } else {
                            0.0
                        };
                        let expected_indent = (vis_min_x - inset).max(0.0) - margin_left_pt;
                        if t.left_indent_pt < expected_indent - 1.5 {
                            t.left_indent_pt = expected_indent;
                        }
                    }
                }
                BlockNode::Paragraph { style, .. }
                    if matches!(style.align, HAlignIr::Left | HAlignIr::Justify) =>
                {
                    let expected_indent = vis_min_x.max(0.0) - margin_left_pt;
                    if style.left_indent_pt < expected_indent - 1.5 {
                        style.left_indent_pt = expected_indent;
                    }
                }
                _ => {}
            }
        }
    }

    /// Measure the visual bounding box `(min_x, min_y, max_x, max_y)` of the actual visible leaf
    /// items (text, visible shapes, images) inside a header/footer `ArtifactElem`, descending
    /// through transparent wrapper `Group`s rather than stopping at their outer `(0, 0)` box.
    pub(super) fn find_artifact_content_bounds(
        &self,
        nodes: &[TreeNode],
        offset: Point,
        target_kind: ArtifactKind,
    ) -> Option<(f64, f64, f64, f64)> {
        for node in nodes {
            match node {
                TreeNode::Element { elem, children, .. } => {
                    if let Some(artifact) = elem.to_packed::<ArtifactElem>()
                        && artifact.kind.get(StyleChain::default()) == target_kind
                    {
                        let mut min_x = f64::INFINITY;
                        let mut min_y = f64::INFINITY;
                        let mut max_x = f64::NEG_INFINITY;
                        let mut max_y = f64::NEG_INFINITY;
                        Self::accumulate_visible_leaf_bbox(
                            children,
                            offset,
                            &mut min_x,
                            &mut min_y,
                            &mut max_x,
                            &mut max_y,
                        );
                        if min_x.is_finite()
                            && min_y.is_finite()
                            && max_x.is_finite()
                            && max_y.is_finite()
                        {
                            return Some((min_x, min_y, max_x, max_y));
                        }
                    }
                    if let Some(bounds) =
                        self.find_artifact_content_bounds(children, offset, target_kind)
                    {
                        return Some(bounds);
                    }
                }
                TreeNode::Group { pos, children, .. } => {
                    if let Some(bounds) =
                        self.find_artifact_content_bounds(children, offset + *pos, target_kind)
                    {
                        return Some(bounds);
                    }
                }
                _ => {}
            }
        }
        None
    }

    fn accumulate_visible_leaf_bbox(
        nodes: &[TreeNode],
        offset: Point,
        min_x: &mut f64,
        min_y: &mut f64,
        max_x: &mut f64,
        max_y: &mut f64,
    ) {
        for node in nodes {
            match node {
                TreeNode::Text { text, pos, .. } => {
                    if text.text.trim().is_empty() {
                        continue;
                    }
                    let x = (offset.x + pos.x).to_pt();
                    let y = (offset.y + pos.y - text.size * 0.85).to_pt();
                    *min_x = min_x.min(x);
                    *min_y = min_y.min(y);
                    *max_x = max_x.max(x + text.width().to_pt());
                    *max_y = max_y.max(y + text.size.to_pt() * 1.15);
                }
                TreeNode::Group {
                    group,
                    pos,
                    children,
                } => {
                    if !children.is_empty() {
                        Self::accumulate_visible_leaf_bbox(
                            children,
                            offset + *pos,
                            min_x,
                            min_y,
                            max_x,
                            max_y,
                        );
                    } else {
                        let gx = (offset.x + pos.x).to_pt();
                        let gy = (offset.y + pos.y).to_pt();
                        let gsz = group.frame.size();
                        if gsz.x.to_pt() > 0.0 && gsz.y.to_pt() > 0.0 {
                            *min_x = min_x.min(gx);
                            *min_y = min_y.min(gy);
                            *max_x = max_x.max(gx + gsz.x.to_pt());
                            *max_y = max_y.max(gy + gsz.y.to_pt());
                        }
                    }
                }
                TreeNode::Element { elem, children, .. } => {
                    if elem.is::<typst::layout::HideElem>() {
                        continue;
                    }
                    Self::accumulate_visible_leaf_bbox(
                        children, offset, min_x, min_y, max_x, max_y,
                    );
                }
                TreeNode::Image { size, pos, .. } => {
                    let x = (offset.x + pos.x).to_pt();
                    let y = (offset.y + pos.y).to_pt();
                    *min_x = min_x.min(x);
                    *min_y = min_y.min(y);
                    *max_x = max_x.max(x + size.x.to_pt());
                    *max_y = max_y.max(y + size.y.to_pt());
                }
                TreeNode::Shape { shape, pos, .. } => {
                    if shape.fill.is_none() && shape.stroke.is_none() {
                        continue;
                    }
                    let b = shape.geometry.bbox(None);
                    let x = (offset.x + pos.x + b.min.x).to_pt();
                    let y = (offset.y + pos.y + b.min.y).to_pt();
                    *min_x = min_x.min(x);
                    *min_y = min_y.min(y);
                    *max_x = max_x.max(x + b.size().x.to_pt());
                    *max_y = max_y.max(y + b.size().y.to_pt());
                }
                _ => {}
            }
        }
    }

    pub(super) fn collect_header_footer_artifacts(
        &mut self,
        node: &TreeNode,
        header_region_h_pt: f64,
        footer_region_h_pt: f64,
        header: &mut Vec<BlockNode>,
        footer: &mut Vec<BlockNode>,
    ) {
        match node {
            TreeNode::Element { elem, children, .. } => {
                if let Some(artifact) = elem.to_packed::<ArtifactElem>() {
                    match artifact.kind.get(StyleChain::default()) {
                        ArtifactKind::Header => {
                            let blocks = self.with_scope(|ctx| {
                                ctx.scope.active_region_height_pt = Some(header_region_h_pt);
                                let align =
                                    ctx.infer_node_halign(children).unwrap_or(HAlignIr::Left);
                                ctx.extract_blocks_from_nodes(children, 0, align)
                            });
                            header.extend(blocks);
                            return;
                        }
                        ArtifactKind::Footer => {
                            let blocks = self.with_scope(|ctx| {
                                ctx.scope.active_region_height_pt = Some(footer_region_h_pt);
                                let align =
                                    ctx.infer_node_halign(children).unwrap_or(HAlignIr::Left);
                                ctx.extract_blocks_from_nodes(children, 0, align)
                            });
                            footer.extend(blocks);
                            return;
                        }
                        _ => {}
                    }
                }
                for child in children {
                    self.collect_header_footer_artifacts(
                        child,
                        header_region_h_pt,
                        footer_region_h_pt,
                        header,
                        footer,
                    );
                }
            }
            TreeNode::Group { children, .. } => {
                for child in children {
                    self.collect_header_footer_artifacts(
                        child,
                        header_region_h_pt,
                        footer_region_h_pt,
                        header,
                        footer,
                    );
                }
            }
            _ => {}
        }
    }
}

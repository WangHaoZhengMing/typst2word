//! `#place(dx, dy, ...)` 2D positioned canvas extraction (both local `Group` canvases and
//! top-level page-relative cover/poster runs).

use typst::layout::{
    AlignElem, BlockElem, ColbreakElem, GridElem, GroupItem, HideElem, MoveElem, PadElem,
    PagebreakElem, PlaceElem, RotateElem, ScaleElem, VElem,
};
use typst::model::{ParElem, TableElem};
use typst::syntax::Span;
use typst::visualize::ImageElem;

use compiler::compile::is_cetz_span;
use crate::ExtractorContext;
use crate::frame_tree::{TreeNode, decode_page_and_local_y};
use ir::{
    BlockNode, BordersIr, HAlignIr, InlineNode, NodeId, ParagraphStyleIr, SemanticRoleIr,
    ShapeIr, ShapeKindIr, SidesPtIr,
};

impl<'a> ExtractorContext<'a> {
    fn unwraps_to_atomic_placed_target(mut node: &TreeNode) -> bool {
        while let TreeNode::Element { elem, children, .. } = node {
            if elem.is::<ImageElem>()
                || Self::is_native_shape_elem(elem)
                || elem.is::<RotateElem>()
                || elem.is::<ScaleElem>()
                || elem.is::<MoveElem>()
            {
                return true;
            }
            if (elem.is::<PlaceElem>()
                || (elem.elem().name() == "context" && !is_cetz_span(elem.span()))
                || elem.is::<BlockElem>()
                || elem.is::<AlignElem>()
                || elem.is::<PadElem>())
                && children.len() == 1
            {
                node = &children[0];
                continue;
            }
            return false;
        }
        matches!(node, TreeNode::Group { .. })
    }

    fn unwrap_placed_child(mut node: &TreeNode) -> &TreeNode {
        while let TreeNode::Element { elem, children, .. } = node {
            if (elem.is::<PlaceElem>()
                || (elem.elem().name() == "context" && !is_cetz_span(elem.span())))
                && children.len() == 1
                && matches!(children[0], TreeNode::Group { .. } | TreeNode::Element { .. })
            {
                node = &children[0];
                continue;
            }
            if (elem.is::<BlockElem>() || elem.is::<AlignElem>() || elem.is::<PadElem>())
                && children.len() == 1
                && Self::unwraps_to_atomic_placed_target(&children[0])
            {
                node = &children[0];
                continue;
            }
            break;
        }
        node
    }

    pub(crate) fn contains_table_or_grid(nodes: &[TreeNode]) -> bool {
        for node in nodes {
            match node {
                TreeNode::Element { elem, children, .. } => {
                    if elem.is::<TableElem>() || elem.is::<GridElem>() {
                        return true;
                    }
                    if Self::contains_table_or_grid(children) {
                        return true;
                    }
                }
                TreeNode::Group { children, .. } => {
                    if Self::contains_table_or_grid(children) {
                        return true;
                    }
                }
                _ => {}
            }
        }
        false
    }

    fn is_transparent_place_container(elem: &typst::foundations::Content, children: &[TreeNode]) -> bool {
        if elem.elem().name() == "context"
            && !is_cetz_span(elem.span())
            && !Self::contains_cetz_shapes_recursive(children)
        {
            return true;
        }
        if elem.is::<AlignElem>() {
            return true;
        }
        if elem.is::<BlockElem>() {
            let has_direct_bg = children.iter().any(|c| matches!(c, TreeNode::Shape { .. }));
            return !has_direct_bg;
        }
        false
    }

    pub(crate) fn is_ignorable_for_placed_run(node: &TreeNode) -> bool {
        match node {
            TreeNode::Text { text, .. } => text.text.trim().is_empty(),
            TreeNode::Link { .. } => true,
            TreeNode::Element { elem, children, .. } => {
                if Self::is_page_furniture_elem(elem) || elem.is::<HideElem>() {
                    return true;
                }
                if elem.is::<PagebreakElem>() || elem.is::<ColbreakElem>() {
                    return false;
                }
                if elem.is::<PlaceElem>() {
                    return false;
                }
                if elem.is::<VElem>() {
                    return children.iter().all(Self::is_ignorable_for_placed_run);
                }
                if elem.is::<ParElem>() {
                    return children.iter().all(Self::is_ignorable_for_placed_run);
                }
                children.is_empty() && !Self::is_native_shape_elem(elem) && !elem.is::<ImageElem>()
            }
            TreeNode::Group { .. } | TreeNode::Image { .. } | TreeNode::Shape { .. } => false,
        }
    }

    fn placed_item_raw_bbox(target: &TreeNode) -> Option<(f64, f64, f64, f64)> {
        match target {
            TreeNode::Group { group: cg, pos, .. } => {
                let gw = cg.frame.size().x.to_pt();
                let gh = cg.frame.size().y.to_pt();
                if gw > 0.0 && gh > 0.0 {
                    Some((pos.x.to_pt(), pos.y.to_pt(), gw, gh))
                } else {
                    let (bx, by, bw, bh) = Self::estimate_nodes_bbox(std::slice::from_ref(target));
                    (bx.is_finite() && by.is_finite()).then_some((bx, by, bw, bh))
                }
            }
            TreeNode::Element {
                elem,
                pos,
                children: ec,
                ..
            } => {
                if elem.is::<ImageElem>() {
                    if let Some((ip, isz)) = Self::find_image_pos_and_size(ec) {
                        return Some((
                            ip.x.to_pt(),
                            ip.y.to_pt(),
                            isz.x.to_pt().max(1.0),
                            isz.y.to_pt().max(1.0),
                        ));
                    }
                    let (bx, by, bw, bh) = Self::estimate_nodes_bbox(ec);
                    Some((bx, by, bw.max(10.0), bh.max(2.0)))
                } else if Self::is_native_shape_elem(elem)
                    || elem.is::<RotateElem>()
                    || elem.is::<ScaleElem>()
                    || elem.is::<MoveElem>()
                {
                    let (bx, by, bw, bh) = Self::estimate_nodes_bbox(std::slice::from_ref(target));
                    if bx.is_finite() && by.is_finite() && (bw > 0.0 || bh > 0.0) {
                        Some((bx, by, bw.max(10.0), bh.max(2.0)))
                    } else {
                        Some((pos.x.to_pt(), pos.y.to_pt(), 10.0, 2.0))
                    }
                } else {
                    let bbox_nodes = if elem.is::<PlaceElem>() {
                        ec.as_slice()
                    } else {
                        std::slice::from_ref(target)
                    };
                    let (bx, by, bw, bh) = Self::estimate_nodes_bbox(bbox_nodes);
                    if bx.is_finite() && by.is_finite() && (bw > 0.0 || bh > 0.0) {
                        Some((bx, by, bw, bh))
                    } else {
                        None
                    }
                }
            }
            _ => None,
        }
    }

    fn find_image_pos_and_size(
        nodes: &[TreeNode],
    ) -> Option<(typst::layout::Point, typst::layout::Size)> {
        for node in nodes {
            match node {
                TreeNode::Image { pos, size, .. } => return Some((*pos, *size)),
                TreeNode::Element { children, .. } | TreeNode::Group { children, .. } => {
                    if let Some(found) = Self::find_image_pos_and_size(children) {
                        return Some(found);
                    }
                }
                _ => {}
            }
        }
        None
    }

    fn collect_explicit_place_nodes<'n>(
        nodes: &'n [TreeNode],
        out: &mut Vec<&'n TreeNode>,
    ) -> bool {
        for node in nodes {
            if Self::is_ignorable_for_placed_run(node) {
                continue;
            }
            if let TreeNode::Element { elem, children, .. } = node {
                if elem.is::<PlaceElem>() {
                    out.push(node);
                    continue;
                }
                if Self::is_transparent_place_container(elem, children)
                    && Self::collect_explicit_place_nodes(children, out)
                {
                    continue;
                }
            }
            return false;
        }
        true
    }

    fn node_only_explicit_places_on_page<'n>(
        node: &'n TreeNode,
        target_page: Option<usize>,
    ) -> Option<(usize, Vec<&'n TreeNode>)> {
        if Self::is_ignorable_for_placed_run(node) {
            return None;
        }
        let mut places = Vec::new();
        match node {
            TreeNode::Element { elem, children, .. } if elem.is::<PlaceElem>() => {
                places.push(node);
            }
            TreeNode::Element { elem, children, .. }
                if Self::is_transparent_place_container(elem, children) =>
            {
                if !Self::collect_explicit_place_nodes(children, &mut places) || places.is_empty() {
                    return None;
                }
            }
            _ => return None,
        }
        let mut resolved_page = target_page;
        for p in &places {
            let target = Self::unwrap_placed_child(p);
            let (_, raw_y, _, _) = Self::placed_item_raw_bbox(target)?;
            let (p_idx, _, _) = decode_page_and_local_y(raw_y, 0.0);
            match resolved_page {
                Some(tp) if tp != p_idx => return None,
                None => resolved_page = Some(p_idx),
                _ => {}
            }
        }
        resolved_page.map(|p| (p, places))
    }

    pub(crate) fn peek_next_non_ignorable_node<'n>(
        &self,
        nodes: &'n [TreeNode],
    ) -> Option<&'n TreeNode> {
        for node in nodes {
            if Self::is_ignorable_for_placed_run(node) {
                continue;
            }
            if let TreeNode::Element { elem, children, .. } = node
                && Self::is_transparent_place_container(elem, children)
            {
                if let Some(inner) = self.peek_next_non_ignorable_node(children) {
                    return Some(inner);
                }
                continue;
            }
            return Some(node);
        }
        None
    }

    pub(crate) fn should_insert_pagebreak_after_placed_run(
        &self,
        rest: &[TreeNode],
        run_page_idx: usize,
    ) -> bool {
        let Some(next_node) = self.peek_next_non_ignorable_node(rest) else {
            return false;
        };
        if let TreeNode::Element { elem, .. } = next_node
            && (elem.is::<PagebreakElem>() || elem.is::<ColbreakElem>())
        {
            return false;
        }
        self.nodes_first_page_top_y(std::slice::from_ref(next_node))
            .is_some_and(|(next_page_idx, _, _)| next_page_idx != run_page_idx)
    }

    /// Detect and extract a page-level run of `>= 2` explicit `PlaceElem`s sharing the same
    /// decoded `page_idx` into a single `page_relative` `<wp:anchor>` carrier paragraph.
    pub(crate) fn try_extract_placed_page_run(
        &mut self,
        nodes: &[TreeNode],
        list_level: usize,
        inherited_align: HAlignIr,
    ) -> Option<(usize, usize, BlockNode)> {
        let (run_page_idx, _) = Self::node_only_explicit_places_on_page(nodes.first()?, None)?;
        let mut consumed = 0usize;
        let mut place_count = 0usize;
        for node in nodes {
            if Self::is_ignorable_for_placed_run(node) {
                consumed += 1;
                continue;
            }
            if let Some((_, places)) =
                Self::node_only_explicit_places_on_page(node, Some(run_page_idx))
            {
                place_count += places.len();
                consumed += 1;
            } else {
                break;
            }
        }
        if place_count < 2 || consumed == 0 {
            return None;
        }
        let block = self.try_extract_placed_canvas_nodes(
            &nodes[..consumed],
            true,
            None,
            list_level,
            inherited_align,
        )?;
        Some((consumed, run_page_idx, block))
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
        self.try_extract_placed_canvas_nodes(
            children,
            false,
            Some(gh_pt),
            list_level,
            inherited_align,
        )
    }

    pub(crate) fn try_extract_placed_canvas_nodes(
        &mut self,
        nodes: &[TreeNode],
        page_relative: bool,
        canvas_height_pt: Option<f64>,
        list_level: usize,
        inherited_align: HAlignIr,
    ) -> Option<BlockNode> {
        let mut raw_items: Vec<&TreeNode> = Vec::new();
        let all_explicit_place = if page_relative {
            if !Self::collect_explicit_place_nodes(nodes, &mut raw_items) {
                return None;
            }
            if raw_items.len() < 2 {
                return None;
            }
            true
        } else {
            let explicit = nodes.len() >= 2
                && nodes.iter().all(|ch| {
                    matches!(ch, TreeNode::Element { elem, .. } if elem.is::<PlaceElem>())
                });
            raw_items.extend(nodes.iter());
            explicit
        };

        let mut items: Vec<(&TreeNode, f64, f64, f64, f64)> = Vec::with_capacity(raw_items.len());
        let mut expected_page_idx: Option<usize> = None;

        for raw_ch in &raw_items {
            let target = Self::unwrap_placed_child(raw_ch);
            if !all_explicit_place
                && !matches!(target, TreeNode::Group { .. })
                && !matches!(target, TreeNode::Element { elem, .. } if elem.is::<ImageElem>() || Self::is_native_shape_elem(elem))
            {
                return None;
            }
            let Some((raw_x, raw_y, w, h)) = Self::placed_item_raw_bbox(target) else {
                if page_relative {
                    continue;
                }
                return None;
            };
            let (x, local_y) = if page_relative {
                let (p_idx, ly, lx) = decode_page_and_local_y(raw_y, raw_x);
                match expected_page_idx {
                    Some(ep) if ep != p_idx => return None,
                    None => expected_page_idx = Some(p_idx),
                    _ => {}
                }
                (lx, ly)
            } else {
                (raw_x, raw_y)
            };
            items.push((target, x, local_y, w, h));
        }

        if items.len() < 2 {
            return None;
        }

        if !all_explicit_place {
            let has_2d_overlap = items.iter().enumerate().any(|(i, &(_, xa, ya, _wa, ha))| {
                items.iter().skip(i + 1).any(|&(_, xb, yb, _wb, hb)| {
                    (xa - xb).abs() >= 60.0
                        && (xa >= 60.0 || xb >= 60.0)
                        && ya < yb + hb - 2.0
                        && yb < ya + ha - 2.0
                })
            });
            if !has_2d_overlap {
                return None;
            }
        } else if page_relative {
            let has_distinct_positions = items.iter().enumerate().any(|(i, &(_, xa, ya, _, _))| {
                items
                    .iter()
                    .skip(i + 1)
                    .any(|&(_, xb, yb, _, _)| (xa - xb).abs() >= 1.0 || (ya - yb).abs() >= 1.0)
            });
            if !has_distinct_positions {
                return None;
            }
        }

        let mut inlines: Vec<InlineNode> = Vec::new();
        if !page_relative {
            // Invisible inline spacer reserving `canvas_height_pt` vertical height in normal flow.
            inlines.push(InlineNode::ShapeInline(ShapeIr {
                id: NodeId::UNSET,
                kind: ShapeKindIr::Rect,
                width_pt: 1.0,
                height_pt: canvas_height_pt.unwrap_or(1.0).max(1.0),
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
                placed_page_relative: false,
                placed_behind_text: false,
                baseline_shift_pt: None,
            }));
        }

        for (target, x, local_y, w, h) in items {
            match target {
                TreeNode::Element {
                    elem,
                    children: ec,
                    ..
                } if elem.is::<ImageElem>() => {
                    if let Some(img_elem) = elem.to_packed::<ImageElem>()
                        && let Some(mut img_ir) =
                            self.extract_image_elem(img_elem, ec, HAlignIr::Left)
                    {
                        img_ir.placed_offset_pt = Some((x, local_y));
                        img_ir.placed_page_relative = page_relative;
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
                        shape_ir.placed_offset_pt = Some((x, local_y));
                        shape_ir.placed_page_relative = page_relative;
                        self.report.shapes_count += 1;
                        inlines.push(InlineNode::ShapeInline(shape_ir));
                    }
                }
                TreeNode::Element {
                    elem,
                    pos,
                    children: ec,
                    ..
                } if elem.is::<RotateElem>() || elem.is::<ScaleElem>() || elem.is::<MoveElem>() => {
                    if let Some(mut shape_ir) = self.try_extract_transformed_shape(
                        elem,
                        *pos,
                        ec,
                        list_level,
                        HAlignIr::Left,
                    ) {
                        shape_ir.placed_offset_pt = Some((x, local_y));
                        shape_ir.placed_page_relative = page_relative;
                        self.report.shapes_count += 1;
                        inlines.push(InlineNode::ShapeInline(shape_ir));
                    }
                }
                TreeNode::Group {
                    group: cg,
                    pos: cpos,
                    children: cchildren,
                } => {
                    if let Some(BlockNode::ShapeBlock(mut styled_shape)) = self
                        .try_extract_styled_container_group(
                            cg,
                            *cpos,
                            cchildren,
                            list_level,
                            inherited_align,
                        )
                    {
                        styled_shape.placed_offset_pt = Some((x, local_y));
                        styled_shape.placed_page_relative = page_relative;
                        self.report.shapes_count += 1;
                        inlines.push(InlineNode::ShapeInline(styled_shape));
                        continue;
                    }
                    let cw_pt = cg.frame.size().x.to_pt();
                    let ch_pt = cg.frame.size().y.to_pt();
                    let sub_blocks = self.with_scope(|ctx| {
                        ctx.scope.active_group_bounds_pt = Some((0.0, cw_pt));
                        ctx.scope.active_avail_width_pt = Some(cw_pt.max(20.0));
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
                        placed_offset_pt: Some((x, local_y)),
                        placed_page_relative: page_relative,
                        placed_behind_text: false,
                        baseline_shift_pt: None,
                    }));
                }
                TreeNode::Element { elem, children, .. } => {
                    let extract_nodes = if elem.is::<PlaceElem>() {
                        children.as_slice()
                    } else {
                        std::slice::from_ref(target)
                    };
                    let has_table_or_grid = Self::contains_table_or_grid(extract_nodes);
                    let mut sub_blocks = self.with_scope(|ctx| {
                        ctx.scope.active_group_bounds_pt = Some((x, x + w.max(20.0)));
                        ctx.scope.active_avail_width_pt = Some(w.max(20.0));
                        ctx.extract_blocks_from_nodes(extract_nodes, list_level, inherited_align)
                    });
                    if sub_blocks.is_empty() {
                        continue;
                    }
                    if sub_blocks.len() == 1 && matches!(sub_blocks[0], BlockNode::ShapeBlock(_)) {
                        if let Some(BlockNode::ShapeBlock(mut shape_ir)) = sub_blocks.pop() {
                            shape_ir.placed_offset_pt = Some((x, local_y));
                            shape_ir.placed_page_relative = page_relative;
                            self.report.shapes_count += 1;
                            inlines.push(InlineNode::ShapeInline(shape_ir));
                        }
                    } else if sub_blocks.len() == 1
                        && matches!(sub_blocks[0], BlockNode::ImageBlock(_))
                    {
                        if let Some(BlockNode::ImageBlock(mut img_ir)) = sub_blocks.pop() {
                            img_ir.placed_offset_pt = Some((x, local_y));
                            img_ir.placed_page_relative = page_relative;
                            self.report.images_count += 1;
                            inlines.push(InlineNode::ImageInline(img_ir));
                        }
                    } else {
                        let box_w = if has_table_or_grid {
                            (w + 8.0).max(20.0)
                        } else {
                            (w + 6.0).max(20.0)
                        };
                        self.report.shapes_count += 1;
                        inlines.push(InlineNode::ShapeInline(ShapeIr {
                            id: NodeId::UNSET,
                            kind: ShapeKindIr::Rect,
                            width_pt: box_w,
                            height_pt: (h + 20.0).max(24.0),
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
                            placed_offset_pt: Some((x, local_y)),
                            placed_page_relative: page_relative,
                            placed_behind_text: false,
                            baseline_shift_pt: None,
                        }));
                    }
                }
                _ => {}
            }
        }

        if page_relative && inlines.is_empty() {
            return None;
        }

        let id = self.alloc_node_with_fragments(
            Span::detached(),
            None,
            Some(SemanticRoleIr::Paragraph),
            nodes,
        );
        Some(BlockNode::Paragraph {
            id,
            content: inlines,
            style: ParagraphStyleIr {
                align: HAlignIr::Left,
                space_before_pt: 0.0,
                space_after_pt: 0.0,
                line_spacing_pt: if page_relative { Some(1.0) } else { None },
                resolved_font_size_pt: None,
                ..Default::default()
            },
            bookmark: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use compiler::{CompiledTypstDocument, TypstWorld};
    use ir::{BlockNode, InlineNode};

    use crate::extract_document_ir;

    #[test]
    fn top_level_place_cover_page_yields_page_relative_anchors_with_decoded_local_y() {
        // Minimal 1x1 transparent PNG encoded in base64/bytes written via virtual FS?
        // Actually we can use an inline SVG image via `image(bytes("<svg .../>"))` or `rect`/`line`/`table`/placed block!
        let src = r#"
#set page(paper: "a4", margin: 0pt)
#let svg_logo = bytes("<svg xmlns='http://www.w3.org/2000/svg' width='100' height='40'><rect width='100' height='40' fill='navy'/></svg>")
#place(dx: 40pt, dy: 50pt, image(svg_logo, width: 100pt))
#place(dx: 380pt, dy: 80pt, line(length: 60pt, stroke: 1pt))
#place(center + top, dy: 200pt)[#block(width: 240pt, align(center)[Cover Title])]
#place(center + top, dy: 340pt)[#table(columns: (80pt, 160pt), [Author], [Alice])]
#pagebreak()
#set page(margin: 72pt)
= Body Section
Normal paragraph on page 2.
"#;
        let world = TypstWorld::from_str(src, None);
        let compiled = CompiledTypstDocument::compile(&world).expect("compile");
        let doc = extract_document_ir(&compiled, &world);

        assert!(!doc.blocks.is_empty(), "cover section must have blocks");
        let cover_para = doc
            .blocks
            .iter()
            .find_map(|b| match b {
                BlockNode::Paragraph { content, style, .. }
                    if content.iter().any(|inl| match inl {
                        InlineNode::ImageInline(img) => img.placed_page_relative,
                        InlineNode::ShapeInline(sh) => sh.placed_page_relative,
                        _ => false,
                    }) =>
                {
                    Some((content, style))
                }
                _ => None,
            })
            .expect("cover page must emit page_relative placed carrier paragraph");

        let (content, style) = cover_para;
        assert_eq!(style.line_spacing_pt, Some(1.0));
        assert!(style.resolved_font_size_pt.is_none());

        let mut saw_image = false;
        let mut saw_line = false;
        let mut saw_title_box = false;
        let mut saw_table_box = false;

        for inl in content {
            match inl {
                InlineNode::ImageInline(img) => {
                    assert!(img.placed_page_relative);
                    let (x, y) = img.placed_offset_pt.expect("image placed offset");
                    assert!((x - 40.0).abs() < 2.0, "expected x~40, got {x}");
                    assert!(y < 842.0 && (y - 50.0).abs() < 2.0, "expected local y~50, got {y}");
                    saw_image = true;
                }
                InlineNode::ShapeInline(sh) => {
                    // Must NOT have an 841pt inline spacer on page_relative cover
                    assert!(sh.placed_offset_pt.is_some(), "unexpected inline spacer in cover");
                    assert!(sh.placed_page_relative);
                    let (_, y) = sh.placed_offset_pt.unwrap();
                    assert!(y < 842.0, "decoded local_y must be < 842pt, got {y}");
                    if matches!(sh.kind, ir::ShapeKindIr::Line { .. }) {
                        saw_line = true;
                    } else if sh
                        .body
                        .iter()
                        .any(|b| matches!(b, BlockNode::Table(_)))
                    {
                        saw_table_box = true;
                    } else if sh
                        .body
                        .iter()
                        .any(|b| matches!(b, BlockNode::Paragraph { .. }))
                    {
                        saw_title_box = true;
                    }
                }
                _ => {}
            }
        }

        assert!(saw_image, "expected placed image");
        assert!(saw_line, "expected placed line");
        assert!(saw_title_box, "expected placed title block");
        assert!(saw_table_box, "expected placed table block");
    }

    #[test]
    fn multi_page_placed_pages_in_same_section_decode_local_y_and_preserve_pagebreak() {
        let src = r#"
#set page(paper: "a4", margin: 72pt)
#place(dx: 20pt, dy: 40pt)[Page 1 Left]
#place(dx: 240pt, dy: 40pt)[Page 1 Right]
#pagebreak()
#place(dx: 20pt, dy: 60pt)[Page 2 Left]
#place(dx: 240pt, dy: 60pt)[Page 2 Right]
"#;
        let world = TypstWorld::from_str(src, None);
        let compiled = CompiledTypstDocument::compile(&world).expect("compile");
        let doc = extract_document_ir(&compiled, &world);

        let placed_paras: Vec<_> = doc
            .blocks
            .iter()
            .filter_map(|b| match b {
                BlockNode::Paragraph { content, .. }
                    if content
                        .iter()
                        .any(|inl| matches!(inl, InlineNode::ShapeInline(sh) if sh.placed_page_relative)) =>
                {
                    Some(content)
                }
                _ => None,
            })
            .collect();
        assert_eq!(placed_paras.len(), 2, "expected 2 placed pages: {:?}", doc.blocks);
        for content in placed_paras {
            for inl in content {
                if let InlineNode::ShapeInline(sh) = inl {
                    let (_, y) = sh.placed_offset_pt.unwrap();
                    assert!(y < 842.0, "local_y must be < 842pt, got {y}");
                }
            }
        }
        let pagebreaks = doc
            .blocks
            .iter()
            .filter(|b| matches!(b, BlockNode::PageBreak))
            .count();
        assert_eq!(pagebreaks, 1, "expected exactly 1 PageBreak between the 2 pages");
    }

    #[test]
    fn placed_cover_with_centered_horizon_table_keeps_page_valign_top() {
        let src = r#"
#set page(paper: "a4", margin: 0pt)
#place(center + top, dy: 200pt)[
  #table(
    columns: 2,
    align: center + horizon,
    [Title], [Value],
  )
]
#pagebreak()
Next Section Body
"#;
        let world = TypstWorld::from_str(src, None);
        let compiled = CompiledTypstDocument::compile(&world).expect("compile");
        let doc = extract_document_ir(&compiled, &world);
        assert_eq!(
            doc.page_setup.v_align,
            ir::VAlignIr::Top,
            "placed cover table's align: horizon must never set section <w:vAlign w:val=\"center\"/>"
        );
    }

    #[test]
    fn placed_cover_thin_filled_rect_underlines_inside_context_preserve_width_and_fill() {
        let src = r#"
#set page(paper: "a4", margin: 0pt)
#let fill_row(x, y, w, val) = context {
  place(top + left, dx: x * 1pt, dy: y * 1pt, box(val))
  place(top + left, dx: x * 1pt, dy: (y + 18) * 1pt, rect(width: w * 1pt, height: 0.72pt, fill: black, stroke: none))
}
#fill_row(195.84, 383.76, 308.4, [专业综合工程实践])
#fill_row(195.84, 417.84, 308.4, [报告题目])
"#;
        let world = TypstWorld::from_str(src, None);
        let compiled = CompiledTypstDocument::compile(&world).expect("compile");
        let doc = extract_document_ir(&compiled, &world);

        let underline_rects: Vec<_> = doc
            .blocks
            .iter()
            .flat_map(|b| match b {
                BlockNode::Paragraph { content, .. } => content.as_slice(),
                _ => &[],
            })
            .filter_map(|inl| match inl {
                InlineNode::ShapeInline(sh)
                    if sh.placed_page_relative
                        && sh.fill.as_deref() == Some("000000")
                        && sh.width_pt > 250.0 =>
                {
                    Some((sh.width_pt, sh.height_pt, sh.placed_offset_pt))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            underline_rects.len(),
            2,
            "expected 2 filled black cover underline rects (>250pt wide), got {underline_rects:?} in {:?}",
            doc.blocks
        );
        for (w, h, _) in underline_rects {
            assert!((w - 308.4).abs() < 1.0, "expected underline width 308.4pt, got {w}");
            assert!(h <= 2.0, "expected thin underline height <=2pt, got {h}");
        }
    }
}

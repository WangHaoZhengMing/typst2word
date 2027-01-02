//! Layout container extractors (`AlignElem`, `PadElem`, `ColumnsElem`, `StackElem`) and
//! group horizontal offset propagation.

use typst::foundations::{Packed, Smart};
use typst::introspection::Location;
use typst::layout::{
    AlignElem, ColumnsElem, Dir, GroupItem, HElem, HideElem, PadElem, Point, Spacing, StackElem,
    VElem,
};
use typst::text::TextElem;

use crate::ExtractorContext;
use crate::frame_tree::TreeNode;
use ir::{
    BlockNode, BordersIr, HAlignIr, InlineNode, NodeId, ParagraphStyleIr, SemanticRoleIr,
    SidesPtIr, TableCellIr, TableIr, TableKindIr, TableRowIr, VAlignIr,
};

impl<'a> ExtractorContext<'a> {
    /// Propagate horizontal offset when a laid-out `GroupItem` (such as an indented/centered
    /// `#block(...)` or a full-bleed `#pad(x: -2em)` header/footer bar) is offset relative to
    /// the current column's left edge.
    pub(crate) fn apply_group_left_offset(
        &self,
        group: &GroupItem,
        pos: Point,
        list_level: usize,
        blocks: &mut [BlockNode],
    ) {
        if self.scope.container_inset_pt > 0.1 || list_level > 0 {
            return;
        }
        let gx = pos.x.to_pt();
        let gw = group.frame.size().x.to_pt();
        let col_w = self.current_column_width_pt();
        if let Some((gl, gr)) = self.scope.active_group_bounds_pt {
            // When an enclosing `BlockElem(inset: ...)` or `PadElem` already narrowed `(gl, gr)`
            // inside `group`'s own unpadded outer frame `[gx, gx + gw]`, `apply_padding_to_child_blocks`
            // applies that inset once when leaving the outer element; skip here to avoid double-counting.
            // Note: a negative right inset (`inset: (left: 6.83pt, right: -16.23pt)`) pushes `gr`
            // past `content_right_pt`, so clamp the right-edge check against `content_right_pt`.
            let expected_right = gr.min(self.layout.content_right_pt);
            if gx <= gl - 0.5 && gx + gw >= expected_right - 0.5 {
                return;
            }
        }
        let (left_bound, _) = self.resolve_horizontal_bounds_pt(gx, gw);
        let group_left_offset = gx - left_bound;
        if group_left_offset < -1.5 {
            // Negative group outdent (e.g. `#pad(x: -2em)` full-bleed slide header/footer bars).
            for b in blocks {
                match b {
                    BlockNode::Paragraph { style, .. } => {
                        if matches!(style.align, HAlignIr::Left | HAlignIr::Justify)
                            && style.left_indent_pt > group_left_offset
                        {
                            style.left_indent_pt = group_left_offset;
                        }
                    }
                    BlockNode::Table(t) => {
                        if t.align == HAlignIr::Left && t.left_indent_pt > group_left_offset {
                            t.left_indent_pt = group_left_offset;
                        }
                    }
                    BlockNode::Container(c) => {
                        if c.left_indent_pt > group_left_offset {
                            c.left_indent_pt = group_left_offset;
                        }
                    }
                    BlockNode::ShapeBlock(sh) => {
                        sh.placed_offset_pt = match sh.placed_offset_pt {
                            Some((ox, oy)) => Some((ox.min(group_left_offset), oy)),
                            None => Some((group_left_offset, 0.0)),
                        };
                    }
                    BlockNode::Heading {
                        align,
                        left_indent_pt,
                        ..
                    }
                    | BlockNode::HorizontalRule {
                        align,
                        left_indent_pt,
                        ..
                    } => {
                        if *align == HAlignIr::Left && *left_indent_pt > group_left_offset {
                            *left_indent_pt = group_left_offset;
                        }
                    }
                    _ => {}
                }
            }
        } else if group_left_offset >= 2.0
            && gw > 20.0
            && gw < col_w - 2.0
            && group_left_offset <= col_w - gw + 6.0
        {
            for b in blocks {
                match b {
                    BlockNode::Paragraph { style, .. } => {
                        if matches!(style.align, HAlignIr::Left | HAlignIr::Justify)
                            && style.left_indent_pt < group_left_offset
                        {
                            style.left_indent_pt = group_left_offset;
                        }
                    }
                    BlockNode::List { indent_pt, .. } | BlockNode::Enum { indent_pt, .. } => {
                        if *indent_pt < group_left_offset {
                            *indent_pt = group_left_offset;
                        }
                    }
                    BlockNode::Table(t) => {
                        if t.align == HAlignIr::Left && t.left_indent_pt < group_left_offset {
                            t.left_indent_pt = group_left_offset;
                        }
                    }
                    BlockNode::Container(c) => {
                        if c.left_indent_pt < group_left_offset {
                            c.left_indent_pt = group_left_offset;
                        }
                    }
                    BlockNode::Heading {
                        align,
                        left_indent_pt,
                        ..
                    }
                    | BlockNode::HorizontalRule {
                        align,
                        left_indent_pt,
                        ..
                    } => {
                        if *align == HAlignIr::Left && *left_indent_pt < group_left_offset {
                            *left_indent_pt = group_left_offset;
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    pub(crate) fn extract_align_container(
        &mut self,
        al: &Packed<AlignElem>,
        loc: Location,
        children: &[TreeNode],
        blocks: &mut Vec<BlockNode>,
        list_level: usize,
    ) {
        let chain = self.scoped_style_chain(Some(loc));
        let (ha, _) = Self::alignment_to_ir(Smart::Custom(al.alignment.get(chain)));
        let child_blocks = self.extract_blocks_from_nodes(children, list_level, ha);
        blocks.extend(child_blocks);
    }

    pub(crate) fn extract_pad_container(
        &mut self,
        pad: &Packed<PadElem>,
        loc: Location,
        children: &[TreeNode],
        blocks: &mut Vec<BlockNode>,
        list_level: usize,
        inherited_align: HAlignIr,
    ) {
        let chain = self.scoped_style_chain(Some(loc));
        let base_font_pt = Self::resolve_length_pt(chain.get(TextElem::size).0, 11.0);
        let (cur_l, cur_r) = self
            .scope
            .active_group_bounds_pt
            .unwrap_or((self.layout.content_left_pt, self.layout.content_right_pt));
        let avail_w = (cur_r - cur_l).max(20.0);
        let avail_h = self.current_page_content_height_pt();
        let left_rel = pad.left.get(chain);
        let right_rel = pad.right.get(chain);
        let top_rel = pad.top.get(chain);
        let bottom_rel = pad.bottom.get(chain);
        let pad_left_pt =
            Self::resolve_length_pt(left_rel.abs, base_font_pt) + left_rel.rel.get() * avail_w;
        let pad_right_pt =
            Self::resolve_length_pt(right_rel.abs, base_font_pt) + right_rel.rel.get() * avail_w;
        let pad_top_pt =
            Self::resolve_length_pt(top_rel.abs, base_font_pt) + top_rel.rel.get() * avail_h;
        let pad_bottom_pt = Self::resolve_length_pt(bottom_rel.abs, base_font_pt)
            + bottom_rel.rel.get() * avail_h;

        // Narrow `active_group_bounds_pt` while extracting children so nested bounding-box
        // indentation and `1fr` table column sizing measure relative to the padded content box.
        let mut child_blocks = self.with_scope(|ctx| {
            if pad_left_pt.abs() > 0.1 || pad_right_pt.abs() > 0.1 {
                let nl = cur_l + pad_left_pt;
                let nr = (cur_r - pad_right_pt).max(nl + 20.0);
                ctx.scope.active_group_bounds_pt = Some((nl, nr));
                let cur_avail = ctx.current_available_width_pt();
                ctx.scope.active_avail_width_pt =
                    Some((cur_avail - pad_left_pt - pad_right_pt).max(20.0));
            }
            ctx.extract_blocks_from_nodes(children, list_level, inherited_align)
        });

        self.apply_padding_to_child_blocks(
            &mut child_blocks,
            pad_left_pt,
            pad_right_pt,
            pad_top_pt,
            pad_bottom_pt,
        );
        blocks.extend(child_blocks);
    }

    /// Propagate outer container padding (`#pad` or unstyled `#block(inset: ...)`) onto child blocks.
    pub(crate) fn apply_padding_to_child_blocks(
        &mut self,
        child_blocks: &mut [BlockNode],
        pad_left_pt: f64,
        pad_right_pt: f64,
        pad_top_pt: f64,
        pad_bottom_pt: f64,
    ) {
        if pad_left_pt.abs() <= 0.1
            && pad_right_pt.abs() <= 0.1
            && pad_top_pt.abs() <= 0.1
            && pad_bottom_pt.abs() <= 0.1
        {
            return;
        }
        let last_idx = child_blocks.len().saturating_sub(1);
        for (idx, b) in child_blocks.iter_mut().enumerate() {
            match b {
                BlockNode::Paragraph { style, .. } => {
                    if pad_left_pt.abs() > 0.1 {
                        style.left_indent_pt += pad_left_pt;
                    }
                    if pad_right_pt.abs() > 0.1 {
                        style.right_indent_pt += pad_right_pt;
                    }
                    if idx == 0 && pad_top_pt > 0.1 {
                        style.space_before_pt += pad_top_pt;
                    }
                    if idx == last_idx && pad_bottom_pt > 0.1 {
                        style.pad_bottom_pt += pad_bottom_pt;
                    }
                }
                BlockNode::List { id, indent_pt, .. } | BlockNode::Enum { id, indent_pt, .. } => {
                    if pad_left_pt > 0.1 {
                        *indent_pt += pad_left_pt;
                    }
                    if pad_right_pt.abs() > 0.1 {
                        if let Some(loc) = self.layout.origins.get(id).and_then(|o| o.typst_location) {
                            *self.layout.list_right_insets.entry(loc).or_default() += pad_right_pt;
                        }
                        Self::visit_flow_paragraphs(std::slice::from_mut(b), true, &mut |style, _| {
                            style.right_indent_pt += pad_right_pt;
                        });
                    }
                }
                BlockNode::Table(t) => {
                    if pad_left_pt.abs() > 0.1 {
                        t.left_indent_pt += pad_left_pt;
                    }
                }
                BlockNode::Container(c) => {
                    if pad_left_pt.abs() > 0.1 {
                        c.left_indent_pt += pad_left_pt;
                    }
                }
                BlockNode::ShapeBlock(sh) => {
                    let dy = if idx == 0 { pad_top_pt } else { 0.0 };
                    if pad_left_pt.abs() > 0.1 || dy > 0.1 {
                        sh.placed_offset_pt = match sh.placed_offset_pt {
                            Some((ox, oy)) => Some((ox + pad_left_pt, oy + dy)),
                            None => Some((pad_left_pt, dy)),
                        };
                    }
                }
                BlockNode::Heading {
                    align,
                    left_indent_pt,
                    ..
                }
                | BlockNode::HorizontalRule {
                    align,
                    left_indent_pt,
                    ..
                } => {
                    if *align == HAlignIr::Left && pad_left_pt.abs() > 0.1 {
                        *left_indent_pt += pad_left_pt;
                    }
                }
                _ => {}
            }
        }
    }

    pub(crate) fn extract_columns_container(
        &mut self,
        cols_elem: &Packed<ColumnsElem>,
        loc: Location,
        children: &[TreeNode],
        blocks: &mut Vec<BlockNode>,
        list_level: usize,
        inherited_align: HAlignIr,
    ) {
        let id = self.alloc_node_with_fragments(
            cols_elem.span(),
            Some(loc),
            Some(SemanticRoleIr::Columns),
            children,
        );
        let (count, gutter_pt, child_blocks) = self.with_parent_node(id, |ctx| {
            let chain = ctx.scoped_style_chain(Some(loc));
            let count = cols_elem.count.get(chain).get();
            let gutter_rel = cols_elem.gutter.get(chain);
            let base_font_pt = Self::resolve_length_pt(chain.get(TextElem::size).0, 11.0);
            let full_w = (ctx.layout.content_right_pt - ctx.layout.content_left_pt).max(100.0);
            let gutter_pt = (Self::resolve_length_pt(gutter_rel.abs, base_font_pt)
                + gutter_rel.rel.get() * full_w)
                .max(6.0);

            let prev_cols = ctx.layout.active_columns;
            if count > 1 {
                ctx.layout.active_columns = (count, gutter_pt);
            }
            let child_blocks = ctx.extract_blocks_from_nodes(children, list_level, inherited_align);
            ctx.layout.active_columns = prev_cols;
            (count, gutter_pt, child_blocks)
        });

        if count > 1 && self.layout.page_columns <= 1 {
            blocks.push(BlockNode::Columns {
                id,
                count,
                gutter_pt,
                body: child_blocks,
            });
        } else {
            blocks.extend(child_blocks);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn extract_stack_container(
        &mut self,
        stack: &Packed<StackElem>,
        loc: Location,
        pos: Point,
        children: &[TreeNode],
        blocks: &mut Vec<BlockNode>,
        list_level: usize,
        inherited_align: HAlignIr,
    ) {
        let chain = self.scoped_style_chain(Some(loc));
        let dir = stack.dir.get(chain);

        match dir {
            Dir::TTB => {
                let child_blocks =
                    self.extract_blocks_from_nodes(children, list_level, inherited_align);
                blocks.extend(child_blocks);
            }
            Dir::BTT => {
                // `dir: btt` lays out child `0` at the bottom and the final child at the top;
                // sort the stack's frame items top-to-bottom by laid-out Y so Word block flow
                // and inter-block gap measurement see true page order.
                if let [TreeNode::Group {
                    group,
                    pos: gpos,
                    children: gchildren,
                }] = children
                    && gchildren.len() > 1
                {
                    let mut sorted = gchildren.clone();
                    sorted.sort_by(|a, b| {
                        let (_, ay, _, _) = Self::estimate_nodes_bbox(std::slice::from_ref(a));
                        let (_, by, _, _) = Self::estimate_nodes_bbox(std::slice::from_ref(b));
                        ay.partial_cmp(&by).unwrap_or(std::cmp::Ordering::Equal)
                    });
                    let rewrapped = TreeNode::Group {
                        group: group.clone(),
                        pos: *gpos,
                        children: sorted,
                    };
                    let child_blocks = self.extract_blocks_from_nodes(
                        std::slice::from_ref(&rewrapped),
                        list_level,
                        inherited_align,
                    );
                    blocks.extend(child_blocks);
                } else {
                    let child_blocks =
                        self.extract_blocks_from_nodes(children, list_level, inherited_align);
                    blocks.extend(child_blocks);
                }
            }
            Dir::LTR | Dir::RTL => {
                let (stack_pos, raw_items, local_offset) = match children {
                    [TreeNode::Group {
                        pos: gpos,
                        children: gchildren,
                        ..
                    }] => (*gpos, gchildren.as_slice(), self.scope.group_origin_offset + *gpos),
                    _ => (pos, children, self.scope.group_origin_offset),
                };

                // Preserve single-paragraph inline horizontal stacks (e.g. `#stack(dir: ltr, spacing: 12pt, [Alpha], [Beta], [Gamma])`)
                // when all children are stray inline items in LTR order.
                let all_stray_inline = dir == Dir::LTR
                    && !raw_items.is_empty()
                    && raw_items
                        .iter()
                        .enumerate()
                        .all(|(i, _)| Self::is_stray_inline_node_at(raw_items, i, i > 0));
                if all_stray_inline {
                    let child_blocks =
                        self.extract_blocks_from_nodes(children, list_level, inherited_align);
                    blocks.extend(child_blocks);
                    return;
                }

                // Group visible items into horizontal stack slots, coalescing only adjacent
                // inline runs that belong to the same inline child (`gap_x < 2.0pt` without `HElem`).
                let mut slots: Vec<(f64, f64, Vec<TreeNode>)> = Vec::new();
                let mut saw_spacer = false;
                for item in raw_items {
                    if let TreeNode::Element { elem, .. } = item {
                        if Self::is_page_furniture_elem(elem) || elem.is::<HideElem>() {
                            continue;
                        }
                        if elem.is::<HElem>() {
                            saw_spacer = true;
                            continue;
                        }
                    }
                    let (ix, _, iw, ih) = Self::estimate_nodes_bbox(std::slice::from_ref(item));
                    if iw <= 0.0 && ih <= 0.0 {
                        continue;
                    }
                    let is_inline = Self::is_stray_inline_node(item);
                    if is_inline
                        && !saw_spacer
                        && let Some((last_x, last_w, last_nodes)) = slots.last_mut()
                        && last_nodes.iter().all(Self::is_stray_inline_node)
                    {
                        let prev_right = *last_x + *last_w;
                        if (ix - prev_right).abs() < 2.0 {
                            let new_min_x = last_x.min(ix);
                            let new_max_x = prev_right.max(ix + iw);
                            *last_x = new_min_x;
                            *last_w = (new_max_x - new_min_x).max(1.0);
                            last_nodes.push(item.clone());
                            continue;
                        }
                    }
                    saw_spacer = false;
                    slots.push((ix, iw.max(1.0), vec![item.clone()]));
                }

                if slots.len() <= 1 {
                    let child_blocks =
                        self.extract_blocks_from_nodes(children, list_level, inherited_align);
                    blocks.extend(child_blocks);
                    return;
                }

                // Sort slots left-to-right by laid-out `x` (automatically handling `Dir::RTL` too).
                slots.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));

                let stack_id = self.alloc_node_with_fragments(
                    stack.span(),
                    Some(loc),
                    Some(SemanticRoleIr::Grid),
                    children,
                );
                let extracted_slots = self.with_parent_node(stack_id, |ctx| {
                    let mut out: Vec<(f64, f64, f64, Vec<BlockNode>)> =
                        Vec::with_capacity(slots.len());
                    for (sx, sw, snodes) in &slots {
                        let cell_blocks = ctx.with_scope(|ctx| {
                            ctx.scope.group_origin_offset = local_offset;
                            ctx.scope.active_group_bounds_pt = Some((*sx, *sx + sw.max(20.0)));
                            ctx.scope.active_avail_width_pt = Some(sw.max(20.0));
                            ctx.scope.container_inset_pt = 0.0;
                            ctx.extract_blocks_from_nodes(snodes, list_level, HAlignIr::Left)
                        });
                        if cell_blocks.is_empty() {
                            continue;
                        }
                        let stroke_pad_pt = match cell_blocks.as_slice() {
                            [BlockNode::ShapeBlock(sh)] => sh
                                .stroke
                                .as_ref()
                                .or(sh.borders.top.as_ref())
                                .map_or(0.0, |s| s.thickness_pt.max(0.5)),
                            _ => 0.0,
                        };
                        let eff_w = match cell_blocks.as_slice() {
                            [BlockNode::ShapeBlock(sh)] => sh.width_pt.max(*sw),
                            _ => *sw,
                        };
                        out.push((*sx, eff_w, stroke_pad_pt, cell_blocks));
                    }
                    out
                });

                if extracted_slots.len() <= 1 {
                    for (_, _, _, mut cb) in extracted_slots {
                        blocks.append(&mut cb);
                    }
                    return;
                }

                let n = extracted_slots.len();
                let mut cols = Vec::with_capacity(n);
                let mut cells = Vec::with_capacity(n);

                for idx in 0..n {
                    let (sx, sw, s_pad, ref cb) = extracted_slots[idx];
                    // Leading offset is carried by `tblInd` (`left_indent_pt`), never by the first
                    // cell's `tcMar.left` (`sx` is an absolute page coordinate).
                    let pad_left_pt = 0.0;
                    let pad_right_pt = if idx + 1 < n {
                        let (next_x, _, next_s_pad, _) = extracted_slots[idx + 1];
                        let raw_gap_pt = (next_x - (sx + sw)).max(0.0);
                        (raw_gap_pt - s_pad - next_s_pad).max(0.0)
                    } else {
                        0.0
                    };
                    let col_w_pt = sw + 2.0 * s_pad + pad_left_pt + pad_right_pt;
                    cols.push(ir::TableColTrackIr::Fixed {
                        width_pt: col_w_pt.max(8.0),
                    });
                    cells.push(TableCellIr {
                        x: idx,
                        y: 0,
                        colspan: 1,
                        rowspan: 1,
                        fill: None,
                        borders: BordersIr::default(),
                        inset: SidesPtIr {
                            top: 0.0,
                            bottom: 0.0,
                            left: pad_left_pt,
                            right: pad_right_pt,
                        },
                        halign: HAlignIr::Left,
                        valign: VAlignIr::Top,
                        is_header_cell: false,
                        blocks: cb.clone(),
                    });
                }

                let left_bound = self
                    .scope
                    .active_group_bounds_pt
                    .map(|(l, _)| l)
                    .unwrap_or(self.layout.content_left_pt);
                // Inline DrawingML shapes reserve `<wp:effectExtent l=stroke>` before the shape box,
                // so pull the table left by the first slot's stroke pad to keep the shape edge at
                // Typst's exact `x`.
                let first_stroke_pad_pt = extracted_slots.first().map_or(0.0, |s| s.2);
                let untagged_off = Self::detect_untagged_pad_offset_pt(stack_pos.x.to_pt(), left_bound);
                let left_indent_pt = if self.scope.container_inset_pt <= 0.1
                    && list_level == 0
                    && inherited_align == HAlignIr::Left
                    && untagged_off != 0.0
                {
                    untagged_off - first_stroke_pad_pt
                } else if list_level > 0 && inherited_align == HAlignIr::Left {
                    15.0 * list_level as f64 - first_stroke_pad_pt
                } else if inherited_align == HAlignIr::Left {
                    -first_stroke_pad_pt
                } else {
                    0.0
                };

                let tbl_align = match inherited_align {
                    HAlignIr::Center => HAlignIr::Center,
                    HAlignIr::Right => HAlignIr::Right,
                    _ => HAlignIr::Left,
                };

                self.report.tables_count += 1;
                blocks.push(BlockNode::Table(TableIr {
                    id: stack_id,
                    kind: TableKindIr::LayoutGrid,
                    cols,
                    row_heights_pt: vec![0.0],
                    header_rows: 0,
                    footer_rows: 0,
                    rows: vec![TableRowIr {
                        height_pt: None,
                        is_header: false,
                        is_footer: false,
                        cells,
                    }],
                    align: tbl_align,
                    left_indent_pt,
                    summary: None,
                }));
            }
        }
    }

    pub(crate) fn is_zero_flow_placed_carrier(block: &BlockNode) -> bool {
        let BlockNode::Paragraph { content, .. } = block else {
            return false;
        };
        !content.is_empty()
            && content.iter().all(|inl| match inl {
                InlineNode::ImageInline(img) => img.placed_page_relative,
                InlineNode::ShapeInline(sh) => sh.placed_page_relative,
                _ => false,
            })
    }

    pub(crate) fn extract_v_elem_pagebreak(
        &mut self,
        v: &Packed<VElem>,
        loc: Location,
        pos: Point,
        blocks: &mut Vec<BlockNode>,
    ) {
        let chain = self.scoped_style_chain(Some(loc));
        if !v.weak.get(chain)
            && let Spacing::Rel(rel) = v.amount
        {
            let base_em = Self::resolve_length_pt(chain.get(TextElem::size).0, 11.0);
            let page_content_h = self.current_page_content_height_pt();
            let h_pt =
                Self::resolve_length_pt(rel.abs, base_em) + rel.rel.get() * page_content_h;
            let (_, local_y, _) =
                crate::frame_tree::decode_page_and_local_y(pos.y.to_pt(), pos.x.to_pt());
            let page_bottom_y = self.layout.content_bottom_pt.max(72.0);
            let triggers_pagebreak = self.scope.active_region_height_pt.is_none()
                && self.scope.active_group_bounds_pt.is_none()
                && (rel.rel.get() >= 0.95
                    || (h_pt >= 72.0 && local_y + h_pt >= page_bottom_y - 2.0))
                && !blocks.is_empty()
                && !matches!(blocks.last(), Some(BlockNode::PageBreak));
            if triggers_pagebreak {
                blocks.push(BlockNode::PageBreak);
            } else if self.scope.active_region_height_pt.is_none()
                && self.scope.active_group_bounds_pt.is_none()
                && (blocks.is_empty()
                    || matches!(blocks.last(), Some(BlockNode::PageBreak))
                    || blocks.last().is_some_and(Self::is_zero_flow_placed_carrier))
                && (2.0..page_content_h * 0.85).contains(&h_pt)
            {
                // Preserve non-weak `#v(H)` at the start of a section or page (where there is no
                // preceding block's `space_after_pt` to expand) using an exact-height spacer paragraph.
                blocks.push(BlockNode::Paragraph {
                    id: NodeId::UNSET,
                    content: Vec::new(),
                    style: ParagraphStyleIr {
                        line_spacing_pt: Some(h_pt),
                        space_before_pt: 0.0,
                        space_after_pt: 0.0,
                        resolved_font_size_pt: None,
                        ..Default::default()
                    },
                    bookmark: None,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use compiler::{TypstWorld, compile_world};
    use ir::BlockNode;

    use crate::extract_document_ir;

    #[test]
    fn leading_non_weak_v_at_top_of_page_emits_exact_spacer_while_weak_v_collapses() {
        let src = r#"
#set page(paper: "a4", margin: 72pt)
#v(23pt)
First Heading

#pagebreak()
#v(23pt, weak: true)
Second Heading

#set page(margin: 80pt)
#v(23pt)
Section Two Heading
"#;
        let world = TypstWorld::from_str(src, None);
        let compiled = compile_world(&world).expect("compile");
        let doc = extract_document_ir(&compiled, &world);
        assert!(doc.blocks.len() >= 3, "expected leading spacer + paragraphs: {:?}", doc.blocks);
        match &doc.blocks[0] {
            BlockNode::Paragraph { content, style, .. } => {
                assert!(content.is_empty());
                assert!(style.resolved_font_size_pt.is_none());
                assert_eq!(style.line_spacing_pt, Some(23.0));
            }
            other => panic!("expected exact 23pt spacer paragraph, got {other:?}"),
        }
        // After PageBreak, weak `#v(23pt, weak: true)` must collapse cleanly without emitting a spacer.
        let pb_idx = doc
            .blocks
            .iter()
            .position(|b| matches!(b, BlockNode::PageBreak))
            .expect("expected PageBreak");
        match &doc.blocks[pb_idx + 1] {
            BlockNode::Paragraph { content, .. } => {
                assert!(!content.is_empty(), "weak v after pagebreak must not emit empty spacer");
            }
            other => panic!("expected text paragraph after PageBreak, got {other:?}"),
        }
        assert!(!doc.sections.is_empty(), "expected second section after #set page");
        match &doc.sections[0].blocks[0] {
            BlockNode::Paragraph { content, style, .. } => {
                assert!(content.is_empty());
                assert!(style.resolved_font_size_pt.is_none());
                assert_eq!(style.line_spacing_pt, Some(23.0));
            }
            other => panic!("expected exact 23pt spacer at start of second section, got {other:?}"),
        }
    }

    #[test]
    fn pagebreak_before_context_preserves_leading_v_and_explicit_edge_toc_step() {
        let src = r#"
#set page(paper: "a4", margin: 65.2pt)
摘要正文

#pagebreak()
#context {
  v(62.77pt)
  align(center, text(size: 14pt, top-edge: 20.35pt, bottom-edge: -7.0pt)[目#h(21pt)录])
  v(35.16pt)
  block(width: 100%, inset: (left: 6.83pt, right: -16.23pt), above: 0pt, below: 0pt, breakable: false, {
    set text(size: 12pt, top-edge: 14pt, bottom-edge: -4pt)
    set par(first-line-indent: 0pt, spacing: 0pt, leading: 0pt, justify: false)
    link(here(), [1#h(12pt)引言#h(4pt)#box(width: 1fr, repeat[.])#h(4pt)1])
  })
}
"#;
        let world = TypstWorld::from_str(src, None);
        let compiled = compile_world(&world).expect("compile");
        let doc = extract_document_ir(&compiled, &world);

        let pb_idx = doc
            .blocks
            .iter()
            .position(|b| matches!(b, BlockNode::PageBreak))
            .expect("expected PageBreak before context TOC");
        match &doc.blocks[pb_idx + 1] {
            BlockNode::Paragraph { content, style, .. } => {
                assert!(content.is_empty(), "expected empty spacer after pagebreak");
                assert!(style.resolved_font_size_pt.is_none());
                let h = style.line_spacing_pt.expect("expected 62.77pt spacer height");
                assert!(
                    (h - 62.77).abs() < 0.1,
                    "expected 62.77pt leading v spacer inside context, got {h}"
                );
            }
            other => panic!("expected 62.77pt leading spacer after pagebreak, got {other:?}"),
        }

        // The TOC entry inside `block { set text(top-edge: 14pt, bottom-edge: -4pt); link(...) }`
        // must carry `explicit_top_edge_pt == Some(14.0)` and `uniform_baseline_step_pt == Some(18.0)`.
        let toc_para = doc.blocks[pb_idx + 2..]
            .iter()
            .find_map(|b| match b {
                BlockNode::Paragraph { id, style, .. }
                    if (style.left_indent_pt - 6.83).abs() < 0.2 =>
                {
                    Some((*id, style))
                }
                _ => None,
            })
            .expect("expected TOC entry paragraph");
        assert!(
            toc_para
                .1
                .explicit_top_edge_pt
                .is_some_and(|v| (v - 14.0).abs() < 0.1),
            "expected explicit_top_edge_pt=14.0 on TOC entry, got {:?}",
            toc_para.1.explicit_top_edge_pt
        );
        let step_pt = doc
            .layout(toc_para.0)
            .and_then(|l| l.paragraph_lines.as_ref())
            .and_then(|pl| pl.uniform_baseline_step_pt)
            .expect("expected uniform_baseline_step_pt on TOC entry");
        assert!(
            (step_pt - 18.0).abs() < 0.1,
            "expected 18.0pt baseline step on TOC entry, got {step_pt}"
        );
    }
}

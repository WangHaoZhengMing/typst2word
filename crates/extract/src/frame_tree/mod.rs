//! Frame tree construction: merges the introspection tag stream (`Tag::Start` /
//! `Tag::End`) with laid-out `FrameItem`s into a `TreeNode` tree.

pub(crate) mod queries;

use std::collections::HashSet;

use typst::foundations::{Content, StyleChain, StyledElem};
use typst::introspection::{Location, Tag};
use typst::layout::{Frame, FrameItem, GroupItem, Inherit, Point, Size};
use typst::model::{Destination, DirectLinkElem, EmphElem, LinkElem, LinkMarker, StrongElem};
use typst::model::{EnumElem, ListElem};
use typst::pdf::{PdfMarkerTag, PdfMarkerTagKind};
use typst::syntax::Span;
use typst::text::{
    HighlightElem, OverlineElem, SmallcapsElem, StrikeElem, SubElem, SuperElem, TextElem, TextItem,
    UnderlineElem,
};
use typst::visualize::{Image, Shape};

use compiler::RealizedSemanticStore;
use crate::ExtractorContext;

/// Virtual vertical stride (`10000.0 pt`) separating consecutive pages in the unified
/// multi-page `TreeNode` coordinate space.
pub(crate) const PAGE_Y_STRIDE_PT: f64 = 10000.0;

#[inline]
pub(crate) fn encode_page_y_offset(page_idx: usize) -> typst::layout::Abs {
    typst::layout::Abs::pt(page_idx as f64 * PAGE_Y_STRIDE_PT)
}

#[inline]
pub(crate) fn decode_page_and_local_y(raw_y_pt: f64, x_pt: f64) -> (usize, f64, f64) {
    let clamped_y = raw_y_pt.max(0.0);
    let page_idx = (clamped_y / PAGE_Y_STRIDE_PT).floor() as usize;
    let local_y = clamped_y - page_idx as f64 * PAGE_Y_STRIDE_PT;
    (page_idx, local_y, x_pt)
}

/// Tree representation unifying `Tag::Start` / `Tag::End` semantic nodes with
/// laid-out `FrameItem` visual nodes.
#[derive(Debug, Clone)]
pub(crate) enum TreeNode {
    Element {
        elem: Content,
        loc: Location,
        pos: Point,
        children: Vec<TreeNode>,
    },
    Group {
        group: GroupItem,
        pos: Point,
        children: Vec<TreeNode>,
    },
    Text {
        text: TextItem,
        pos: Point,
        tracking_pt: Option<f64>,
        baseline_shift_pt: Option<f64>,
    },
    Shape {
        shape: Shape,
        span: Span,
        pos: Point,
    },
    Image {
        image: Image,
        size: Size,
        span: Span,
        pos: Point,
    },
    Link {
        dest: Destination,
        #[allow(dead_code)]
        size: Size,
        #[allow(dead_code)]
        pos: Point,
    },
}

#[derive(Debug, Clone)]
pub(crate) struct OpenElement {
    pub(crate) elem: Content,
    pub(crate) loc: Location,
    pub(crate) pos: Point,
    pub(crate) children: Vec<TreeNode>,
}

#[derive(Debug, Clone)]
pub(crate) struct PendingSplitGroup {
    pub(crate) group: GroupItem,
    pub(crate) pos: Point,
    pub(crate) children: Vec<TreeNode>,
    pub(crate) stack: Vec<OpenElement>,
    pub(crate) cum_y: typst::layout::Abs,
}

fn is_reopenable_inline_tag(elem: &Content) -> bool {
    elem.is::<StrongElem>()
        || elem.is::<EmphElem>()
        || elem.is::<UnderlineElem>()
        || elem.is::<StrikeElem>()
        || elem.is::<OverlineElem>()
        || elem.is::<HighlightElem>()
        || elem.is::<SmallcapsElem>()
        || elem.is::<SubElem>()
        || elem.is::<SuperElem>()
        || elem.is::<LinkMarker>()
        || elem.is::<LinkElem>()
        || elem.is::<DirectLinkElem>()
}

impl<'a> ExtractorContext<'a> {
    /// Pre-scan a frame to collect `GroupItem`s that have `group.parent.is_some()`,
    /// recursing into nested frames even inside parented groups so nested footnotes
    /// or sub-cells inside floats/tables are never dropped.
    pub(crate) fn collect_detached_parent_groups(
        &mut self,
        page_idx: usize,
        frame: &Frame,
        offset: Point,
    ) {
        for (pos, item) in frame.items() {
            let abs_pos = offset + *pos;
            if let FrameItem::Group(group) = item {
                if let Some(parent) = group.parent {
                    match parent.inherit {
                        Inherit::No => {
                            let top_y = self
                                .anchors
                                .footnote_top_y_by_page
                                .entry(page_idx)
                                .or_insert(f64::INFINITY);
                            *top_y = top_y.min(abs_pos.y.to_pt());
                            self.anchors
                                .footnote_raw_groups
                                .entry(parent.location)
                                .or_default()
                                .push((abs_pos, group.clone()));
                        }
                        Inherit::Yes => {
                            self.anchors
                                .logical_child_groups
                                .entry(parent.location)
                                .or_default()
                                .push((abs_pos, group.clone()));
                        }
                    }
                }
                self.collect_detached_parent_groups(page_idx, &group.frame, abs_pos);
            }
        }
    }

    /// Build a hierarchical `Vec<TreeNode>` from `frame` for single-page setup/metadata preview
    /// without consuming `logical_child_groups`, mutating `pending_split_group`, or emitting
    /// duplicate font-fallback warnings.
    pub(crate) fn build_page_preview_tree(&mut self, frame: &Frame) -> Vec<TreeNode> {
        let saved_style = self.anchors.active_text_style;
        let saved_fonts = self.fonts.active_configured_fonts.clone();
        let mut root_nodes: Vec<TreeNode> = Vec::new();
        let mut stack: Vec<OpenElement> = Vec::new();
        let mut visited_detached: HashSet<Location> = HashSet::new();
        self.append_frame_items_to_tree_inner(
            frame,
            Point::zero(),
            &mut root_nodes,
            &mut stack,
            Some(&mut visited_detached),
        );
        self.flush_open_stack_inner(&mut root_nodes, &mut stack, Some(&mut visited_detached));
        self.anchors.active_text_style = saved_style;
        self.fonts.active_configured_fonts = saved_fonts;
        root_nodes
    }

    /// Build a hierarchical `Vec<TreeNode>` from `frame`, flattening soft untransformed
    /// line frames while keeping hard/transformed groups and pairing `Tag::Start` / `Tag::End`.
    pub(crate) fn build_frame_tree(&mut self, frame: &Frame, base_offset: Point) -> Vec<TreeNode> {
        let saved_style = self.anchors.active_text_style;
        let saved_fonts = self.fonts.active_configured_fonts.clone();
        let mut root_nodes: Vec<TreeNode> = Vec::new();
        let mut stack: Vec<OpenElement> = Vec::new();
        self.append_frame_items_to_tree(frame, base_offset, &mut root_nodes, &mut stack);
        self.flush_open_stack(&mut root_nodes, &mut stack);
        self.anchors.active_text_style = saved_style;
        self.fonts.active_configured_fonts = saved_fonts;
        root_nodes
    }

    /// Build a continuous `Vec<TreeNode>` across `page_range`, preserving open tags
    /// (`EnumElem`, `ListElem`, `ParElem`, `BlockElem`, etc.) across natural page wraps.
    /// Explicit user `#pagebreak()`s are carried directly as `PagebreakElem` tags from
    /// `compiler::realize_document_pairs` rather than string-matching page text.
    pub(crate) fn build_document_frame_tree_for_pages(
        &mut self,
        page_indices: &[usize],
    ) -> Vec<TreeNode> {
        let saved_style = self.anchors.active_text_style;
        let saved_fonts = self.fonts.active_configured_fonts.clone();
        self.anchors.active_text_style = (None, None);
        let mut root_nodes: Vec<TreeNode> = Vec::new();
        let mut stack: Vec<OpenElement> = Vec::new();
        let pages = self.compiled.document.pages();

        for &page_idx in page_indices {
            let Some(page) = pages.get(page_idx) else {
                continue;
            };
            let x_shift_pt = if self.layout.mirror_margins && page_idx % 2 == 1 {
                let right_margin_pt =
                    (self.layout.page_width_pt - self.layout.content_right_pt).max(0.0);
                self.layout.content_left_pt - right_margin_pt
            } else {
                0.0
            };
            let base_offset = Point::new(
                typst::layout::Abs::pt(x_shift_pt),
                encode_page_y_offset(page_idx),
            );
            self.append_frame_items_to_tree(&page.frame, base_offset, &mut root_nodes, &mut stack);
        }

        self.flush_open_stack(&mut root_nodes, &mut stack);
        self.anchors.active_text_style = saved_style;
        self.fonts.active_configured_fonts = saved_fonts;
        root_nodes
    }

    pub(crate) fn append_frame_items_to_tree(
        &mut self,
        frame: &Frame,
        base_offset: Point,
        root_nodes: &mut Vec<TreeNode>,
        stack: &mut Vec<OpenElement>,
    ) {
        self.append_frame_items_to_tree_inner(frame, base_offset, root_nodes, stack, None);
    }

    fn append_frame_items_to_tree_inner(
        &mut self,
        frame: &Frame,
        base_offset: Point,
        root_nodes: &mut Vec<TreeNode>,
        stack: &mut Vec<OpenElement>,
        mut preview_visited: Option<&mut HashSet<Location>>,
    ) {
        let is_preview = preview_visited.is_some();
        let mut flat_items: Vec<(Point, FrameItem)> = Vec::new();
        Self::flatten_soft_groups(frame, base_offset, &mut flat_items);
        let mut ignored_internal_locs: HashSet<Location> = HashSet::new();

        for (pos, item) in flat_items {
            match item {
                FrameItem::Tag(Tag::Start(elem, _flags)) => {
                    // Consume internal style-scope and compiler-telemetry tags without emitting
                    // `TreeNode::Element`s.
                    if elem
                        .label()
                        .is_some_and(|l| {
                            let name = l.resolve();
                            RealizedSemanticStore::is_internal_style_label(name.as_str())
                                || RealizedSemanticStore::is_internal_telemetry_label(name.as_str())
                        })
                    {
                        if let Some(loc) = elem.location() {
                            ignored_internal_locs.insert(loc);
                        }
                        if let Some(styled) = elem.to_packed::<StyledElem>() {
                            let chain = StyleChain::new(&styled.styles);
                            let raw_tr = chain.resolve(TextElem::tracking).to_pt();
                            let raw_bl = -chain.resolve(TextElem::baseline).to_pt();
                            self.anchors.active_text_style = (
                                (raw_tr.abs() > 1e-4).then_some(raw_tr),
                                (raw_bl.abs() > 1e-4).then_some(raw_bl),
                            );
                            self.fonts.active_configured_fonts = chain
                                .get_ref(TextElem::font)
                                .into_iter()
                                .map(|f| f.as_str().to_string())
                                .collect();
                        }
                        continue;
                    }

                    let loc = elem
                        .location()
                        .unwrap_or_else(|| Location::new(typst_utils::hash128(&elem)));
                    // A hard group starts a fresh local stack. Reopen the original
                    // semantic list around its continuation, not around page art.
                    if !is_preview
                        && !self.anchors.split_lists.is_empty()
                        && elem.to_packed::<PdfMarkerTag>().is_some_and(|m| {
                            matches!(m.kind, PdfMarkerTagKind::ListItemLabel)
                        })
                        && !stack.iter().any(|open| {
                            open.elem.is::<EnumElem>() || open.elem.is::<ListElem>()
                        })
                        && let Some((loc, elem)) = self.anchors.split_lists.pop()
                    {
                        stack.push(OpenElement { elem, loc, pos, children: Vec::new() });
                    }
                    stack.push(OpenElement {
                        elem,
                        loc,
                        pos,
                        children: Vec::new(),
                    });
                }
                FrameItem::Tag(Tag::End(loc, _key, _flags)) => {
                    if ignored_internal_locs.remove(&loc) {
                        continue;
                    }
                    if !is_preview && !self.anchors.split_lists.is_empty() {
                        self.anchors.split_lists.retain(|(id, _)| *id != loc);
                    }
                    if let Some(match_idx) = stack.iter().rposition(|open| open.loc == loc) {
                        if !is_preview
                            && self.anchors.group_tree_depth == 0
                            && !stack
                                .iter()
                                .any(|open| Self::is_page_furniture_elem(&open.elem))
                        {
                            self.flush_pending_split_group(root_nodes, stack);
                        }

                        // Preserve overlapping inner inline tags that were opened inside `match_idx`
                        // and have not yet reached their own `Tag::End`.
                        let mut reopen_inlines: Vec<(Content, Location)> = Vec::new();
                        for inner in &stack[match_idx + 1..] {
                            if is_reopenable_inline_tag(&inner.elem) {
                                reopen_inlines.push((inner.elem.clone(), inner.loc));
                            }
                        }

                        while stack.len() > match_idx {
                            let mut closed = stack.pop().unwrap();
                            self.attach_detached_child_groups(
                                &mut closed,
                                preview_visited.as_deref_mut(),
                            );
                            let is_furniture = Self::is_page_furniture_elem(&closed.elem);
                            let node = TreeNode::Element {
                                elem: closed.elem,
                                loc: closed.loc,
                                pos: closed.pos,
                                children: closed.children,
                            };
                            if is_furniture
                                && !stack
                                    .iter()
                                    .any(|open| Self::is_page_furniture_elem(&open.elem))
                            {
                                root_nodes.push(node);
                            } else {
                                Self::push_node(root_nodes, stack, node);
                            }
                        }

                        for (re_elem, re_loc) in reopen_inlines {
                            stack.push(OpenElement {
                                elem: re_elem,
                                loc: re_loc,
                                pos,
                                children: Vec::new(),
                            });
                        }
                    } else if !is_preview
                        && let Some(elem) = self.anchors.split_paragraphs.remove(&loc)
                    {
                        // The previous hard frame ended mid-paragraph. Reattach only
                        // the inline runs preceding its matching end tag, leaving
                        // repeated border artwork and following blocks alone.
                        let nodes = stack
                            .last_mut()
                            .map_or(&mut *root_nodes, |s| &mut s.children);
                        let start = nodes
                            .iter()
                            .rposition(|n| !Self::is_stray_inline_node(n))
                            .map_or(0, |i| i + 1);
                        if start < nodes.len() {
                            let children = nodes.split_off(start);
                            nodes.push(TreeNode::Element {
                                elem,
                                loc,
                                pos,
                                children,
                            });
                        }
                    }
                }
                FrameItem::Group(group) => {
                    if group.parent.is_some() {
                        continue;
                    }
                    let in_furniture = stack
                        .iter()
                        .any(|open| Self::is_page_furniture_elem(&open.elem));
                    let has_root_shape = group
                        .frame
                        .items()
                        .any(|(_, it)| matches!(it, FrameItem::Shape(..)));
                    let can_split_merge = !is_preview
                        && self.anchors.group_tree_depth == 0
                        && !in_furniture
                        && stack.is_empty()
                        && ((self.anchors.pending_split_group.is_some()
                            && group.frame.size().x.to_pt() > 100.0)
                            || (!has_root_shape && group.frame.size().x.to_pt() > 350.0));
                    let saved_text_style = self.anchors.active_text_style;
                    let saved_fonts = self.fonts.active_configured_fonts.clone();
                    if can_split_merge {
                        if let Some(mut pending) = self.anchors.pending_split_group.take() {
                            let offset = Point::new(typst::layout::Abs::zero(), pending.cum_y);
                            self.anchors.group_tree_depth += 1;
                            self.append_frame_items_to_tree(
                                &group.frame,
                                offset,
                                &mut pending.children,
                                &mut pending.stack,
                            );
                            self.anchors.group_tree_depth -= 1;
                            pending.cum_y += group.frame.size().y;
                            if pending.stack.is_empty() {
                                let node = TreeNode::Group {
                                    group: pending.group,
                                    pos: pending.pos,
                                    children: pending.children,
                                };
                                Self::push_node(root_nodes, stack, node);
                            } else {
                                self.anchors.pending_split_group = Some(pending);
                            }
                        } else {
                            let mut g_children: Vec<TreeNode> = Vec::new();
                            let mut g_stack: Vec<OpenElement> = Vec::new();
                            self.anchors.group_tree_depth += 1;
                            self.append_frame_items_to_tree(
                                &group.frame,
                                Point::zero(),
                                &mut g_children,
                                &mut g_stack,
                            );
                            self.anchors.group_tree_depth -= 1;
                            if g_stack.is_empty() {
                                let node = TreeNode::Group {
                                    group,
                                    pos,
                                    children: g_children,
                                };
                                Self::push_node(root_nodes, stack, node);
                            } else {
                                let cum_y = group.frame.size().y;
                                self.anchors.pending_split_group = Some(PendingSplitGroup {
                                    group,
                                    pos,
                                    children: g_children,
                                    stack: g_stack,
                                    cum_y,
                                });
                            }
                        }
                    } else {
                        if !is_preview && self.anchors.group_tree_depth == 0 && !in_furniture {
                            self.flush_pending_split_group(root_nodes, stack);
                        }
                        self.anchors.group_tree_depth += 1;
                        let children = if let Some(visited) = preview_visited.as_deref_mut() {
                            let mut g_children = Vec::new();
                            let mut g_stack = Vec::new();
                            self.append_frame_items_to_tree_inner(
                                &group.frame,
                                Point::zero(),
                                &mut g_children,
                                &mut g_stack,
                                Some(visited),
                            );
                            self.flush_open_stack_inner(&mut g_children, &mut g_stack, Some(visited));
                            g_children
                        } else {
                            self.build_frame_tree(&group.frame, Point::zero())
                        };
                        self.anchors.group_tree_depth -= 1;
                        let node = TreeNode::Group {
                            group,
                            pos,
                            children,
                        };
                        Self::push_node(root_nodes, stack, node);
                    }
                    self.anchors.active_text_style = saved_text_style;
                    self.fonts.active_configured_fonts = saved_fonts;
                }
                FrameItem::Text(text) => {
                    if !is_preview {
                        self.record_text_font_fallback(&text, stack);
                    }
                    let (tracking_pt, baseline_shift_pt) = self.anchors.active_text_style;
                    Self::push_node(
                        root_nodes,
                        stack,
                        TreeNode::Text {
                            text,
                            pos,
                            tracking_pt,
                            baseline_shift_pt,
                        },
                    );
                }
                FrameItem::Shape(shape, span) => {
                    Self::push_node(root_nodes, stack, TreeNode::Shape { shape, span, pos });
                }
                FrameItem::Image(image, size, span) => {
                    Self::push_node(
                        root_nodes,
                        stack,
                        TreeNode::Image {
                            image,
                            size,
                            span,
                            pos,
                        },
                    );
                }
                FrameItem::Link(dest, size) => {
                    Self::push_node(root_nodes, stack, TreeNode::Link { dest, size, pos });
                }
            }
        }
    }

    fn attach_detached_child_groups(
        &mut self,
        closed: &mut OpenElement,
        mut preview_visited: Option<&mut HashSet<Location>>,
    ) {
        let detached = match preview_visited.as_deref_mut() {
            Some(visited) => {
                if !visited.insert(closed.loc) {
                    return;
                }
                self.anchors.logical_child_groups.get(&closed.loc).cloned()
            }
            None => self.anchors.logical_child_groups.remove(&closed.loc),
        };
        if let Some(detached) = detached {
            let saved_style = self.anchors.active_text_style;
            let saved_fonts = self.fonts.active_configured_fonts.clone();
            let mut det_stack: Vec<OpenElement> = Vec::new();
            self.anchors.group_tree_depth += 1;
            for (gpos, grp) in detached {
                self.append_frame_items_to_tree_inner(
                    &grp.frame,
                    gpos,
                    &mut closed.children,
                    &mut det_stack,
                    preview_visited.as_deref_mut(),
                );
            }
            self.flush_open_stack_inner(
                &mut closed.children,
                &mut det_stack,
                preview_visited,
            );
            self.anchors.group_tree_depth -= 1;
            self.anchors.active_text_style = saved_style;
            self.fonts.active_configured_fonts = saved_fonts;
        }
    }

    pub(crate) fn flush_pending_split_group(
        &mut self,
        root_nodes: &mut Vec<TreeNode>,
        stack: &mut Vec<OpenElement>,
    ) {
        if let Some(mut pending) = self.anchors.pending_split_group.take() {
            self.anchors.group_tree_depth += 1;
            self.flush_open_stack(&mut pending.children, &mut pending.stack);
            self.anchors.group_tree_depth -= 1;
            let node = TreeNode::Group {
                group: pending.group,
                pos: pending.pos,
                children: pending.children,
            };
            Self::push_node(root_nodes, stack, node);
        }
    }

    pub(crate) fn flush_open_stack(
        &mut self,
        root_nodes: &mut Vec<TreeNode>,
        stack: &mut Vec<OpenElement>,
    ) {
        self.flush_open_stack_inner(root_nodes, stack, None);
    }

    fn flush_open_stack_inner(
        &mut self,
        root_nodes: &mut Vec<TreeNode>,
        stack: &mut Vec<OpenElement>,
        mut preview_visited: Option<&mut HashSet<Location>>,
    ) {
        if preview_visited.is_none() && self.anchors.group_tree_depth == 0 {
            self.flush_pending_split_group(root_nodes, stack);
        }
        if preview_visited.is_none() && self.anchors.group_tree_depth > 0 {
            for open in stack.iter() {
                if open.elem.is::<EnumElem>() || open.elem.is::<ListElem>() {
                    self.anchors.split_lists.push((open.loc, open.elem.clone()));
                }
            }
        }
        while let Some(mut closed) = stack.pop() {
            if preview_visited.is_none()
                && self.anchors.group_tree_depth > 0
                && closed.elem.is::<typst::model::ParElem>()
            {
                self.anchors
                    .split_paragraphs
                    .insert(closed.loc, closed.elem.clone());
            }
            self.attach_detached_child_groups(&mut closed, preview_visited.as_deref_mut());
            let node = TreeNode::Element {
                elem: closed.elem,
                loc: closed.loc,
                pos: closed.pos,
                children: closed.children,
            };
            Self::push_node(root_nodes, stack, node);
        }
    }
}

//! Extractor traversal context and grouped internal state stores.

use std::collections::{BTreeMap, HashMap, HashSet};

use typst::foundations::{StyleChain, Styles};
use typst::introspection::Location;
use typst::layout::{GroupItem, Length, Point};
use typst::syntax::Span;
use typst::WorldExt;

use compiler::compile::CompiledTypstDocument;
use compiler::ExportWorld;
use ir::{
    BlockLayoutSpanIr, BlockNode, ConversionReport, LayoutFragmentIr, NodeId, NodeOrigin,
    NodeReferenceLayout, SemanticRoleIr,
};

use crate::fonts::FontState;
use crate::frame_tree;

/// Scoped geometric and style-realization cursor updated while descending into nested frames,
/// containers, cells, and furniture regions. Mutate inside [`ExtractorContext::with_scope`] so
/// child scopes are atomically restored on exit (including early returns).
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct TraversalScope {
    /// Nearest enclosing realized `Location` for scoped `StyleChain` lookups.
    pub(crate) active_scope_loc: Option<Location>,
    /// Accumulated horizontal inset (in pt) when inside bordered/padded container blocks.
    pub(crate) container_inset_pt: f64,
    /// Horizontal bounds `(left_pt, right_pt)` of the currently active local `Group` or cell frame.
    pub(crate) active_group_bounds_pt: Option<(f64, f64)>,
    /// Usable inner horizontal width (in pt) available to child blocks inside the current cell/container.
    pub(crate) active_avail_width_pt: Option<f64>,
    /// Active vertical container height override (`pt`), set while extracting header/footer furniture
    /// so `#block(height: 100%)` resolves against the header/footer margin rather than body height.
    pub(crate) active_region_height_pt: Option<f64>,
    /// Accumulated page-global origin offset (`Point`) when descending into unwrapped `TreeNode::Group`
    /// children, used strictly for `reference_layout` page fragments, line baselines, and flow spans.
    pub(crate) group_origin_offset: Point,
}

/// Page geometry, column layout, node ID allocation, and provenance/layout stores.
pub(crate) struct LayoutStore {
    /// Monotonic counter for allocating `NodeId`s (`1..`).
    pub(crate) next_node_id: u32,
    /// Semantic provenance table (`NodeId -> NodeOrigin`).
    pub(crate) origins: BTreeMap<NodeId, NodeOrigin>,
    /// Flattened padding wrappers can end before the last frame of a list.
    pub(crate) list_right_insets: HashMap<u128, f64>,
    /// Reference layout measurements (`NodeId -> NodeReferenceLayout`).
    pub(crate) reference_layout: BTreeMap<NodeId, NodeReferenceLayout>,
    /// Stack of active semantic parent `NodeId`s during recursive block extraction.
    pub(crate) parent_node_stack: Vec<NodeId>,
    /// Left X coordinate (in pt) of the main page content area.
    pub(crate) content_left_pt: f64,
    /// Top Y coordinate (in pt) of the main page content area.
    pub(crate) content_top_pt: f64,
    /// Right X coordinate (in pt) of the main page content area.
    pub(crate) content_right_pt: f64,
    /// Bottom Y coordinate (in pt) of the main page content area.
    pub(crate) content_bottom_pt: f64,
    /// Active section page width (in pt) and whether two-sided mirror margins are active.
    pub(crate) page_width_pt: f64,
    pub(crate) mirror_margins: bool,
    /// Page-level column count (`#set page(columns: N)`).
    pub(crate) page_columns: usize,
    /// Active column layout `(column_count, gutter_pt)` during extraction.
    pub(crate) active_columns: (usize, f64),
}

impl Default for LayoutStore {
    fn default() -> Self {
        Self {
            next_node_id: 1,
            origins: BTreeMap::new(),
            list_right_insets: HashMap::new(),
            reference_layout: BTreeMap::new(),
            parent_node_stack: Vec::new(),
            content_left_pt: 70.866,
            content_top_pt: 70.866,
            content_right_pt: 595.276 - 70.866,
            content_bottom_pt: 841.89 - 70.866,
            page_width_pt: 595.276,
            mirror_margins: false,
            page_columns: 1,
            active_columns: (1, 0.0),
        }
    }
}

/// Bookmarks, footnotes, detached groups, counters, and frame-tree traversal anchors.
pub(crate) struct AnchorState {
    /// Map from element `Location` to bookmark anchor name (`_typst_loc_<hash>`).
    pub(crate) bookmarks: HashMap<Location, String>,
    /// Map from label string to bookmark anchor name.
    pub(crate) label_bookmarks: HashMap<String, String>,
    /// Pre-extracted footnote bodies keyed by `FootnoteElem` location.
    pub(crate) footnotes: HashMap<Location, Vec<BlockNode>>,
    /// Groups detached via `FrameParent { location, inherit: Inherit::Yes }` (e.g. multi-region cells).
    pub(crate) logical_child_groups: HashMap<Location, Vec<(Point, GroupItem)>>,
    /// Raw footnote entry groups detached via `FrameParent { location, inherit: Inherit::No }`.
    pub(crate) footnote_raw_groups: HashMap<Location, Vec<(Point, GroupItem)>>,
    /// Minimum local Y coordinate (in pt) of detached footnote groups on each 0-based page.
    pub(crate) footnote_top_y_by_page: HashMap<usize, f64>,
    /// Counter for assigning sequential 1-based Word footnote IDs.
    pub(crate) next_footnote_id: usize,
    pub(crate) footnote_ids: HashMap<Location, usize>,
    /// Counter for assigning sequential 1-based numbered block equation numbers.
    pub(crate) next_equation_number: usize,
    /// Set of locations already emitted as unsupported so we don't duplicate badges.
    pub(crate) seen_unsupported_locs: HashSet<Location>,
    /// Realized lists whose opening tags ended at a hard frame boundary.
    pub(crate) split_lists: Vec<(Location, typst::foundations::Content)>,
    /// Unpaired label and shaped runs of a detached list item.
    pub(crate) pending_list_marker: Option<(String, Vec<ir::TextRunIr>)>,
    /// Open `FrameItem::Group` that split across a page/column boundary with unclosed tags.
    pub(crate) pending_split_group: Option<frame_tree::PendingSplitGroup>,
    /// Paragraph tags still open when a hard layout group ended.
    pub(crate) split_paragraphs: HashMap<Location, typst::foundations::Content>,
    /// Recursion depth inside `FrameItem::Group` frames during `build_frame_tree`.
    pub(crate) group_tree_depth: usize,
    /// Active `(tracking_pt, baseline_shift_pt)` from `__typst2word_scope` during `frame_tree` build.
    pub(crate) active_text_style: (Option<f64>, Option<f64>),
}

impl Default for AnchorState {
    fn default() -> Self {
        Self {
            bookmarks: HashMap::new(),
            label_bookmarks: HashMap::new(),
            footnotes: HashMap::new(),
            logical_child_groups: HashMap::new(),
            footnote_raw_groups: HashMap::new(),
            footnote_top_y_by_page: HashMap::new(),
            next_footnote_id: 1,
            footnote_ids: HashMap::new(),
            next_equation_number: 1,
            seen_unsupported_locs: HashSet::new(),
            pending_list_marker: None,
            split_lists: Vec::new(),
            pending_split_group: None,
            split_paragraphs: HashMap::new(),
            group_tree_depth: 0,
            active_text_style: (None, None),
        }
    }
}

pub(crate) struct ExtractorContext<'a> {
    pub(crate) compiled: &'a CompiledTypstDocument,
    pub(crate) world: &'a dyn ExportWorld,
    pub(crate) doc_styles: Styles,
    pub(crate) current_page_index: usize,
    pub(crate) report: ConversionReport,
    /// Scoped cursor state restored across nested elements, groups, cells, and furniture regions.
    pub(crate) scope: TraversalScope,
    /// Page geometry, column layout, and provenance/layout stores.
    pub(crate) layout: LayoutStore,
    /// Bookmarks, footnotes, detached groups, counters, and frame-tree traversal anchors.
    pub(crate) anchors: AnchorState,
    /// Unified font state (math family, active configured fonts, fallback deduplication).
    pub(crate) fonts: FontState,
}

impl<'a> ExtractorContext<'a> {
    pub(crate) fn new(compiled: &'a CompiledTypstDocument, world: &'a dyn ExportWorld) -> Self {
        let mut doc_styles = Styles::new();
        Self::collect_document_styles(&compiled.evaluated_content, &mut doc_styles);
        let initial_fonts: Vec<String> = StyleChain::new(&doc_styles)
            .get_ref(typst::text::TextElem::font)
            .into_iter()
            .map(|f| f.as_str().to_string())
            .collect();
        Self {
            compiled,
            world,
            doc_styles,
            current_page_index: 0,
            report: ConversionReport::default(),
            scope: TraversalScope::default(),
            layout: LayoutStore::default(),
            anchors: AnchorState::default(),
            fonts: FontState::new(initial_fonts),
        }
    }

    /// Execute `f` with a snapshotted copy of [`Self::scope`], restoring the outer scope on exit.
    #[inline]
    pub(crate) fn with_scope<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let saved = self.scope;
        let out = f(self);
        self.scope = saved;
        out
    }

    /// Execute `f` with `id` pushed onto `layout.parent_node_stack`, guaranteeing balanced pop
    /// on all exit paths (including early returns).
    #[inline]
    pub(crate) fn with_parent_node<R>(&mut self, id: NodeId, f: impl FnOnce(&mut Self) -> R) -> R {
        self.layout.parent_node_stack.push(id);
        let out = f(self);
        self.layout.parent_node_stack.pop();
        out
    }

    /// Resolve the enclosing horizontal `(left_bound_pt, right_bound_pt)` for an item at
    /// `ref_x` with width `width_pt`, snapping to the active multi-column track when inside
    /// a multi-column flow.
    pub(crate) fn resolve_horizontal_bounds_pt(&self, ref_x: f64, width_pt: f64) -> (f64, f64) {
        let col_w = self.current_column_width_pt();
        let (col_count, col_gutter) = self.layout.active_columns;
        if let Some((gl, gr)) = self.scope.active_group_bounds_pt {
            if col_count > 1 && ref_x >= gl - 4.0 && width_pt <= col_w + 12.0 {
                let col_idx = (((ref_x - gl + 4.0).max(0.0)) / (col_w + col_gutter).max(1.0))
                    .floor() as usize;
                let cl = gl + (col_idx.min(col_count - 1) as f64) * (col_w + col_gutter);
                (cl, cl + col_w)
            } else {
                (gl, gr.max(gl + 40.0))
            }
        } else if col_count > 1
            && ref_x >= self.layout.content_left_pt - 4.0
            && width_pt <= col_w + 12.0
        {
            let col_idx = (((ref_x - self.layout.content_left_pt + 4.0).max(0.0))
                / (col_w + col_gutter).max(1.0))
            .floor() as usize;
            let cl = self.layout.content_left_pt
                + (col_idx.min(col_count - 1) as f64) * (col_w + col_gutter);
            (cl, cl + col_w)
        } else {
            (self.layout.content_left_pt, self.layout.content_right_pt)
        }
    }

    /// Detect untagged soft `#pad(...)` horizontal offset (full-bleed negative outdent or
    /// modest positive left indent) relative to `left_bound`.
    #[inline]
    pub(crate) fn detect_untagged_pad_offset_pt(origin_x: f64, left_bound: f64) -> f64 {
        let raw_off = origin_x - left_bound;
        if (-144.0..=-1.5).contains(&raw_off) || (2.0..=48.0).contains(&raw_off) {
            raw_off
        } else {
            0.0
        }
    }

    pub(crate) fn current_column_width_pt(&self) -> f64 {
        let full_w = (self.layout.content_right_pt - self.layout.content_left_pt).max(100.0);
        let (count, gutter_pt) = self.layout.active_columns;
        if count > 1 {
            ((full_w - (count - 1) as f64 * gutter_pt) / count as f64).max(72.0)
        } else {
            full_w
        }
    }

    /// Usable inner horizontal width (in pt) available to child blocks in the current scope.
    pub(crate) fn current_available_width_pt(&self) -> f64 {
        self.scope
            .active_avail_width_pt
            .or_else(|| {
                self.scope
                    .active_group_bounds_pt
                    .map(|(l, r)| (r - l).max(20.0))
            })
            .unwrap_or_else(|| {
                (self.current_column_width_pt() - self.scope.container_inset_pt).max(20.0)
            })
            .max(20.0)
    }

    pub(crate) fn current_page_content_height_pt(&self) -> f64 {
        if let Some(region_h) = self.scope.active_region_height_pt {
            return region_h.max(1.0);
        }
        (self.layout.content_bottom_pt - self.layout.content_top_pt).max(120.0)
    }

    /// Document/page-level `StyleChain` (used for page geometry & margins).
    pub(crate) fn style_chain(&self) -> StyleChain<'_> {
        StyleChain::new(&self.doc_styles)
    }

    /// Realized scoped `StyleChain` active at `loc` (or the nearest enclosing element scope).
    pub(crate) fn scoped_style_chain(&self, loc: Option<Location>) -> StyleChain<'_> {
        let target = loc.or(self.scope.active_scope_loc);
        if target.is_some_and(|l| self.compiled.semantics.get(l).is_some()) {
            self.compiled.semantics.style_chain(target)
        } else if !self.doc_styles.is_empty() {
            StyleChain::new(&self.doc_styles)
        } else {
            self.compiled.semantics.style_chain(None)
        }
    }

    /// Allocate a fresh `NodeId` and record its `NodeOrigin` (source span, line/col,
    /// `Location` hash, semantic parent, and role).
    pub(crate) fn alloc_node_id(
        &mut self,
        span: Span,
        loc: Option<Location>,
        role: Option<SemanticRoleIr>,
    ) -> NodeId {
        let id = NodeId(self.layout.next_node_id);
        self.layout.next_node_id = self.layout.next_node_id.saturating_add(1);

        let (source_file, source_range, source_line_col) = self.resolve_span_origin(span);
        let semantic_parent = self.layout.parent_node_stack.last().copied();
        self.layout.origins.insert(
            id,
            NodeOrigin {
                source_file,
                source_range,
                source_line_col,
                typst_location: loc.map(|l| l.hash()),
                semantic_parent,
                role,
            },
        );
        id
    }

    /// Allocate a `NodeId`, record its `NodeOrigin`, and populate its 1-to-N per-page
    /// `LayoutFragmentIr`s from `nodes`.
    pub(crate) fn alloc_node_with_fragments(
        &mut self,
        span: Span,
        loc: Option<Location>,
        role: Option<SemanticRoleIr>,
        nodes: &[frame_tree::TreeNode],
    ) -> NodeId {
        let id = self.alloc_node_id(span, loc, role);
        let fragments = self.collect_page_fragments(nodes);
        if !fragments.is_empty() {
            let span_ir = BlockLayoutSpanIr::from_fragments(&fragments);
            let entry = self.layout.reference_layout.entry(id).or_default();
            entry.fragments = fragments;
            entry.span = span_ir;
        }
        id
    }

    fn resolve_span_origin(
        &self,
        span: Span,
    ) -> (Option<String>, Option<(usize, usize)>, Option<(usize, usize)>) {
        let Some(file_id) = span.id() else {
            return (None, None, None);
        };
        let path = file_id.vpath().get_without_slash().to_string();
        let Some(range) = self.world.range(span) else {
            return (Some(path), None, None);
        };
        let line_col = self.world.source(file_id).ok().and_then(|src| {
            let line = src.lines().byte_to_line(range.start)?;
            let col = src.lines().byte_to_column(range.start)?;
            Some((line + 1, col + 1))
        });
        (Some(path), Some((range.start, range.end)), line_col)
    }

    /// Group laid-out leaf items in `nodes` by 0-based `page_idx` into 1-to-N `LayoutFragmentIr`s.
    pub(crate) fn collect_page_fragments(
        &self,
        nodes: &[frame_tree::TreeNode],
    ) -> Vec<LayoutFragmentIr> {
        let mut by_page: BTreeMap<usize, (f64, f64, f64, f64)> = BTreeMap::new();
        Self::accumulate_page_fragments(nodes, self.scope.group_origin_offset, &mut by_page);
        by_page
            .into_iter()
            .filter_map(|(page_idx, (min_x, min_y, max_x, max_y))| {
                if !min_x.is_finite() || !min_y.is_finite() {
                    return None;
                }
                Some(LayoutFragmentIr {
                    page_idx,
                    x_pt: min_x,
                    top_y_pt: min_y,
                    width_pt: (max_x - min_x).max(0.0),
                    height_pt: (max_y - min_y).max(0.0),
                })
            })
            .collect()
    }

    fn record_page_rect(
        by_page: &mut BTreeMap<usize, (f64, f64, f64, f64)>,
        page_idx: usize,
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
    ) {
        let entry = by_page.entry(page_idx).or_insert((
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ));
        entry.0 = entry.0.min(x1.min(x2));
        entry.1 = entry.1.min(y1.min(y2));
        entry.2 = entry.2.max(x1.max(x2));
        entry.3 = entry.3.max(y1.max(y2));
    }

    fn accumulate_page_fragments(
        nodes: &[frame_tree::TreeNode],
        offset: Point,
        by_page: &mut BTreeMap<usize, (f64, f64, f64, f64)>,
    ) {
        for node in nodes {
            match node {
                frame_tree::TreeNode::Text { text, pos, .. } => {
                    if text.text.trim().is_empty() {
                        continue;
                    }
                    let abs_x = (offset.x + pos.x).to_pt();
                    let raw_top = (offset.y + pos.y - text.size * 0.8).to_pt();
                    let (page_idx, top_y, _) = frame_tree::decode_page_and_local_y(raw_top, abs_x);
                    let bot_y = top_y + text.size.to_pt();
                    Self::record_page_rect(
                        by_page,
                        page_idx,
                        abs_x,
                        top_y,
                        abs_x + text.width().to_pt(),
                        bot_y,
                    );
                }
                frame_tree::TreeNode::Shape { shape, pos, .. } => {
                    let b = shape.geometry.bbox(None);
                    let x1 = (offset.x + pos.x + b.min.x).to_pt();
                    let x2 = (offset.x + pos.x + b.max.x).to_pt();
                    let raw_y1 = (offset.y + pos.y + b.min.y).to_pt();
                    let (page_idx, y1, _) = frame_tree::decode_page_and_local_y(raw_y1, x1);
                    let y2 = y1 + b.size().y.to_pt().abs();
                    Self::record_page_rect(by_page, page_idx, x1, y1, x2, y2);
                }
                frame_tree::TreeNode::Image { size, pos, .. } => {
                    let x1 = (offset.x + pos.x).to_pt();
                    let raw_y1 = (offset.y + pos.y).to_pt();
                    let (page_idx, y1, _) = frame_tree::decode_page_and_local_y(raw_y1, x1);
                    Self::record_page_rect(
                        by_page,
                        page_idx,
                        x1,
                        y1,
                        x1 + size.x.to_pt(),
                        y1 + size.y.to_pt(),
                    );
                }
                frame_tree::TreeNode::Group {
                    group,
                    pos,
                    children,
                } => {
                    let next_off = offset + *pos;
                    if !children.is_empty() {
                        Self::accumulate_page_fragments(children, next_off, by_page);
                    } else if group.frame.size().x.to_pt() > 0.0
                        || group.frame.size().y.to_pt() > 0.0
                    {
                        let x1 = next_off.x.to_pt();
                        let (page_idx, y1, _) =
                            frame_tree::decode_page_and_local_y(next_off.y.to_pt(), x1);
                        Self::record_page_rect(
                            by_page,
                            page_idx,
                            x1,
                            y1,
                            x1 + group.frame.size().x.to_pt(),
                            y1 + group.frame.size().y.to_pt(),
                        );
                    }
                }
                frame_tree::TreeNode::Element { elem, children, .. } => {
                    if Self::is_page_furniture_elem(elem) {
                        continue;
                    }
                    Self::accumulate_page_fragments(children, offset, by_page);
                }
                _ => {}
            }
        }
    }

    /// Resolve a Typst `Length` (which has both an absolute `Abs` component and a font-relative
    /// `Em` component) to points (`pt`) given the active font size in points.
    pub(crate) fn resolve_length_pt(len: Length, font_size_pt: f64) -> f64 {
        len.abs.to_pt() + len.em.get() * font_size_pt
    }
}

//! Orphaned cross-page list marker recovery.

use typst::foundations::Packed;
use typst::layout::{AlignElem, BlockElem, GridCell, GridElem};
use typst::model::{EnumElem, ListElem, ParElem, TableCell, TableElem};
use typst::pdf::{ArtifactElem, PdfMarkerTag, PdfMarkerTagKind};
use typst::syntax::Span;
use typst::text::TextElem;

use crate::ExtractorContext;
use crate::frame_tree::TreeNode;
use ir::{BlockNode, EnumItemIr, HAlignIr, ListItemIr, SemanticRoleIr};

impl<'a> ExtractorContext<'a> {
    /// Merge orphaned cross-page `TableCell` / `GridCell` continuation fragments (emitted when
    /// Typst splits a `TableElem`/`GridElem` inside a hard `Group` or `Figure` across a page
    /// break, closing `TableElem` on fragment 1 and leaving subsequent page fragments with bare
    /// border `Shape`s + `TableCell`/`GridCell` nodes) back into the preceding `TableElem`/`GridElem`.
    pub(crate) fn coalesce_split_table_fragments(nodes: &[TreeNode]) -> Option<Vec<TreeNode>> {
        let may_have_split = nodes.windows(2).any(|w| {
            Self::trailing_table_or_grid_kind(&w[0]).is_some_and(|is_table| {
                Self::subtree_has_orphaned_cells(&w[1], is_table)
            })
        }) || (nodes.len() >= 2
            && nodes.iter().any(|n| Self::trailing_table_or_grid_kind(n).is_some())
            && nodes
                .iter()
                .any(|n| Self::subtree_has_orphaned_cells(n, true) || Self::subtree_has_orphaned_cells(n, false)));
        if !may_have_split {
            return None;
        }

        let mut out: Vec<TreeNode> = Vec::with_capacity(nodes.len());
        let mut idx = 0usize;
        let mut changed = false;

        while idx < nodes.len() {
            out.push(nodes[idx].clone());
            idx += 1;

            let Some(is_table) = Self::trailing_table_or_grid_kind(out.last().unwrap()) else {
                continue;
            };

            let mut look = idx;
            let mut merged_cells: Vec<TreeNode> = Vec::new();
            let mut trailing_leftovers: Vec<TreeNode> = Vec::new();
            let mut new_idx = idx;

            while look < nodes.len() {
                if Self::is_ignorable_table_gap_node(&nodes[look]) {
                    look += 1;
                    continue;
                }
                if let Some((cells, leftovers)) =
                    Self::extract_orphaned_cells_fragment(&nodes[look], is_table)
                {
                    merged_cells.extend(cells);
                    new_idx = look + 1;
                    changed = true;
                    if !leftovers.is_empty() {
                        trailing_leftovers = leftovers;
                        break;
                    }
                    look += 1;
                } else {
                    break;
                }
            }

            if !merged_cells.is_empty() {
                if let Some(target_children) =
                    Self::find_trailing_table_or_grid_children_mut(out.last_mut().unwrap(), is_table)
                {
                    target_children.extend(merged_cells);
                }
                idx = new_idx;
                out.extend(trailing_leftovers);
            }
        }

        changed.then_some(out)
    }

    fn trailing_table_or_grid_kind(node: &TreeNode) -> Option<bool> {
        match node {
            TreeNode::Element { elem, children, .. } => {
                if elem.is::<TableElem>() {
                    return Some(true);
                }
                if elem.is::<GridElem>() {
                    return Some(false);
                }
                if elem.is::<BlockElem>() || elem.is::<AlignElem>() || elem.elem().name() == "context"
                {
                    return children
                        .iter()
                        .rfind(|c| !Self::is_ignorable_table_gap_node(c))
                        .and_then(Self::trailing_table_or_grid_kind);
                }
                None
            }
            TreeNode::Group { children, .. } => children
                .iter()
                .rfind(|c| !Self::is_ignorable_table_gap_node(c))
                .and_then(Self::trailing_table_or_grid_kind),
            _ => None,
        }
    }

    fn find_trailing_table_or_grid_children_mut(
        node: &mut TreeNode,
        expect_table: bool,
    ) -> Option<&mut Vec<TreeNode>> {
        match node {
            TreeNode::Element { elem, children, .. } => {
                if (expect_table && elem.is::<TableElem>())
                    || (!expect_table && elem.is::<GridElem>())
                {
                    return Some(children);
                }
                if elem.is::<BlockElem>() || elem.is::<AlignElem>() || elem.elem().name() == "context"
                {
                    let pos = children
                        .iter()
                        .rposition(|c| !Self::is_ignorable_table_gap_node(c))?;
                    return Self::find_trailing_table_or_grid_children_mut(
                        &mut children[pos],
                        expect_table,
                    );
                }
                None
            }
            TreeNode::Group { children, .. } => {
                let pos = children
                    .iter()
                    .rposition(|c| !Self::is_ignorable_table_gap_node(c))?;
                Self::find_trailing_table_or_grid_children_mut(&mut children[pos], expect_table)
            }
            _ => None,
        }
    }

    fn is_ignorable_table_gap_node(node: &TreeNode) -> bool {
        match node {
            TreeNode::Text { text, .. } => text.text.trim().is_empty(),
            TreeNode::Element { elem, children, .. } => {
                elem.is::<ArtifactElem>()
                    || ((elem.is::<ParElem>() || elem.is::<typst::layout::VElem>())
                        && children.iter().all(Self::is_ignorable_table_gap_node))
            }
            _ => false,
        }
    }

    fn is_matching_cell_elem(elem: &typst::foundations::Content, expect_table: bool) -> bool {
        if expect_table {
            elem.is::<TableCell>()
        } else {
            elem.is::<GridCell>()
        }
    }

    fn subtree_has_orphaned_cells(node: &TreeNode, expect_table: bool) -> bool {
        match node {
            TreeNode::Element { elem, children, .. } => {
                if elem.is::<TableElem>() || elem.is::<GridElem>() {
                    return false;
                }
                if Self::is_matching_cell_elem(elem, expect_table) {
                    return true;
                }
                children
                    .iter()
                    .any(|c| Self::subtree_has_orphaned_cells(c, expect_table))
            }
            TreeNode::Group { children, .. } => children
                .iter()
                .any(|c| Self::subtree_has_orphaned_cells(c, expect_table)),
            _ => false,
        }
    }

    fn extract_orphaned_cells_fragment(
        node: &TreeNode,
        expect_table: bool,
    ) -> Option<(Vec<TreeNode>, Vec<TreeNode>)> {
        if !Self::subtree_has_orphaned_cells(node, expect_table) {
            return None;
        }
        let mut cells = Vec::new();
        let mut leftovers = Vec::new();
        Self::collect_orphaned_fragment_nodes(node, expect_table, &mut cells, &mut leftovers);
        (!cells.is_empty()).then_some((cells, leftovers))
    }

    fn collect_orphaned_fragment_nodes(
        node: &TreeNode,
        expect_table: bool,
        cells: &mut Vec<TreeNode>,
        leftovers: &mut Vec<TreeNode>,
    ) {
        match node {
            TreeNode::Element { elem, children, .. } => {
                if Self::is_matching_cell_elem(elem, expect_table) {
                    cells.push(node.clone());
                } else if Self::is_ignorable_table_gap_node(node) {
                    // Drop whitespace/artifact padding inside split fragment.
                } else if !elem.is::<TableElem>()
                    && !elem.is::<GridElem>()
                    && Self::subtree_has_orphaned_cells(node, expect_table)
                {
                    for ch in children {
                        Self::collect_orphaned_fragment_nodes(ch, expect_table, cells, leftovers);
                    }
                } else {
                    leftovers.push(node.clone());
                }
            }
            TreeNode::Group { children, .. } => {
                if children.len() == 1
                    && let TreeNode::Element { elem, .. } = &children[0]
                    && Self::is_matching_cell_elem(elem, expect_table)
                {
                    // Preserve 1-child `Group` wrapper around cell so `find_group_size` retains cell dimensions.
                    cells.push(node.clone());
                } else if Self::subtree_has_orphaned_cells(node, expect_table) {
                    for ch in children {
                        Self::collect_orphaned_fragment_nodes(ch, expect_table, cells, leftovers);
                    }
                } else {
                    leftovers.push(node.clone());
                }
            }
            TreeNode::Shape { .. } => {
                // Fragment top/bottom borders (`stroke`) are re-synthesized cleanly by `CellGrid`.
            }
            _ => {
                if !Self::is_ignorable_table_gap_node(node) {
                    leftovers.push(node.clone());
                }
            }
        }
    }

    /// Reconstruct list or enum items when a `ListElem` or `EnumElem` inside a hard `Group`
    /// (`#block`) split across columns or pages, leaving orphaned `PdfMarkerTag` nodes.
    pub(crate) fn try_extract_orphaned_list_marker(
        &mut self,
        marker: &Packed<PdfMarkerTag>,
        children: &[TreeNode],
        blocks: &mut Vec<BlockNode>,
        list_level: usize,
    ) -> bool {
        match marker.kind {
            PdfMarkerTagKind::ListItemLabel => {
                let lbl = Self::nodes_to_plain_text(children).trim().to_string();
                if !lbl.is_empty() {
                    self.anchors.pending_list_marker = Some(lbl);
                }
                true
            }
            PdfMarkerTagKind::ListItemBody => {
                let marker_str = self
                    .anchors
                    .pending_list_marker
                    .take()
                    .unwrap_or_else(|| "•".to_string());
                let item_blocks =
                    self.extract_blocks_from_nodes(children, list_level + 1, HAlignIr::Left);
                let is_enum = marker_str
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphanumeric());
                if is_enum {
                    let parsed_num = marker_str
                        .trim_matches(|c: char| !c.is_ascii_digit())
                        .parse::<u64>()
                        .ok();
                    let item = EnumItemIr {
                        number: parsed_num,
                        marker_text: marker_str,
                        blocks: item_blocks,
                    };
                    if let Some(BlockNode::Enum { items, level, .. }) = blocks.last_mut()
                        && *level == list_level
                    {
                        items.push(item);
                    } else {
                        let chain = self.scoped_style_chain(None);
                        let default_font_pt =
                            Self::resolve_length_pt(chain.get(TextElem::size).0, 11.0);
                        let indent_pt =
                            Self::resolve_length_pt(chain.get(EnumElem::indent), default_font_pt);
                        let body_indent_pt = Self::resolve_length_pt(
                            chain.get(EnumElem::body_indent),
                            default_font_pt,
                        );
                        let id = self.alloc_node_with_fragments(
                            Span::detached(),
                            None,
                            Some(SemanticRoleIr::Enum),
                            children,
                        );
                        self.report.lists_count += 1;
                        blocks.push(BlockNode::Enum {
                            id,
                            items: vec![item],
                            tight: true,
                            level: list_level,
                            spacing_pt: None,
                            indent_pt,
                            hanging_pt: (11.5 + body_indent_pt).max(16.0),
                        });
                    }
                } else {
                    let item = ListItemIr {
                        marker: marker_str,
                        blocks: item_blocks,
                    };
                    if let Some(BlockNode::List { items, level, .. }) = blocks.last_mut()
                        && *level == list_level
                    {
                        items.push(item);
                    } else {
                        let chain = self.scoped_style_chain(None);
                        let default_font_pt =
                            Self::resolve_length_pt(chain.get(TextElem::size).0, 11.0);
                        let indent_pt =
                            Self::resolve_length_pt(chain.get(ListElem::indent), default_font_pt);
                        let body_indent_pt = Self::resolve_length_pt(
                            chain.get(ListElem::body_indent),
                            default_font_pt,
                        );
                        let id = self.alloc_node_with_fragments(
                            Span::detached(),
                            None,
                            Some(SemanticRoleIr::List),
                            children,
                        );
                        self.report.lists_count += 1;
                        blocks.push(BlockNode::List {
                            id,
                            items: vec![item],
                            tight: true,
                            level: list_level,
                            spacing_pt: None,
                            indent_pt,
                            hanging_pt: (6.0 + body_indent_pt).max(13.0),
                        });
                    }
                }
                true
            }
            _ => false,
        }
    }
}

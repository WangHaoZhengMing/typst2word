//! Cross-page split table/grid fragment stitching.
//!
//! When Typst splits a `TableElem`/`GridElem` inside a hard `Group` or `Figure` across a
//! page break, fragment 1 closes `TableElem`/`GridElem` while subsequent fragments emit bare
//! border `Shape`s + orphaned `TableCell`/`GridCell` nodes. This pass coalesces those trailing
//! fragments back into the preceding table/grid in a single linear pass.

use typst::foundations::Content;
use typst::layout::{AlignElem, BlockElem, GridCell, GridElem};
use typst::model::{ParElem, TableCell, TableElem};
use typst::pdf::ArtifactElem;

use crate::frame_tree::TreeNode;

/// Merge orphaned cross-page `TableCell` / `GridCell` continuation fragments back into their
/// preceding `TableElem` / `GridElem` within `nodes`.
pub(crate) fn coalesce_split_table_fragments(nodes: &[TreeNode]) -> Option<Vec<TreeNode>> {
    if nodes.len() < 2 {
        return None;
    }

    // Fast path: only proceed if at least one node ends with a `TableElem`/`GridElem` AND some
    // later node can possibly supply orphaned cells.
    let mut first_table_idx: Option<usize> = None;
    let mut any_later_orphan = false;
    for (i, n) in nodes.iter().enumerate() {
        if first_table_idx.is_none() {
            if trailing_table_or_grid_kind(n).is_some() {
                first_table_idx = Some(i);
            }
        } else if subtree_has_any_orphaned_cells(n) {
            any_later_orphan = true;
            break;
        }
    }
    if !any_later_orphan {
        return None;
    }

    let mut out: Vec<TreeNode> = Vec::with_capacity(nodes.len());
    let mut idx = 0usize;
    let mut changed = false;

    while idx < nodes.len() {
        out.push(nodes[idx].clone());
        idx += 1;

        let Some(is_table) = trailing_table_or_grid_kind(out.last().unwrap()) else {
            continue;
        };

        let mut look = idx;
        let mut merged_cells: Vec<TreeNode> = Vec::new();
        let mut trailing_leftovers: Vec<TreeNode> = Vec::new();
        let mut new_idx = idx;

        while look < nodes.len() {
            if is_ignorable_table_gap_node(&nodes[look]) {
                look += 1;
                continue;
            }
            if let Some((cells, leftovers)) =
                extract_orphaned_cells_fragment(&nodes[look], is_table)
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
                find_trailing_table_or_grid_children_mut(out.last_mut().unwrap(), is_table)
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
            if elem.is::<BlockElem>() || elem.is::<AlignElem>() || elem.elem().name() == "context" {
                return children
                    .iter()
                    .rfind(|c| !is_ignorable_table_gap_node(c))
                    .and_then(trailing_table_or_grid_kind);
            }
            None
        }
        TreeNode::Group { children, .. } => children
            .iter()
            .rfind(|c| !is_ignorable_table_gap_node(c))
            .and_then(trailing_table_or_grid_kind),
        _ => None,
    }
}

fn find_trailing_table_or_grid_children_mut(
    node: &mut TreeNode,
    expect_table: bool,
) -> Option<&mut Vec<TreeNode>> {
    match node {
        TreeNode::Element { elem, children, .. } => {
            if (expect_table && elem.is::<TableElem>()) || (!expect_table && elem.is::<GridElem>())
            {
                return Some(children);
            }
            if elem.is::<BlockElem>() || elem.is::<AlignElem>() || elem.elem().name() == "context" {
                let pos = children
                    .iter()
                    .rposition(|c| !is_ignorable_table_gap_node(c))?;
                return find_trailing_table_or_grid_children_mut(&mut children[pos], expect_table);
            }
            None
        }
        TreeNode::Group { children, .. } => {
            let pos = children
                .iter()
                .rposition(|c| !is_ignorable_table_gap_node(c))?;
            find_trailing_table_or_grid_children_mut(&mut children[pos], expect_table)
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
                    && children.iter().all(is_ignorable_table_gap_node))
        }
        _ => false,
    }
}

#[inline]
fn is_matching_cell_elem(elem: &Content, expect_table: bool) -> bool {
    if expect_table {
        elem.is::<TableCell>()
    } else {
        elem.is::<GridCell>()
    }
}

fn subtree_has_any_orphaned_cells(node: &TreeNode) -> bool {
    match node {
        TreeNode::Element { elem, children, .. } => {
            if elem.is::<TableElem>() || elem.is::<GridElem>() {
                return false;
            }
            if elem.is::<TableCell>() || elem.is::<GridCell>() {
                return true;
            }
            children.iter().any(subtree_has_any_orphaned_cells)
        }
        TreeNode::Group { children, .. } => children.iter().any(subtree_has_any_orphaned_cells),
        _ => false,
    }
}

fn extract_orphaned_cells_fragment(
    node: &TreeNode,
    expect_table: bool,
) -> Option<(Vec<TreeNode>, Vec<TreeNode>)> {
    let mut cells = Vec::new();
    let mut leftovers = Vec::new();
    if split_orphaned_fragment_node(node, expect_table, &mut cells, &mut leftovers) {
        Some((cells, leftovers))
    } else {
        None
    }
}

/// Single-pass recursive split: returns `true` iff `node` contained at least one matching
/// orphaned cell (which was moved into `cells`, while any non-cell siblings were moved into
/// `leftovers`). When returning `false`, neither `cells` nor `leftovers` is modified.
fn split_orphaned_fragment_node(
    node: &TreeNode,
    expect_table: bool,
    cells: &mut Vec<TreeNode>,
    leftovers: &mut Vec<TreeNode>,
) -> bool {
    match node {
        TreeNode::Element { elem, children, .. } => {
            if is_matching_cell_elem(elem, expect_table) {
                cells.push(node.clone());
                return true;
            }
            if elem.is::<TableElem>() || elem.is::<GridElem>() || is_ignorable_table_gap_node(node)
            {
                return false;
            }
            split_children_fragment(children, expect_table, cells, leftovers)
        }
        TreeNode::Group { children, .. } => {
            if children.len() == 1
                && let TreeNode::Element { elem, .. } = &children[0]
                && is_matching_cell_elem(elem, expect_table)
            {
                // Preserve 1-child `Group` wrapper around cell so `find_group_size` retains cell dimensions.
                cells.push(node.clone());
                return true;
            }
            split_children_fragment(children, expect_table, cells, leftovers)
        }
        _ => false,
    }
}

fn split_children_fragment(
    children: &[TreeNode],
    expect_table: bool,
    cells: &mut Vec<TreeNode>,
    leftovers: &mut Vec<TreeNode>,
) -> bool {
    let mut sub_cells = Vec::new();
    let mut sub_leftovers = Vec::new();
    for ch in children {
        if split_orphaned_fragment_node(ch, expect_table, &mut sub_cells, &mut sub_leftovers) {
            continue;
        }
        match ch {
            // Fragment top/bottom borders (`stroke`) are re-synthesized cleanly by `CellGrid`.
            TreeNode::Shape { .. } => {}
            other if is_ignorable_table_gap_node(other) => {}
            other => sub_leftovers.push(other.clone()),
        }
    }
    if sub_cells.is_empty() {
        return false;
    }
    cells.extend(sub_cells);
    leftovers.extend(sub_leftovers);
    true
}

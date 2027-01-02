//! Orphaned cross-page list marker recovery.

use typst::foundations::Packed;
use typst::model::{EnumElem, ListElem};
use typst::pdf::{PdfMarkerTag, PdfMarkerTagKind};
use typst::syntax::Span;
use typst::text::TextElem;

use crate::ExtractorContext;
use crate::frame_tree::TreeNode;
use ir::{BlockNode, EnumItemIr, ListItemIr, SemanticRoleIr};

impl<'a> ExtractorContext<'a> {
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
                    let runs = self.list_marker_runs(children);
                    self.anchors.pending_list_marker = Some((lbl, runs));
                }
                true
            }
            PdfMarkerTagKind::ListItemBody => {
                let marker = self.anchors.pending_list_marker.take();
                let item_blocks = self.extract_blocks_from_nodes(
                    children,
                    list_level + 1,
                    self.list_body_align(),
                );
                // A body without a new label continues the preceding item.
                if marker.is_none() {
                    let previous = match blocks.last_mut() {
                        Some(BlockNode::Enum { items, level, .. }) if *level == list_level => {
                            items.last_mut().map(|item| &mut item.blocks)
                        }
                        Some(BlockNode::List { items, level, .. }) if *level == list_level => {
                            items.last_mut().map(|item| &mut item.blocks)
                        }
                        _ => None,
                    };
                    if let Some(previous) = previous {
                        previous.extend(item_blocks);
                        return true;
                    }
                }
                let (marker_str, marker_runs) = marker.unwrap_or_else(|| ("•".into(), Vec::new()));
                let parsed_num = marker_str
                    .trim_matches(|c: char| !c.is_ascii_digit())
                    .parse::<u64>()
                    .ok();
                // Prefer semantic context over a guess from the first glyph.
                // Bracketed counters and alphabetic custom bullets are legal.
                let is_enum = match blocks.last() {
                    Some(BlockNode::Enum { level, .. }) if *level == list_level => true,
                    Some(BlockNode::List { level, .. }) if *level == list_level => false,
                    _ => {
                        parsed_num.is_some()
                            || marker_str.starts_with(|c: char| c.is_ascii_alphabetic())
                    }
                };
                if is_enum {
                    let item = EnumItemIr {
                        number: parsed_num,
                        marker_text: marker_str,
                        marker_runs,
                        marker_align: Default::default(),
                        marker_offset_pt: 0.0,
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
                        marker_runs,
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

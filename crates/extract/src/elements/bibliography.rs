//! `bibliography` -> `BlockNode::Bibliography`.

use std::collections::HashMap;

use typst::foundations::Smart;
use typst::layout::{AlignElem, BlockElem, GridElem};
use typst::model::{HeadingElem, ParElem, TitleElem};
use typst::pdf::PdfMarkerTagKind;

use crate::ExtractorContext;
use crate::frame_tree::TreeNode;
use ir::{BibEntryIr, BlockNode, HAlignIr, InlineNode};

impl<'a> ExtractorContext<'a> {
    fn find_bib_heading_info(
        &mut self,
        nodes: &[TreeNode],
    ) -> Option<(Vec<InlineNode>, Option<String>, Option<HAlignIr>)> {
        for node in nodes {
            match node {
                TreeNode::Element {
                    elem,
                    loc,
                    children,
                    ..
                } => {
                    if elem.is::<GridElem>() {
                        continue;
                    }
                    if elem.is::<HeadingElem>() || elem.is::<TitleElem>() {
                        let inlines = self.extract_inlines_flat(children);
                        let bookmark = self.anchors.bookmarks.get(loc).cloned();
                        let ch = self.scoped_style_chain(Some(*loc));
                        let (style_align, _) =
                            Self::alignment_to_ir(Smart::Custom(ch.get(AlignElem::alignment)));
                        let align = Self::find_explicit_align_elem(children)
                            .or_else(|| (style_align != HAlignIr::Left).then_some(style_align))
                            .or_else(|| self.infer_node_halign(children));
                        return Some((inlines, bookmark, align));
                    }
                    if elem.is::<BlockElem>() || elem.is::<AlignElem>() || elem.elem().name() == "context" {
                        if let Some(found) = self.find_bib_heading_info(children) {
                            return Some(found);
                        }
                    }
                }
                TreeNode::Group { children, .. } => {
                    if let Some(found) = self.find_bib_heading_info(children) {
                        return Some(found);
                    }
                }
                _ => {}
            }
        }
        None
    }

    fn collect_bib_entries_from_grid(&mut self, nodes: &[TreeNode], entries: &mut Vec<BibEntryIr>) -> bool {
        // Typst's built-in `BIBLIOGRAPHY_RULE` invokes `BlockElem::multi_layouter(..., layout_grid)`
        // without wrapping it in a `GridElem` introspection tag, so `GridCell` nodes appear
        // directly beneath `BlockElem` without an enclosing `GridElem`.
        let mut cell_nodes_map = HashMap::new();
        crate::elements::table::collect_table_cell_nodes(nodes, &mut cell_nodes_map);
        if cell_nodes_map.is_empty() {
            return false;
        }
        let num_cols = cell_nodes_map.keys().map(|&(x, _)| x + 1).max().unwrap_or(0);
        let num_rows = cell_nodes_map.keys().map(|&(_, y)| y + 1).max().unwrap_or(0);
        for y in 0..num_rows {
            if num_cols >= 2 {
                let prefix = cell_nodes_map
                    .get(&(0, y))
                    .map(|e| Self::nodes_to_plain_text(&e.children).trim().to_string())
                    .filter(|s| !s.is_empty());
                let content = cell_nodes_map
                    .get(&(1, y))
                    .map(|e| self.extract_inlines_flat(&e.children))
                    .unwrap_or_default();
                if prefix.is_some() || !content.is_empty() {
                    entries.push(BibEntryIr {
                        prefix,
                        content,
                        bookmark: None,
                    });
                }
            } else if num_cols == 1 {
                let content = cell_nodes_map
                    .get(&(0, y))
                    .map(|e| self.extract_inlines_flat(&e.children))
                    .unwrap_or_default();
                if !content.is_empty() {
                    entries.push(BibEntryIr {
                        prefix: None,
                        content,
                        bookmark: None,
                    });
                }
            }
        }
        !entries.is_empty()
    }

    fn collect_bib_entries_from_pars(&mut self, nodes: &[TreeNode], entries: &mut Vec<BibEntryIr>) {
        for node in nodes {
            match node {
                TreeNode::Element { elem, children, .. } => {
                    if elem.is::<HeadingElem>() || elem.is::<TitleElem>() {
                        continue;
                    }
                    if elem.is::<ParElem>() {
                        let content = self.extract_inlines_flat(children);
                        if !content.is_empty() {
                            entries.push(BibEntryIr {
                                prefix: None,
                                content,
                                bookmark: None,
                            });
                        }
                    } else {
                        self.collect_bib_entries_from_pars(children, entries);
                    }
                }
                TreeNode::Group { children, .. } => {
                    self.collect_bib_entries_from_pars(children, entries);
                }
                _ => {}
            }
        }
    }

    pub(crate) fn extract_bibliography(
        &mut self,
        loc: typst::introspection::Location,
        children: &[TreeNode],
    ) -> BlockNode {
        let (title, title_bookmark, title_align) = match self.find_bib_heading_info(children) {
            Some((t, bm, al)) => (Some(t), bm, al),
            None => (None, None, None),
        };
        let mut entries = Vec::new();

        let mut marker_items = Vec::new();
        Self::collect_pdf_marker_elements(children, &mut marker_items);
        let mut pending_prefix: Option<String> = None;

        for (kind, mchildren) in marker_items {
            match kind {
                PdfMarkerTagKind::ListItemLabel => {
                    let txt = Self::nodes_to_plain_text(&mchildren).trim().to_string();
                    if !txt.is_empty() {
                        pending_prefix = Some(txt);
                    }
                }
                PdfMarkerTagKind::BibEntry => {
                    let content = self.extract_inlines_flat(&mchildren);
                    entries.push(BibEntryIr {
                        prefix: pending_prefix.take(),
                        content,
                        bookmark: None,
                    });
                }
                PdfMarkerTagKind::Bibliography(_) => {
                    let mut inner_markers = Vec::new();
                    Self::collect_pdf_marker_elements(&mchildren, &mut inner_markers);
                    for (ikind, ichildren) in inner_markers {
                        match ikind {
                            PdfMarkerTagKind::ListItemLabel => {
                                let txt = Self::nodes_to_plain_text(&ichildren).trim().to_string();
                                if !txt.is_empty() {
                                    pending_prefix = Some(txt);
                                }
                            }
                            PdfMarkerTagKind::BibEntry => {
                                let content = self.extract_inlines_flat(&ichildren);
                                entries.push(BibEntryIr {
                                    prefix: pending_prefix.take(),
                                    content,
                                    bookmark: None,
                                });
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }

        // Fallback when `#show grid.cell` / `#show bibliography` strips `PdfMarkerTag::BibEntry`.
        if entries.is_empty() && !self.collect_bib_entries_from_grid(children, &mut entries) {
            self.collect_bib_entries_from_pars(children, &mut entries);
        }

        // Typst links to the one-based variant of the bibliography location
        // in rendered order. This also handles styles sorting entries by author.
        for (index, entry) in entries.iter_mut().enumerate() {
            let target = loc.variant(index + 1);
            entry.bookmark = Some(format!("_typst_loc_{:x}", target.hash()));
        }
        BlockNode::Bibliography {
            title,
            title_bookmark,
            title_align,
            entries,
        }
    }
}

#[cfg(test)]
mod tests {
    use compiler::{TypstWorld, compile_world};
    use ir::BlockNode;

    use crate::extract_document_ir;

    #[test]
    fn custom_show_bibliography_preserves_toc_bookmark_and_grid_entries() {
        let bib = r#"
@article{foo2024,
  author = {张三},
  title = {测试文献标题},
  journal = {软件学报},
  year = {2024},
}
"#;
        let main = r#"
#set page(paper: "a4", margin: 2cm)
#outline()
#set bibliography(title: none)
#let to-str(c) = {
  if c.has("text") { c.text }
  else if c.has("children") { c.children.map(to-str).join("") }
  else if c.has("body") { to-str(c.body) }
  else if c.has("child") { to-str(c.child) }
  else if c == [ ] { " " }
  else { "" }
}
#show bibliography: it => {
  heading(outlined: true, bookmarked: true, numbering: none, level: 1)[参考文献]
  show grid.cell.where(x: 1): it => to-str(it)
  it
}
参见 @foo2024。
#bibliography("refs.bib", style: "gb-7714-2015-numeric")
"#;
        let world = TypstWorld::from_virtual_main("main.typ", main, None)
            .expect("virtual main")
            .with_virtual_only(true);
        world.add_virtual_file("refs.bib", bib).expect("add bib");
        let compiled = compile_world(&world).expect("compile");
        let doc = extract_document_ir(&compiled, &world);

        let toc_bm = doc
            .blocks
            .iter()
            .find_map(|b| match b {
                BlockNode::Outline { entries, .. } => entries.first().and_then(|e| e.target_bookmark.clone()),
                _ => None,
            })
            .expect("expected TOC target_bookmark for 参考文献");

        let (bib_bm, entries) = doc
            .blocks
            .iter()
            .find_map(|b| match b {
                BlockNode::Bibliography { title_bookmark, entries, .. } => {
                    Some((title_bookmark.clone(), entries.clone()))
                }
                _ => None,
            })
            .expect("expected Bibliography block");

        assert_eq!(bib_bm.as_deref(), Some(toc_bm.as_str()));
        assert_eq!(entries.len(), 1, "expected 1 extracted bibliography entry");
        assert_eq!(entries[0].prefix.as_deref(), Some("[1]"));
        let txt = crate::ExtractorContext::inlines_to_plain_text(&entries[0].content);
        assert!(txt.contains("张三") && txt.contains("测试文献标题"), "unexpected entry text: {txt}");
    }
}

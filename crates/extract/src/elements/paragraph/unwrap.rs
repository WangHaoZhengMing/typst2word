//! Single-child paragraph unwrapping and block-structured box detection.

use typst::foundations::Smart;
use typst::layout::Point;

use crate::ExtractorContext;
use crate::frame_tree::TreeNode;
use ir::HAlignIr;

impl<'a> ExtractorContext<'a> {
    fn is_ignorable_par_sibling(node: &TreeNode) -> bool {
        match node {
            TreeNode::Text { text, .. } => text.text.trim().is_empty(),
            TreeNode::Element { elem, children, .. } => {
                children.is_empty()
                    && !Self::is_native_shape_elem(elem)
                    && !elem.is::<typst::visualize::ImageElem>()
                    && !elem.is::<typst::text::LinebreakElem>()
                    && !elem.is::<typst::introspection::CounterDisplayElem>()
            }
            _ => false,
        }
    }

    pub(super) fn unwrap_single_par_child(
        children: &[TreeNode],
        inherited_align: HAlignIr,
    ) -> Option<(&TreeNode, HAlignIr)> {
        let mut non_ws = children.iter().filter(|n| !Self::is_ignorable_par_sibling(n));
        let first = non_ws.next()?;
        if non_ws.next().is_some() {
            return None;
        }

        let mut eff_align = inherited_align;
        let mut cur = first;
        while let TreeNode::Element {
            elem,
            children: echildren,
            ..
        } = cur
        {
            let is_wrapper = elem.is::<typst::layout::BoxElem>()
                || elem.is::<typst::layout::AlignElem>()
                || elem.is::<typst::layout::LayoutElem>()
                || matches!(
                    elem.elem().name(),
                    "par-line-marker" | "styled" | "context"
                );
            if !is_wrapper {
                break;
            }
            if let Some(al) = elem.to_packed::<typst::layout::AlignElem>() {
                let (ha, _) = Self::alignment_to_ir(Smart::Custom(
                    al.alignment.get(typst::foundations::StyleChain::default()),
                ));
                eff_align = ha;
            }
            let mut inner_non_ws = echildren.iter().filter(|n| !Self::is_ignorable_par_sibling(n));
            let Some(only_child) = inner_non_ws.next() else {
                break;
            };
            if inner_non_ws.next().is_some() {
                break;
            }
            cur = only_child;
        }

        Some((cur, eff_align))
    }

    pub(super) fn contains_block_layout_elem(nodes: &[TreeNode]) -> bool {
        let mut par_count = 0usize;
        Self::count_block_paras_and_check_block_elems(nodes, &mut par_count)
    }

    fn count_block_paras_and_check_block_elems(nodes: &[TreeNode], par_count: &mut usize) -> bool {
        for node in nodes {
            match node {
                TreeNode::Element { elem, children, .. } => {
                    if elem.is::<typst::model::TableElem>()
                        || elem.is::<typst::layout::GridElem>()
                        || elem.is::<typst::model::ListElem>()
                        || elem.is::<typst::model::EnumElem>()
                        || elem.is::<typst::model::TermsElem>()
                        || elem.is::<typst::model::HeadingElem>()
                        || elem.is::<typst::model::TitleElem>()
                        || elem.is::<typst::model::FigureElem>()
                        || elem.is::<typst::layout::BlockElem>()
                        || elem.is::<typst::layout::ColumnsElem>()
                    {
                        return true;
                    }
                    if let Some(q) = elem.to_packed::<typst::model::QuoteElem>()
                        && q.block.get(typst::foundations::StyleChain::default())
                    {
                        return true;
                    }
                    if let Some(raw) = elem.to_packed::<typst::text::RawElem>()
                        && raw.block.get(typst::foundations::StyleChain::default())
                    {
                        return true;
                    }
                    if let Some(eq) = elem.to_packed::<typst::math::EquationElem>()
                        && eq.block.get(typst::foundations::StyleChain::default())
                    {
                        return true;
                    }
                    if elem.is::<typst::model::ParElem>() {
                        *par_count += 1;
                        if *par_count >= 2 {
                            return true;
                        }
                    }
                    if Self::count_block_paras_and_check_block_elems(children, par_count) {
                        return true;
                    }
                }
                TreeNode::Group { children, .. } => {
                    if Self::count_block_paras_and_check_block_elems(children, par_count) {
                        return true;
                    }
                }
                _ => {}
            }
        }
        false
    }

    pub(super) fn is_block_structured_box_group(nodes: &[TreeNode]) -> bool {
        if Self::contains_block_layout_elem(nodes) {
            return true;
        }
        let mut line_starts: Vec<(f64, f64)> = Vec::new();
        Self::collect_line_left_edges(nodes, Point::zero(), &mut line_starts);
        line_starts.len() >= 2
    }

    pub(crate) fn group_has_direct_bg_shape(children: &[TreeNode]) -> bool {
        children.iter().any(|c| match c {
            TreeNode::Shape { .. } => true,
            TreeNode::Element {
                elem,
                children: achildren,
                ..
            } if elem.is::<typst::pdf::ArtifactElem>() => {
                achildren.iter().any(|ac| matches!(ac, TreeNode::Shape { .. }))
            }
            _ => false,
        })
    }
}

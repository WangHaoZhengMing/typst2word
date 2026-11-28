//! Page-level style trunk extraction, page geometry/margins/columns setup,
//! and vertical alignment inference.

use typst::foundations::{NativeElement as _, Smart, StyleChain, StyledElem, Styles};
use typst::introspection::Tag;
use typst::layout::{
    AlignElem, BlockElem, Dir, Frame, FrameItem, GridCell, GridElem, PadElem, PageElem,
    PlaceElem, Point,
};
use typst::model::{Numbering, TableCell, TableElem};
use typst::pdf::ArtifactKind;
use typst::text::TextElem;

use compiler::PAGE_STYLES_LABEL;
use crate::ExtractorContext;
use crate::color::paint_to_hex;
use crate::frame_tree::TreeNode;
use ir::{PageNumberFormatIr, PageSetupIr, VAlignIr};

impl<'a> ExtractorContext<'a> {
    /// Extract the shared page-level `Styles` trunk directly from `__typst2word_page_styles`
    /// tags in `frame`.
    pub(crate) fn page_styles_from_frame(frame: &Frame) -> Option<Styles> {
        let mut style_maps = Vec::new();
        Self::collect_frame_page_styles(frame, &mut style_maps);
        let (first, rest) = style_maps.split_first()?;
        let mut prefix = first.as_slice();
        for s in rest {
            let common = prefix
                .iter()
                .zip(s.as_slice())
                .take_while(|&(a, b)| a == b)
                .count();
            prefix = &prefix[..common];
        }
        Some(
            prefix
                .iter()
                .filter(|style| {
                    // Keep standard library defaults (!outside / standard) + liftable/page styles.
                    !style.outside()
                        || style.liftable()
                        || style.element() == Some(PageElem::ELEM)
                })
                .cloned()
                .collect(),
        )
    }

    fn collect_frame_page_styles<'b>(frame: &'b Frame, out: &mut Vec<&'b Styles>) {
        for (_, item) in frame.items() {
            match item {
                FrameItem::Tag(Tag::Start(elem, _)) => {
                    if elem
                        .label()
                        .is_some_and(|l| l.resolve().as_str() == PAGE_STYLES_LABEL)
                        && let Some(styled) = elem.to_packed::<StyledElem>()
                    {
                        out.push(&styled.styles);
                    }
                }
                FrameItem::Group(group) if group.parent.is_none() => {
                    Self::collect_frame_page_styles(&group.frame, out);
                }
                _ => {}
            }
        }
    }

    fn page_root_font_size_pt(&self, page_index: usize) -> f64 {
        if let Some(page) = self.compiled.document.pages().get(page_index)
            && let Some(trunk) = Self::page_styles_from_frame(&page.frame)
        {
            return Self::resolve_length_pt(StyleChain::new(&trunk).get(TextElem::size).0, 11.0);
        }
        Self::resolve_length_pt(self.style_chain().get(TextElem::size).0, 11.0)
    }

    pub(crate) fn extract_page_setup(
        &mut self,
        page_index: usize,
        page_nodes: &[TreeNode],
    ) -> PageSetupIr {
        self.current_page_index = page_index;
        let mut setup = PageSetupIr::default();
        if let Some(first_page) = self.compiled.document.pages().get(page_index) {
            let size = first_page.frame.size();
            setup.width_pt = size.x.to_pt();
            setup.height_pt = size.y.to_pt();
            setup.fill = first_page
                .fill
                .clone()
                .custom()
                .and_then(|p| p.as_ref().and_then(paint_to_hex));

            if let Some(Numbering::Pattern(ref pat)) = first_page.numbering
                && let Some((_, system)) = pat.pieces.first()
            {
                let mut single = pat.clone();
                single.pieces = [(Default::default(), *system)].into_iter().collect();
                single.suffix = Default::default();
                setup.page_number_format = match single.apply(None, &[1]).unwrap_or_default().as_str() {
                    "1" => Some(PageNumberFormatIr::Arabic),
                    "i" => Some(PageNumberFormatIr::LowerRoman),
                    "I" => Some(PageNumberFormatIr::UpperRoman),
                    "a" => Some(PageNumberFormatIr::LowerAlpha),
                    "A" => Some(PageNumberFormatIr::UpperAlpha),
                    _ => None,
                };
            }

            setup.columns = self.style_chain().get(PageElem::columns).get();
            self.layout.page_columns = setup.columns;
            if setup.columns > 1 {
                self.layout.active_columns = (setup.columns, 18.0);
            }

            let base_font_pt = self.page_root_font_size_pt(page_index);
            let chain = self.style_chain();
            let cfg_width_pt = match chain.get(PageElem::width) {
                Smart::Custom(len) => Some(Self::resolve_length_pt(len, base_font_pt)),
                Smart::Auto => None,
            };
            let cfg_height_pt = match chain.get(PageElem::height) {
                Smart::Custom(len) => Some(Self::resolve_length_pt(len, base_font_pt)),
                Smart::Auto => None,
            };
            let min_dim_pt = match (cfg_width_pt, cfg_height_pt) {
                (Some(w), Some(h)) if w.is_finite() && h.is_finite() => w.min(h),
                _ => typst::layout::Paper::A4.width().to_pt(),
            };
            let default_margin_pt = (2.5 / 21.0) * min_dim_pt;

            let margin_cfg = chain.get(PageElem::margin);
            let mut rel_axis_x = cfg_width_pt.filter(|v| v.is_finite());
            let mut rel_axis_y = cfg_height_pt.filter(|v| v.is_finite());
            if chain.get(PageElem::flipped) {
                std::mem::swap(&mut rel_axis_x, &mut rel_axis_y);
            }
            let resolve_side = |side: Option<Smart<typst::layout::Rel<typst::layout::Length>>>,
                                axis_pt: Option<f64>|
             -> Option<f64> {
                match side {
                    Some(Smart::Custom(rel)) => {
                        let abs_pt = Self::resolve_length_pt(rel.abs, base_font_pt);
                        let rel_pt = axis_pt.map_or(0.0, |whole| rel.rel.get() * whole);
                        Some((abs_pt + rel_pt).max(0.0))
                    }
                    _ => None,
                }
            };

            let (raw_left, raw_right, cfg_top, cfg_bottom, two_sided) = match margin_cfg {
                Smart::Custom(m) => (
                    resolve_side(m.sides.left, rel_axis_x),
                    resolve_side(m.sides.right, rel_axis_x),
                    resolve_side(m.sides.top, rel_axis_y),
                    resolve_side(m.sides.bottom, rel_axis_y),
                    m.two_sided.unwrap_or(false),
                ),
                Smart::Auto => (None, None, None, None, false),
            };

            let mut left_pt = raw_left.unwrap_or(default_margin_pt);
            let mut right_pt = raw_right.unwrap_or(default_margin_pt);
            if two_sided {
                setup.mirror_margins = true;
                let binding = match chain.get(PageElem::binding) {
                    Smart::Custom(b) => b,
                    Smart::Auto => {
                        if chain.resolve(TextElem::dir) == Dir::RTL {
                            typst::layout::Binding::Right
                        } else {
                            typst::layout::Binding::Left
                        }
                    }
                };
                if binding == typst::layout::Binding::Right {
                    std::mem::swap(&mut left_pt, &mut right_pt);
                }
            }

            setup.margin_left_pt = left_pt;
            setup.margin_right_pt = right_pt;
            setup.margin_top_pt = cfg_top.unwrap_or(default_margin_pt);
            setup.margin_bottom_pt = cfg_bottom.unwrap_or(default_margin_pt);

            let (_, style_va) =
                Self::alignment_to_ir(Smart::Custom(chain.get(AlignElem::alignment)));

            self.layout.content_left_pt = setup.margin_left_pt;
            self.layout.content_top_pt = setup.margin_top_pt;
            self.layout.content_right_pt =
                (setup.width_pt - setup.margin_right_pt).max(setup.margin_left_pt + 36.0);
            self.layout.content_bottom_pt =
                (setup.height_pt - setup.margin_bottom_pt).max(setup.margin_top_pt + 36.0);
            self.layout.page_width_pt = setup.width_pt;
            self.layout.mirror_margins = setup.mirror_margins;

            setup.v_align = if style_va != VAlignIr::Top {
                style_va
            } else {
                self.infer_page_body_valign(page_nodes)
            };

            for node in page_nodes {
                self.collect_header_footer_artifacts(
                    node,
                    setup.margin_top_pt,
                    setup.margin_bottom_pt,
                    &mut setup.header,
                    &mut setup.footer,
                );
            }
            self.zero_header_footer_paragraph_spacing(&mut setup.header);
            self.zero_header_footer_paragraph_spacing(&mut setup.footer);

            let header_bounds = (!setup.header.is_empty())
                .then(|| {
                    self.find_artifact_content_bounds(
                        page_nodes,
                        Point::zero(),
                        ArtifactKind::Header,
                    )
                })
                .flatten();
            let footer_bounds = (!setup.footer.is_empty())
                .then(|| {
                    self.find_artifact_content_bounds(
                        page_nodes,
                        Point::zero(),
                        ArtifactKind::Footer,
                    )
                })
                .flatten();

            if let Some((vis_min_x, _, _, _)) = header_bounds {
                Self::reconcile_furniture_left_indent(
                    &mut setup.header,
                    vis_min_x,
                    setup.margin_left_pt,
                );
            }
            if let Some((vis_min_x, _, _, _)) = footer_bounds {
                Self::reconcile_furniture_left_indent(
                    &mut setup.footer,
                    vis_min_x,
                    setup.margin_left_pt,
                );
            }

            setup.header_margin_pt = header_bounds
                .map(|(_, min_y, _, _)| min_y.clamp(0.0, (setup.margin_top_pt - 4.0).max(0.0)))
                .unwrap_or_else(|| {
                    if setup.margin_top_pt < 48.0 {
                        (setup.margin_top_pt * 0.5).clamp(0.0, setup.margin_top_pt)
                    } else {
                        (setup.margin_top_pt * 0.58).max(28.0).min(setup.margin_top_pt)
                    }
                });
            setup.footer_margin_pt = footer_bounds
                .map(|(_, _, _, max_y)| {
                    let dist_bottom = (setup.height_pt - max_y).max(0.0);
                    dist_bottom.clamp(0.0, (setup.margin_bottom_pt - 4.0).max(0.0))
                })
                .unwrap_or_else(|| {
                    if setup.margin_bottom_pt < 48.0 {
                        (setup.margin_bottom_pt * 0.5).clamp(0.0, setup.margin_bottom_pt)
                    } else {
                        (setup.margin_bottom_pt * 0.58)
                            .max(28.0)
                            .min(setup.margin_bottom_pt)
                    }
                });
        }
        setup
    }

    /// Detect page-level vertical alignment when a slide/section body uses either an explicit
    /// `AlignElem` wrapper (`#align(horizon)[...]`) or a scoped `#set align(horizon)` / `bottom`
    /// rule backed by laid-out vertical slack on the section's first page.
    fn infer_page_body_valign(&self, page_nodes: &[TreeNode]) -> VAlignIr {
        let mut visible_roots: Vec<TreeNode> = Vec::new();
        for node in page_nodes {
            if let TreeNode::Element { elem, .. } = node {
                if elem.is::<typst::layout::PagebreakElem>() {
                    if !visible_roots.is_empty() {
                        break;
                    }
                    continue;
                }
                if Self::is_page_furniture_elem(elem)
                    || elem.is::<typst::layout::ColbreakElem>()
                    || elem.is::<typst::layout::HideElem>()
                {
                    continue;
                }
            }
            let (_, _, w, h) = Self::estimate_nodes_bbox(std::slice::from_ref(node));
            if w > 0.1 || h > 0.1 {
                visible_roots.push(node.clone());
            }
        }
        if visible_roots.is_empty() {
            return VAlignIr::Top;
        }
        let all_placed_roots = visible_roots.iter().all(|n| {
            let mut cur = n;
            loop {
                match cur {
                    TreeNode::Element { elem, children, .. } => {
                        if elem.is::<PlaceElem>() {
                            return true;
                        }
                        if (elem.is::<BlockElem>()
                            || elem.is::<AlignElem>()
                            || elem.is::<PadElem>()
                            || elem.elem().name() == "context")
                            && children.len() == 1
                        {
                            cur = &children[0];
                            continue;
                        }
                        return false;
                    }
                    TreeNode::Group { children, .. } if children.len() == 1 => {
                        cur = &children[0];
                    }
                    _ => return false,
                }
            }
        });
        if all_placed_roots {
            return VAlignIr::Top;
        }
        if visible_roots.len() == 1 {
            let mut cur = &visible_roots[0];
            loop {
                match cur {
                    TreeNode::Element {
                        elem,
                        loc,
                        children,
                        ..
                    } => {
                        if let Some(al) = elem.to_packed::<AlignElem>() {
                            let ch = self.scoped_style_chain(Some(*loc));
                            let (_, va) = Self::alignment_to_ir(Smart::Custom(al.alignment.get(ch)));
                            if va != VAlignIr::Top {
                                return va;
                            }
                        }
                        let is_transparent_wrapper = elem.is::<PadElem>()
                            || elem.is::<BlockElem>()
                            || elem.elem().name() == "context";
                        if is_transparent_wrapper && children.len() == 1 {
                            cur = &children[0];
                            continue;
                        }
                        break;
                    }
                    TreeNode::Group { children, .. } if children.len() == 1 => {
                        cur = &children[0];
                    }
                    _ => break,
                }
            }
        }

        // Fallback for `#set align(horizon)` / `#set align(bottom)` scopes (e.g. Touying
        // `#title-slide`, `#new-section-slide`, `#focus-slide`): check the style chain on
        // the first page's visible elements and verify symmetric/bottom slack in the frame.
        let scoped_va = self.find_first_scoped_valign(&visible_roots);
        if scoped_va != VAlignIr::Top {
            let frags = self.collect_page_fragments(&visible_roots);
            if let Some(first_p) = frags.iter().map(|f| f.page_idx).min() {
                let min_top = frags
                    .iter()
                    .filter(|f| f.page_idx == first_p)
                    .map(|f| f.top_y_pt)
                    .fold(f64::INFINITY, f64::min);
                let max_bot = frags
                    .iter()
                    .filter(|f| f.page_idx == first_p)
                    .map(|f| f.top_y_pt + f.height_pt)
                    .fold(f64::NEG_INFINITY, f64::max);
                if min_top.is_finite() && max_bot.is_finite() {
                    let top_slack = (min_top - self.layout.content_top_pt).max(0.0);
                    let bot_slack = (self.layout.content_bottom_pt - max_bot).max(0.0);
                    match scoped_va {
                        VAlignIr::Center
                            if top_slack > 12.0 && (top_slack - bot_slack).abs() <= 24.0 =>
                        {
                            return VAlignIr::Center;
                        }
                        VAlignIr::Bottom if top_slack > 24.0 && bot_slack <= 18.0 => {
                            return VAlignIr::Bottom;
                        }
                        _ => {}
                    }
                }
            }
        }
        VAlignIr::Top
    }

    fn find_first_scoped_valign(&self, nodes: &[TreeNode]) -> VAlignIr {
        for node in nodes {
            match node {
                TreeNode::Element {
                    elem,
                    loc,
                    children,
                    ..
                } => {
                    if Self::is_page_furniture_elem(elem)
                        || elem.is::<typst::layout::HideElem>()
                        || elem.is::<PlaceElem>()
                        || elem.is::<TableElem>()
                        || elem.is::<GridElem>()
                        || elem.is::<TableCell>()
                        || elem.is::<GridCell>()
                    {
                        continue;
                    }
                    let ch = self.scoped_style_chain(Some(*loc));
                    let (_, va) = Self::alignment_to_ir(Smart::Custom(ch.get(AlignElem::alignment)));
                    if va != VAlignIr::Top {
                        return va;
                    }
                    let inner = self.find_first_scoped_valign(children);
                    if inner != VAlignIr::Top {
                        return inner;
                    }
                }
                TreeNode::Group { children, .. } => {
                    let inner = self.find_first_scoped_valign(children);
                    if inner != VAlignIr::Top {
                        return inner;
                    }
                }
                _ => {}
            }
        }
        VAlignIr::Top
    }
}

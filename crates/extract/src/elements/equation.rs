//! `equation` -> `EquationIr` (pure Typst math AST + `EquationPdfMetricsIr`).

use std::collections::HashSet;

use typst::foundations::Packed;
use typst::introspection::Location;
use typst::layout::{
    AlignElem, BlockElem, GridCell, GridElem, HAlignment, OuterHAlignment, PadElem, Point,
};
use typst::math::EquationElem;
use typst::model::Numbering;
use typst::pdf::{PdfMarkerTag, PdfMarkerTagKind};
use typst::syntax::{FileId, Span};

use crate::ExtractorContext;
use crate::frame_tree::TreeNode;
use crate::inline::ActiveInlineState;
use crate::math::{EquationFonts, extract_equation_math_nodes};
use ir::{EquationIr, EquationLayoutMetricsIr, HAlignIr, SemanticRoleIr, TextRunIr};

#[derive(Default)]
struct EquationTypography {
    number: Vec<TextRunIr>,
    fonts: EquationFonts,
    context_font_size_pt: f64,
    max_glyph_pt: Option<f64>,
    min_glyph_pt: Option<f64>,
    math_font: Option<String>,
    cjk_font: Option<String>,
}

struct LocatedEquationNumber {
    text: String,
    runs: Vec<TextRunIr>,
    excluded_nodes: HashSet<usize>,
}

struct LeafEqText {
    node_ptr: usize,
    abs_x_start: f64,
    abs_x_end: f64,
    run: TextRunIr,
    all_spans_differ_from_eq_file: bool,
}

impl<'a> ExtractorContext<'a> {
    fn find_nested_block_equation<'b>(
        &self,
        nodes: &'b [TreeNode],
    ) -> Option<(&'b Packed<EquationElem>, Location, &'b [TreeNode])> {
        for node in nodes {
            match node {
                TreeNode::Element {
                    elem,
                    loc,
                    children,
                    ..
                } => {
                    if let Some(inner_eq) = elem.to_packed::<EquationElem>() {
                        let ch = self.scoped_style_chain(Some(*loc));
                        if inner_eq.block.get(ch) {
                            return Some((inner_eq, *loc, children.as_slice()));
                        }
                    }
                    if elem.is::<GridElem>()
                        || elem.is::<GridCell>()
                        || elem.is::<BlockElem>()
                        || elem.is::<AlignElem>()
                        || elem.is::<PadElem>()
                        || elem.elem().name() == "context"
                        || elem.is::<PdfMarkerTag>()
                    {
                        if let Some(found) = self.find_nested_block_equation(children) {
                            return Some(found);
                        }
                    }
                }
                TreeNode::Group { children, .. } => {
                    if let Some(found) = self.find_nested_block_equation(children) {
                        return Some(found);
                    }
                }
                _ => {}
            }
        }
        None
    }

    fn has_nested_left_align(&self, nodes: &[TreeNode]) -> bool {
        for node in nodes {
            match node {
                TreeNode::Element {
                    elem,
                    loc,
                    children,
                    ..
                } => {
                    if elem.is::<GridElem>()
                        || elem.is::<GridCell>()
                        || elem.is::<BlockElem>()
                        || elem.is::<AlignElem>()
                        || elem.is::<PadElem>()
                    {
                        if self
                            .scoped_style_chain(Some(*loc))
                            .get(AlignElem::alignment)
                            .x()
                            == Some(HAlignment::Left)
                        {
                            return true;
                        }
                    }
                    if elem.is::<EquationElem>()
                        || elem.is::<GridElem>()
                        || elem.is::<GridCell>()
                        || elem.is::<BlockElem>()
                        || elem.is::<AlignElem>()
                        || elem.is::<PadElem>()
                        || elem.elem().name() == "context"
                        || elem.is::<PdfMarkerTag>()
                    {
                        if self.has_nested_left_align(children) {
                            return true;
                        }
                    }
                }
                TreeNode::Group { children, .. } => {
                    if self.has_nested_left_align(children) {
                        return true;
                    }
                }
                _ => {}
            }
        }
        false
    }

    pub(crate) fn extract_equation(
        &mut self,
        eq: &Packed<EquationElem>,
        loc: Location,
        children: &[TreeNode],
    ) -> EquationIr {
        let outer_chain = self.scoped_style_chain(Some(loc));
        let outer_is_block = eq.block.get(outer_chain);
        let nested_inner = if outer_is_block {
            self.find_nested_block_equation(children)
        } else {
            None
        };
        let (target_eq, _target_loc, target_children, target_chain) =
            if let Some((inner_eq, inner_loc, inner_children)) = nested_inner {
                (
                    inner_eq,
                    inner_loc,
                    inner_children,
                    self.scoped_style_chain(Some(inner_loc)),
                )
            } else {
                (eq, loc, children, outer_chain)
            };

        let is_block = outer_is_block;
        let cfg_numbering = target_eq.numbering.get_cloned(target_chain);
        let number_span = (is_block && cfg_numbering.is_some() && !target_eq.span().is_detached())
            .then_some(target_eq.span());
        let number_align_x = target_eq
            .number_align
            .get(target_chain)
            .x()
            .unwrap_or(OuterHAlignment::End);
        let eq_file_id = eq.span().id().or_else(|| target_eq.span().id());
        let located_number = if is_block {
            Self::locate_equation_number(
                target_children,
                number_span,
                eq_file_id,
                number_align_x,
                cfg_numbering.is_some(),
            )
        } else {
            None
        };
        let empty_excluded = HashSet::new();
        let excluded_nodes = located_number
            .as_ref()
            .map_or(&empty_excluded, |loc_num| &loc_num.excluded_nodes);
        let mut typo =
            Self::resolve_equation_typography(target_children, target_chain, excluded_nodes);
        if let Some(ref loc_num) = located_number {
            typo.number = loc_num.runs.clone();
        }
        let measured_bbox = Self::measure_equation_bbox(
            target_children,
            is_block,
            typo.max_glyph_pt.unwrap_or(typo.context_font_size_pt),
            excluded_nodes,
        );

        let body = extract_equation_math_nodes(
            self.compiled,
            self.world,
            target_eq,
            target_chain,
            Some(typo.context_font_size_pt),
            typo.math_font.as_deref(),
            typo.cjk_font.as_deref(),
            &typo.fonts,
        );
        let max_available_width_pt = Some(self.current_available_width_pt().max(60.0));

        let layout_metrics = EquationLayoutMetricsIr::from_bbox(
            measured_bbox,
            typo.context_font_size_pt,
            typo.max_glyph_pt,
            typo.min_glyph_pt,
            max_available_width_pt,
        );

        let base_font_pt = match (typo.max_glyph_pt, is_block) {
            (Some(max_g), false)
                if (max_g / typo.context_font_size_pt.max(6.0) - 0.70).abs() < 0.09 =>
            {
                typo.context_font_size_pt
            }
            (Some(max_g), _) => max_g,
            (None, _) => typo.context_font_size_pt,
        };

        let source_text = self
            .compiled
            .source_snippet(self.world, eq.span())
            .unwrap_or_else(|| target_eq.body.plain_text().to_string());
        let bookmark = nested_inner
            .and_then(|(_, iloc, _)| self.anchors.bookmarks.get(&iloc).cloned())
            .or_else(|| self.anchors.bookmarks.get(&loc).cloned());

        let (align, left_indent_pt) = if is_block {
            let is_explicit_left = target_chain.get(AlignElem::alignment).x()
                == Some(HAlignment::Left)
                || outer_chain.get(AlignElem::alignment).x() == Some(HAlignment::Left)
                || Self::find_explicit_align_elem(children) == Some(HAlignIr::Left)
                || self.has_nested_left_align(children);
            if is_explicit_left {
                let left_ref = self
                    .scope
                    .active_group_bounds_pt
                    .map_or(self.layout.content_left_pt, |(l, _)| l);
                let avail_w = self.current_available_width_pt().max(60.0);
                let min_eq_x = Self::measure_equation_min_x(
                    target_children,
                    typo.max_glyph_pt.unwrap_or(typo.context_font_size_pt),
                    excluded_nodes,
                );
                let indent = min_eq_x
                    .map_or(0.0, |mx| (mx - left_ref).clamp(0.0, avail_w * 0.5));
                (HAlignIr::Left, if indent >= 2.0 { indent } else { 0.0 })
            } else {
                (HAlignIr::Center, 0.0)
            }
        } else {
            (HAlignIr::Center, 0.0)
        };

        // Extract resolved equation number (e.g. `(1)`, `(4.1)`) from laid-out `children`
        // or from the active `#set math.equation(numbering: ...)` pattern.
        let mut numbering_runs = typo.number;
        let numbering_text = if is_block {
            if let Some(loc_num) = located_number {
                numbering_runs = loc_num.runs;
                self.anchors.next_equation_number += 1;
                Some(loc_num.text)
            } else if let Some(numbering) = cfg_numbering {
                let n = self.anchors.next_equation_number as u64;
                self.anchors.next_equation_number += 1;
                match numbering {
                    Numbering::Pattern(pat) => pat
                        .apply(None, &[n])
                        .ok()
                        .map(|s| s.to_string())
                        .or_else(|| Some(format!("({n})"))),
                    Numbering::Func(_) => Some(format!("({n})")),
                }
            } else {
                None
            }
        } else {
            None
        };

        if self.fonts.math_font_family.is_none() {
            self.fonts.math_font_family.clone_from(&typo.math_font);
        }

        let id = self.alloc_node_with_fragments(
            eq.span(),
            Some(loc),
            Some(SemanticRoleIr::Equation {
                is_block,
                numbering: numbering_text.clone(),
            }),
            children,
        );

        EquationIr {
            id,
            is_block,
            body,
            source_text,
            numbering_text,
            numbering_runs,
            math_font_family: typo.math_font,
            bookmark,
            font_size_pt: Some((base_font_pt * 2.0).round() / 2.0),
            align,
            left_indent_pt,
            layout_metrics,
        }
    }

    fn resolve_equation_typography(
        nodes: &[TreeNode],
        chain: typst::foundations::StyleChain,
        excluded_nodes: &HashSet<usize>,
    ) -> EquationTypography {
        let mut typo = EquationTypography {
            context_font_size_pt: Self::resolve_length_pt(
                chain.get(typst::text::TextElem::size).0,
                11.0,
            ),
            ..Default::default()
        };
        Self::scan_equation_text_nodes(nodes, &mut typo, excluded_nodes);
        if typo.cjk_font.is_none() {
            typo.cjk_font = chain
                .get_ref(typst::text::TextElem::font)
                .into_iter()
                .find(|fam| crate::fonts::is_cjk_font_family(fam.as_str()))
                .map(|fam| fam.as_str().to_string());
        }
        typo
    }

    fn scan_equation_text_nodes(
        nodes: &[TreeNode],
        typo: &mut EquationTypography,
        excluded_nodes: &HashSet<usize>,
    ) {
        for node in nodes {
            if excluded_nodes.contains(&(node as *const TreeNode as usize)) {
                continue;
            }
            match node {
                TreeNode::Text { text, .. } => {
                    if text.text.trim().is_empty() {
                        continue;
                    }
                    let sz = text.size.to_pt();
                    if sz > 1.0 {
                        let sz = (sz * 10.0).round() / 10.0;
                        typo.max_glyph_pt = Some(typo.max_glyph_pt.map_or(sz, |max| sz.max(max)));
                        typo.min_glyph_pt = Some(typo.min_glyph_pt.map_or(sz, |min| sz.min(min)));
                    }
                    let family = text.font.info().family.as_str();
                    if typo.cjk_font.is_none()
                        && (text.text.chars().any(ir::is_cjk_char)
                            || crate::fonts::is_cjk_font_family(family))
                    {
                        typo.cjk_font = Some(family.to_owned());
                    }
                    let math = typo.fonts.record(text);
                    if typo.math_font.is_none() {
                        typo.math_font = math;
                    }
                }
                TreeNode::Group { children, .. } => {
                    Self::scan_equation_text_nodes(children, typo, excluded_nodes);
                }
                TreeNode::Element { elem, children, .. } => {
                    if let Some(marker) = elem.to_packed::<PdfMarkerTag>()
                        && matches!(marker.kind, PdfMarkerTagKind::Label)
                    {
                        continue;
                    }
                    Self::scan_equation_text_nodes(children, typo, excluded_nodes);
                }
                _ => {}
            }
        }
    }

    fn measure_equation_min_x(
        nodes: &[TreeNode],
        ref_font_pt: f64,
        excluded_nodes: &HashSet<usize>,
    ) -> Option<f64> {
        let mut min_x = f64::INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        let mut first_page_idx: Option<usize> = None;
        let mut last_text_pos: Option<(f64, f64)> = None;
        let mut wrapped_inline = false;

        Self::accumulate_equation_bbox(
            nodes,
            Point::zero(),
            true,
            ref_font_pt.max(6.0),
            excluded_nodes,
            &mut first_page_idx,
            &mut last_text_pos,
            &mut wrapped_inline,
            &mut min_x,
            &mut min_y,
            &mut max_x,
            &mut max_y,
        );
        min_x.is_finite().then_some(min_x)
    }

    /// Measure the tight bounding box `(width_pt, height_pt)` of an equation from its
    /// laid-out `TreeNode`s, excluding equation numbering labels and detecting line-wrapped
    /// inline equations.
    fn measure_equation_bbox(
        nodes: &[TreeNode],
        is_block: bool,
        ref_font_pt: f64,
        excluded_nodes: &HashSet<usize>,
    ) -> Option<(f64, f64)> {
        let mut min_x = f64::INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        let mut first_page_idx: Option<usize> = None;
        let mut last_text_pos: Option<(f64, f64)> = None;
        let mut wrapped_inline = false;

        Self::accumulate_equation_bbox(
            nodes,
            Point::zero(),
            is_block,
            ref_font_pt.max(6.0),
            excluded_nodes,
            &mut first_page_idx,
            &mut last_text_pos,
            &mut wrapped_inline,
            &mut min_x,
            &mut min_y,
            &mut max_x,
            &mut max_y,
        );

        if wrapped_inline || !min_x.is_finite() || !max_x.is_finite() {
            return None;
        }
        let w = (max_x - min_x).max(0.0);
        let h = (max_y - min_y).max(0.0);
        if w > 0.5 && h > 0.5 {
            Some(((w * 100.0).round() / 100.0, (h * 100.0).round() / 100.0))
        } else {
            None
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn accumulate_equation_bbox(
        nodes: &[TreeNode],
        offset: Point,
        is_block: bool,
        ref_font_pt: f64,
        excluded_nodes: &HashSet<usize>,
        first_page_idx: &mut Option<usize>,
        last_text_pos: &mut Option<(f64, f64)>,
        wrapped_inline: &mut bool,
        min_x: &mut f64,
        min_y: &mut f64,
        max_x: &mut f64,
        max_y: &mut f64,
    ) {
        for node in nodes {
            if excluded_nodes.contains(&(node as *const TreeNode as usize)) {
                continue;
            }
            match node {
                TreeNode::Text { text, pos, .. } => {
                    if text.text.trim().is_empty() {
                        continue;
                    }
                    let x = (offset.x + pos.x).to_pt();
                    let raw_y = (offset.y + pos.y).to_pt().max(0.0);
                    let page_idx = (raw_y / 10000.0).floor() as usize;
                    let page = *first_page_idx.get_or_insert(page_idx);
                    if page_idx != page {
                        continue;
                    }
                    let baseline_y = raw_y - page_idx as f64 * 10000.0;
                    if !is_block
                        && let Some((prev_x, prev_y)) = *last_text_pos
                        && baseline_y > prev_y + ref_font_pt * 0.95
                        && x < prev_x - 15.0
                    {
                        *wrapped_inline = true;
                    }
                    *last_text_pos = Some((x, baseline_y));

                    let sz = text.size.to_pt();
                    let y_top = baseline_y - sz * 0.78;
                    let y_bot = baseline_y + sz * 0.22;
                    *min_x = min_x.min(x);
                    *min_y = min_y.min(y_top);
                    *max_x = max_x.max(x + text.width().to_pt());
                    *max_y = max_y.max(y_bot);
                }
                TreeNode::Shape { shape, pos, .. } => {
                    let b = shape.geometry.bbox(None);
                    let x1 = (offset.x + pos.x + b.min.x).to_pt();
                    let x2 = (offset.x + pos.x + b.max.x).to_pt();
                    let raw_y1 = (offset.y + pos.y + b.min.y).to_pt().max(0.0);
                    let raw_y2 = (offset.y + pos.y + b.max.y).to_pt().max(0.0);
                    let page_idx = (raw_y1 / 10000.0).floor() as usize;
                    let page = *first_page_idx.get_or_insert(page_idx);
                    if page_idx != page {
                        continue;
                    }
                    let y1 = raw_y1 - page_idx as f64 * 10000.0;
                    let y2 = raw_y2 - page_idx as f64 * 10000.0;
                    *min_x = min_x.min(x1.min(x2));
                    *min_y = min_y.min(y1.min(y2));
                    *max_x = max_x.max(x1.max(x2));
                    *max_y = max_y.max(y1.max(y2));
                }
                TreeNode::Group {
                    group,
                    pos,
                    children,
                } => {
                    let next_offset =
                        offset + *pos + Point::new(group.transform.tx, group.transform.ty);
                    if !children.is_empty() {
                        Self::accumulate_equation_bbox(
                            children,
                            next_offset,
                            is_block,
                            ref_font_pt,
                            excluded_nodes,
                            first_page_idx,
                            last_text_pos,
                            wrapped_inline,
                            min_x,
                            min_y,
                            max_x,
                            max_y,
                        );
                    } else {
                        let gsz = group.frame.size();
                        if gsz.x.to_pt() > 0.0 && gsz.y.to_pt() > 0.0 {
                            let gx = next_offset.x.to_pt();
                            let raw_gy = next_offset.y.to_pt().max(0.0);
                            let page_idx = (raw_gy / 10000.0).floor() as usize;
                            let page = *first_page_idx.get_or_insert(page_idx);
                            if page_idx == page {
                                let gy = raw_gy - page_idx as f64 * 10000.0;
                                *min_x = min_x.min(gx);
                                *min_y = min_y.min(gy);
                                *max_x = max_x.max(gx + gsz.x.to_pt());
                                *max_y = max_y.max(gy + gsz.y.to_pt());
                            }
                        }
                    }
                }
                TreeNode::Element { elem, children, .. } => {
                    if let Some(marker) = elem.to_packed::<PdfMarkerTag>()
                        && matches!(marker.kind, PdfMarkerTagKind::Label)
                    {
                        continue;
                    }
                    Self::accumulate_equation_bbox(
                        children,
                        offset,
                        is_block,
                        ref_font_pt,
                        excluded_nodes,
                        first_page_idx,
                        last_text_pos,
                        wrapped_inline,
                        min_x,
                        min_y,
                        max_x,
                        max_y,
                    );
                }
                _ => {}
            }
        }
    }

    fn equation_number_run(text: &typst::text::TextItem) -> Option<TextRunIr> {
        let mut run = Self::text_item_to_run(text, &ActiveInlineState::default());
        run.text = run.text.replace('\u{2060}', "");
        if let Some(family) = crate::fonts::math_family(&text.font) {
            run.font_family = Some(family);
        }
        (!run.text.is_empty()).then_some(run)
    }

    /// Locate a block equation's laid-out numbering label and return its text, runs, and
    /// excluded `TreeNode` pointers so typography and bbox measurements ignore the label.
    fn locate_equation_number(
        nodes: &[TreeNode],
        number_span: Option<Span>,
        eq_file_id: Option<FileId>,
        number_align_x: OuterHAlignment,
        has_cfg_numbering: bool,
    ) -> Option<LocatedEquationNumber> {
        // Priority 1: `PdfMarkerTag(Label)` subtree if present.
        fn collect_all_runs(
            nodes: &[TreeNode],
            runs: &mut Vec<TextRunIr>,
            excluded: &mut HashSet<usize>,
        ) {
            for node in nodes {
                match node {
                    TreeNode::Text { text, .. } => {
                        excluded.insert(node as *const TreeNode as usize);
                        if let Some(run) = ExtractorContext::equation_number_run(text) {
                            runs.push(run);
                        }
                    }
                    TreeNode::Group { children, .. } | TreeNode::Element { children, .. } => {
                        collect_all_runs(children, runs, excluded);
                    }
                    _ => {}
                }
            }
        }
        fn find_pdf_label(nodes: &[TreeNode]) -> Option<LocatedEquationNumber> {
            for node in nodes {
                match node {
                    TreeNode::Element { elem, children, .. } => {
                        if let Some(marker) = elem.to_packed::<PdfMarkerTag>()
                            && matches!(marker.kind, PdfMarkerTagKind::Label)
                        {
                            let mut runs = Vec::new();
                            let mut excluded = HashSet::new();
                            excluded.insert(node as *const TreeNode as usize);
                            collect_all_runs(children, &mut runs, &mut excluded);
                            let joined: String = runs.iter().map(|r| r.text.as_str()).collect();
                            let trimmed = joined.trim();
                            if !trimmed.is_empty() {
                                return Some(LocatedEquationNumber {
                                    text: trimmed.to_string(),
                                    runs,
                                    excluded_nodes: excluded,
                                });
                            }
                        }
                        if let Some(found) = find_pdf_label(children) {
                            return Some(found);
                        }
                    }
                    TreeNode::Group { children, .. } => {
                        if let Some(found) = find_pdf_label(children) {
                            return Some(found);
                        }
                    }
                    _ => {}
                }
            }
            None
        }
        if let Some(found) = find_pdf_label(nodes) {
            return Some(found);
        }

        // Priority 2: Text runs whose glyphs match `number_span` (`g.span.0 == eq.span()`).
        if let Some(span) = number_span {
            fn collect_span_runs(
                nodes: &[TreeNode],
                span: Span,
                runs: &mut Vec<TextRunIr>,
                excluded: &mut HashSet<usize>,
            ) {
                for node in nodes {
                    match node {
                        TreeNode::Text { text, .. } => {
                            if !text.glyphs.is_empty()
                                && text.glyphs.iter().all(|g| g.span.0 == span)
                            {
                                excluded.insert(node as *const TreeNode as usize);
                                if let Some(run) = ExtractorContext::equation_number_run(text) {
                                    runs.push(run);
                                }
                            }
                        }
                        TreeNode::Element { elem, children, .. } => {
                            if elem
                                .to_packed::<PdfMarkerTag>()
                                .is_some_and(|m| matches!(m.kind, PdfMarkerTagKind::Label))
                            {
                                continue;
                            }
                            collect_span_runs(children, span, runs, excluded);
                        }
                        TreeNode::Group { children, .. } => {
                            collect_span_runs(children, span, runs, excluded);
                        }
                        _ => {}
                    }
                }
            }
            let mut runs = Vec::new();
            let mut excluded = HashSet::new();
            collect_span_runs(nodes, span, &mut runs, &mut excluded);
            let joined: String = runs.iter().map(|r| r.text.as_str()).collect();
            let trimmed = joined.trim();
            if !trimmed.is_empty() {
                return Some(LocatedEquationNumber {
                    text: trimmed.to_string(),
                    runs,
                    excluded_nodes: excluded,
                });
            }
        }

        // Priority 3: Horizontal edge clustering with accumulated offsets for `Numbering::Func`
        // closures from templates or custom helpers.
        if !has_cfg_numbering {
            return None;
        }
        fn collect_leaves(
            nodes: &[TreeNode],
            offset: Point,
            eq_file_id: Option<FileId>,
            out: &mut Vec<LeafEqText>,
        ) {
            for node in nodes {
                match node {
                    TreeNode::Text { text, pos, .. } => {
                        if text.text.replace("\u{2060}", "").trim().is_empty() {
                            continue;
                        }
                        let Some(run) = ExtractorContext::equation_number_run(text) else {
                            continue;
                        };
                        let abs_x_start = (offset.x + pos.x).to_pt();
                        let abs_x_end = abs_x_start + text.width().to_pt().max(0.0);
                        let all_spans_differ_from_eq_file = eq_file_id.is_some_and(|eq_fid| {
                            !text.glyphs.is_empty()
                                && text
                                    .glyphs
                                    .iter()
                                    .all(|g| g.span.0.id().is_some_and(|gid| gid != eq_fid))
                        });
                        out.push(LeafEqText {
                            node_ptr: node as *const TreeNode as usize,
                            abs_x_start,
                            abs_x_end,
                            run,
                            all_spans_differ_from_eq_file,
                        });
                    }
                    TreeNode::Group {
                        group,
                        pos,
                        children,
                    } => {
                        let next_offset =
                            offset + *pos + Point::new(group.transform.tx, group.transform.ty);
                        collect_leaves(children, next_offset, eq_file_id, out);
                    }
                    TreeNode::Element { elem, children, .. } => {
                        if elem
                            .to_packed::<PdfMarkerTag>()
                            .is_some_and(|m| matches!(m.kind, PdfMarkerTagKind::Label))
                        {
                            continue;
                        }
                        collect_leaves(children, offset, eq_file_id, out);
                    }
                    _ => {}
                }
            }
        }

        let mut leaves = Vec::new();
        collect_leaves(nodes, Point::zero(), eq_file_id, &mut leaves);
        if leaves.is_empty() {
            return None;
        }
        leaves.sort_by(|a, b| {
            a.abs_x_start
                .total_cmp(&b.abs_x_start)
                .then_with(|| a.abs_x_end.total_cmp(&b.abs_x_end))
        });

        let mut clusters: Vec<Vec<LeafEqText>> = Vec::new();
        let mut cluster_max_end = 0.0_f64;
        for leaf in leaves {
            if let Some(cur) = clusters.last_mut() {
                let prev_differs = cur.last().is_some_and(|l| l.all_spans_differ_from_eq_file);
                let gap = leaf.abs_x_start - cluster_max_end;
                if gap >= 10.0
                    || (eq_file_id.is_some() && prev_differs != leaf.all_spans_differ_from_eq_file)
                {
                    cluster_max_end = leaf.abs_x_end;
                    clusters.push(vec![leaf]);
                } else {
                    cluster_max_end = cluster_max_end.max(leaf.abs_x_end);
                    cur.push(leaf);
                }
            } else {
                cluster_max_end = leaf.abs_x_end;
                clusters.push(vec![leaf]);
            }
        }

        let align_left = matches!(
            number_align_x,
            OuterHAlignment::Left | OuterHAlignment::Start
        );
        let edge = if align_left {
            clusters.first()?
        } else {
            clusters.last()?
        };
        let raw_edge_text: String = edge.iter().map(|l| l.run.text.as_str()).collect();
        let edge_text = raw_edge_text.replace('\u{2060}', "").trim().to_string();
        let distinct_file_cluster = eq_file_id.is_some()
            && !edge.is_empty()
            && edge.iter().all(|l| l.all_spans_differ_from_eq_file);
        if (clusters.len() >= 2 || distinct_file_cluster)
            && Self::looks_like_equation_number(&edge_text)
        {
            let excluded_nodes = edge.iter().map(|l| l.node_ptr).collect();
            let runs = edge.iter().map(|l| l.run.clone()).collect();
            return Some(LocatedEquationNumber {
                text: edge_text,
                runs,
                excluded_nodes,
            });
        }
        None
    }

    pub(crate) fn looks_like_equation_number(s: &str) -> bool {
        let char_len = s.chars().count();
        if !(2..=16).contains(&char_len) {
            return false;
        }
        let has_parens = (s.starts_with('(') && s.ends_with(')'))
            || (s.starts_with('[') && s.ends_with(']'))
            || (s.starts_with('（') && s.ends_with('）'))
            || (s.starts_with('【') && s.ends_with('】'));
        has_parens && s.chars().any(|c| c.is_ascii_alphanumeric())
    }
}

#[cfg(test)]
mod tests {
    use compiler::{TypstWorld, compile_world};
    use ir::BlockNode;

    use crate::extract_document_ir;

    #[test]
    fn custom_func_equation_numbering_extracts_label() {
        let src = r#"
#set page(width: 400pt, height: 200pt)
#set math.equation(numbering: n => "(4." + str(n) + ")")
$ E = m c^2 $
"#;
        let world = TypstWorld::from_str(src, None);
        let compiled = compile_world(&world).expect("compile");
        let doc = extract_document_ir(&compiled, &world);
        let eq = doc
            .blocks
            .iter()
            .find_map(|b| match b {
                BlockNode::EquationBlock(eq) => Some(eq),
                _ => None,
            })
            .expect("expected block equation");
        assert_eq!(eq.numbering_text.as_deref(), Some("(4.1)"));
        let joined: String = eq.numbering_runs.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(joined.trim(), "(4.1)");
    }

    #[test]
    fn external_template_func_numbering_fullwidth_and_left_aligned_excludes_label_from_bbox_and_font() {
        let tmpl = r#"
#let apply_eq(body) = {
  set math.equation(
    numbering: n => text(size: 20pt)[（4.#str(n)）],
    number-align: left,
  )
  body
}
"#;
        let main = r#"
#import "tmpl.typ": apply_eq
#set page(width: 400pt, height: 200pt)
#set text(size: 11pt)
#show: apply_eq
$ x + y = z $
"#;
        let world = TypstWorld::from_virtual_main("main.typ", main, None)
            .expect("virtual main")
            .with_virtual_only(true);
        world.add_virtual_file("tmpl.typ", tmpl).expect("add tmpl");
        let compiled = compile_world(&world).expect("compile");
        let doc = extract_document_ir(&compiled, &world);
        let eq = doc
            .blocks
            .iter()
            .find_map(|b| match b {
                BlockNode::EquationBlock(eq) => Some(eq),
                _ => None,
            })
            .expect("expected block equation");
        assert_eq!(eq.numbering_text.as_deref(), Some("（4.1）"));
        assert!(
            eq.font_size_pt.unwrap_or(0.0) < 15.0,
            "label 20pt font must not pollute equation font_size_pt: {:?}",
            eq.font_size_pt
        );
        let width_pt = match eq.layout_metrics {
            ir::EquationLayoutMetricsIr::Measured { width_pt, .. } => width_pt,
            ir::EquationLayoutMetricsIr::Unmeasured { .. } => panic!("expected Measured metrics"),
        };
        assert!(
            width_pt < 100.0,
            "left label must be excluded from equation bbox width_pt: {}",
            width_pt
        );
    }

    #[test]
    fn nested_i_figured_and_indented_grid_equation_preserves_number_and_left_indent() {
        let tmpl = r#"
#let i_fig(it) = {
  if not it.block or it.numbering != none { return it }
  let inner = math.equation(it.body, block: true, numbering: n => "(2." + str(n) + ")")
  [#inner #label("eqt:" + str(it.label))]
}
#let show_deg(it) = {
  if not it.block or it.numbering == none { return it }
  set align(left)
  grid(columns: (4em, 100% - 4em), h(4em), it)
}
"#;
        let main = r#"
#import "tmpl.typ": i_fig, show_deg
#set page(width: 400pt, height: 200pt, margin: 40pt)
#set text(size: 12pt)
#show math.equation.where(block: true): i_fig
#show math.equation.where(block: true): show_deg
$ alpha + beta = gamma $ <eqexample>
见式 @eqt:eqexample。
"#;
        let world = TypstWorld::from_virtual_main("main.typ", main, None)
            .expect("virtual main")
            .with_virtual_only(true);
        world.add_virtual_file("tmpl.typ", tmpl).expect("add tmpl");
        let compiled = compile_world(&world).expect("compile");
        let doc = extract_document_ir(&compiled, &world);
        let eq = doc
            .blocks
            .iter()
            .find_map(|b| match b {
                BlockNode::EquationBlock(eq) => Some(eq),
                _ => None,
            })
            .expect("expected block equation");
        assert_eq!(eq.numbering_text.as_deref(), Some("(2.1)"));
        assert_eq!(eq.align, ir::HAlignIr::Left);
        assert!(
            eq.left_indent_pt >= 40.0 && eq.left_indent_pt <= 56.0,
            "expected ~48pt (4em) left indent, got {}",
            eq.left_indent_pt
        );
    }
}

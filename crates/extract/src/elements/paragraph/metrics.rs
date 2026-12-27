//! Paragraph baseline line-spacing metrics and inline-shape line-context measurement.

use typst::foundations::StyleChain;
use typst::layout::Point;
use typst::text::{BottomEdge, TextElem, TopEdge};

use crate::ExtractorContext;
use crate::frame_tree::TreeNode;
use ir::{
    AdjacentTextLineIr, InlineBoxLineContextIr, InlineNode, NodeId, ParagraphLineMetricsIr,
    is_cjk_char,
};

impl<'a> ExtractorContext<'a> {
    /// Resolve an explicit length `text(top-edge: <length>)` (`pt`) when configured.
    pub(crate) fn explicit_text_top_edge_pt(chain: StyleChain<'_>, font_pt: f64) -> Option<f64> {
        let TopEdge::Length(top_len) = chain.get(TextElem::top_edge) else {
            return None;
        };
        let top_pt = Self::resolve_length_pt(top_len, font_pt).max(0.0);
        (top_pt >= 0.40 * font_pt).then_some(top_pt)
    }

    /// When a scope sets an explicit length `text(top-edge: ..., bottom-edge: ...)` (e.g.
    /// `top-edge: 0.86em, bottom-edge: 0.14em`), Typst's line box height + leading determines the
    /// exact baseline step `top_pt + bot_pt + leading_pt` even for 1-line paragraphs and TOC entries.
    pub(crate) fn explicit_text_edge_line_step_pt(
        chain: StyleChain<'_>,
        font_pt: f64,
        leading_pt: f64,
    ) -> Option<f64> {
        let top_pt = Self::explicit_text_top_edge_pt(chain, font_pt)?;
        let bot_pt = match chain.get(TextElem::bottom_edge) {
            BottomEdge::Length(bot_len) => (-Self::resolve_length_pt(bot_len, font_pt)).max(0.0),
            _ => 0.0,
        };
        Some(top_pt + bot_pt + leading_pt)
    }

    /// Find the first inner styled element location inside `nodes` that carries an explicit
    /// `text(top-edge: <length>)` (e.g. `SCOPE_STYLES_LABEL` or `LinkElem` inside an unstyled
    /// `#block { set text(top-edge: 14pt, bottom-edge: -4pt); link(...) }`).
    fn find_explicit_text_edge_loc(
        &self,
        nodes: &[TreeNode],
        font_pt: f64,
    ) -> Option<typst::introspection::Location> {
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
                        || elem.is::<typst::text::SubElem>()
                        || elem.is::<typst::text::SuperElem>()
                        || elem.is::<typst::model::FootnoteElem>()
                    {
                        continue;
                    }
                    if self.compiled.semantics.get(*loc).is_some() {
                        let ch = self.scoped_style_chain(Some(*loc));
                        if Self::explicit_text_top_edge_pt(ch, font_pt).is_some() {
                            return Some(*loc);
                        }
                    }
                    if let Some(found) = self.find_explicit_text_edge_loc(children, font_pt) {
                        return Some(found);
                    }
                }
                TreeNode::Group { children, .. } => {
                    if let Some(found) = self.find_explicit_text_edge_loc(children, font_pt) {
                        return Some(found);
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// Resolve `(explicit_top_edge_pt, explicit_line_step_pt)` for a paragraph or stray-inline
    /// block, checking inner scoped styles (e.g. `#block { set text(top-edge: 14pt); link(...) }`)
    /// before falling back to `base_loc`.
    pub(crate) fn resolve_explicit_text_edge_metrics(
        &self,
        nodes: &[TreeNode],
        base_loc: Option<typst::introspection::Location>,
        par_em_pt: f64,
        fallback_leading_pt: f64,
    ) -> (Option<f64>, Option<f64>) {
        if let Some(inner_loc) = self.find_explicit_text_edge_loc(nodes, par_em_pt) {
            let ch = self.scoped_style_chain(Some(inner_loc));
            let leading_pt =
                Self::resolve_length_pt(ch.get(typst::model::ParElem::leading), par_em_pt);
            return (
                Self::explicit_text_top_edge_pt(ch, par_em_pt),
                Self::explicit_text_edge_line_step_pt(ch, par_em_pt, leading_pt),
            );
        }
        let ch = self.scoped_style_chain(base_loc);
        (
            Self::explicit_text_top_edge_pt(ch, par_em_pt),
            Self::explicit_text_edge_line_step_pt(ch, par_em_pt, fallback_leading_pt),
        )
    }

    /// Measure laid-out normal-text baseline Y coordinates and compute the uniform baseline step
    /// ($\Delta y = y_{k+1} - y_k$) for a paragraph in Typst's reference layout.
    ///
    /// Excludes sub/superscripts, equations, footnotes, and multi-line/tall inline `#box` interiors
    /// so tall inline objects never contaminate the paragraph's text line-spacing measurement.
    pub(crate) fn collect_paragraph_line_metrics(
        &self,
        nodes: &[TreeNode],
        base_font_pt: f64,
    ) -> Option<ParagraphLineMetricsIr> {
        let mut raw_lines: Vec<(usize, f64, f64)> = Vec::new();
        let mut has_tall_inline_object = false;
        Self::walk_paragraph_baselines(
            nodes,
            self.scope.group_origin_offset,
            base_font_pt,
            &mut raw_lines,
            &mut has_tall_inline_object,
        );
        if raw_lines.is_empty() {
            return None;
        }

        // Group leaf text runs into visual lines in layout/reading order within each `(page, column)`
        // pass (`|dy| < 3.0pt`), recording `(page_idx, line_min_x_pt, baseline_y_pt)`.
        // Avoids splitting wide (>200pt) mixed CJK/Latin lines into bogus sub-lines while keeping
        // multi-column wraps (`y` jumping back up to the next column's top) cleanly separated.
        let mut lines: Vec<(usize, f64, f64)> = Vec::with_capacity(raw_lines.len());
        let mut col_start = 0usize;
        for (p, x, y) in raw_lines {
            if let Some(&(last_p, _, last_y)) = lines.last()
                && (p != last_p || y < last_y - 3.0)
            {
                col_start = lines.len();
            }
            if let Some(existing) = lines[col_start..]
                .iter_mut()
                .find(|(lp, _, ly)| *lp == p && (*ly - y).abs() < 3.0)
            {
                existing.1 = existing.1.min(x);
            } else {
                lines.push((p, x, y));
            }
        }

        let line_count = lines.len();
        let first_baseline_y_pt = lines.first()?.2;
        let last_baseline_y_pt = lines.last()?.2;

        // Collect same-page, same-column consecutive baseline steps by comparing each visual line's
        // leftmost start coordinate (`line_min_x_pt`, where first-line indent differs by <= ~2em).
        // When `has_tall_inline_object` is true, cap candidate steps at `2.2 * S` so a line hosting
        // a tall `#box` / image / display fraction is excluded from the normal text baseline step.
        let min_step = base_font_pt * 0.80;
        let max_step = if has_tall_inline_object {
            base_font_pt * 2.20
        } else {
            base_font_pt * 5.00
        };
        let mut steps: Vec<f64> = Vec::new();
        for pair in lines.windows(2) {
            let (p0, min_x0, y0) = pair[0];
            let (p1, min_x1, y1) = pair[1];
            if p0 == p1 && y1 > y0 && (min_x1 - min_x0).abs() < 120.0 {
                let dy = y1 - y0;
                if dy >= min_step && dy <= max_step {
                    steps.push(dy);
                }
            }
        }
        steps.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let uniform_baseline_step_pt = if steps.is_empty() {
            None
        } else if has_tall_inline_object {
            // Prefer lower-quartile normal step when tall inline objects are present.
            Some(steps[(steps.len() - 1) / 4])
        } else {
            Some(steps[steps.len() / 2])
        };

        Some(ParagraphLineMetricsIr {
            line_count,
            first_baseline_y_pt,
            last_baseline_y_pt,
            uniform_baseline_step_pt,
            has_tall_inline_object,
        })
    }

    fn walk_paragraph_baselines(
        nodes: &[TreeNode],
        offset: Point,
        base_font_pt: f64,
        lines: &mut Vec<(usize, f64, f64)>,
        has_tall_inline_object: &mut bool,
    ) {
        for node in nodes {
            match node {
                TreeNode::Text {
                    text,
                    pos,
                    baseline_shift_pt,
                    ..
                } => {
                    if text.text.trim().is_empty() {
                        continue;
                    }
                    let abs_x = (offset.x + pos.x).to_pt();
                    let raw_y = (offset.y + pos.y).to_pt() + baseline_shift_pt.unwrap_or(0.0);
                    let (page_idx, local_y, x_pt) =
                        crate::frame_tree::decode_page_and_local_y(raw_y, abs_x);
                    lines.push((page_idx, x_pt, local_y));
                }
                TreeNode::Shape { shape, .. } => {
                    if shape.geometry.bbox(None).size().y.to_pt().abs() > base_font_pt * 1.35 {
                        *has_tall_inline_object = true;
                    }
                }
                TreeNode::Image { size, .. } => {
                    if size.y.to_pt().abs() > base_font_pt * 1.35 {
                        *has_tall_inline_object = true;
                    }
                }
                TreeNode::Group {
                    group,
                    pos,
                    children,
                } => {
                    let gh = group.frame.size().y.to_pt().abs();
                    if gh > base_font_pt * 1.35
                        && (Self::group_has_direct_bg_shape(children)
                            || Self::is_cetz_group_nodes(children))
                    {
                        *has_tall_inline_object = true;
                        continue;
                    }
                    Self::walk_paragraph_baselines(
                        children,
                        offset + *pos,
                        base_font_pt,
                        lines,
                        has_tall_inline_object,
                    );
                }
                TreeNode::Element { elem, children, .. } => {
                    if Self::is_page_furniture_elem(elem)
                        || elem.is::<typst::layout::HideElem>()
                        || elem.is::<typst::text::SubElem>()
                        || elem.is::<typst::text::SuperElem>()
                        || elem.is::<typst::model::FootnoteElem>()
                    {
                        continue;
                    }
                    if elem.is::<typst::math::EquationElem>() {
                        let (_, _, _, h) = Self::estimate_nodes_bbox(children);
                        if h > base_font_pt * 1.35 {
                            *has_tall_inline_object = true;
                        }
                        continue;
                    }
                    Self::walk_paragraph_baselines(
                        children,
                        offset,
                        base_font_pt,
                        lines,
                        has_tall_inline_object,
                    );
                }
                _ => {}
            }
        }
    }

    /// Record exact surrounding paragraph-line clearances (`InlineBoxLineContextIr`) for every
    /// `InlineNode::ShapeInline` inside a paragraph so `word-construct` can compute exact
    /// `<wp:effectExtent>` clearances without hardcoded constants.
    pub(crate) fn record_inline_shape_line_contexts(
        &mut self,
        nodes: &[TreeNode],
        inlines: &[InlineNode],
        base_font_pt: f64,
    ) {
        let mut shape_ids = Vec::new();
        Self::collect_inline_shape_ids(inlines, &mut shape_ids);
        if shape_ids.is_empty() {
            return;
        }

        let mut raw_text_lines = Vec::new();
        let mut box_frames = Vec::new();
        self.walk_inline_box_line_env(
            nodes,
            Point::zero(),
            base_font_pt,
            &mut raw_text_lines,
            &mut box_frames,
        );

        raw_text_lines.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal))
                .then_with(|| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
        });
        let mut text_lines: Vec<(usize, f64, f64, Option<String>, f64, bool)> = Vec::new();
        for item in raw_text_lines {
            if let Some(last) = text_lines.last_mut()
                && last.0 == item.0
                && (item.1 - last.1).abs() < 200.0
                && (item.2 - last.2).abs() < 3.0
            {
                last.5 |= item.5;
                continue;
            }
            text_lines.push(item);
        }

        let mut used_frames = vec![false; box_frames.len()];
        for shape_id in shape_ids {
            let target_loc = self
                .layout
                .origins
                .get(&shape_id)
                .and_then(|o| o.typst_location);
            let matched_idx = target_loc
                .and_then(|loc| {
                    box_frames
                        .iter()
                        .enumerate()
                        .find(|(i, f)| !used_frames[*i] && f.0 == Some(loc))
                        .map(|(i, _)| i)
                })
                .or_else(|| {
                    box_frames
                        .iter()
                        .enumerate()
                        .find(|(i, _)| !used_frames[*i])
                        .map(|(i, _)| i)
                });
            let Some(frame_idx) = matched_idx else {
                continue;
            };
            used_frames[frame_idx] = true;
            let (_, page_idx, box_x, box_top_y, box_bot_y) = box_frames[frame_idx];

            let shares_line_with_text = text_lines.iter().any(|&(p, lx, ly, ..)| {
                p == page_idx
                    && (lx - box_x).abs() < 250.0
                    && ly > box_top_y + 0.5
                    && ly <= box_bot_y + 1.5
            });

            let prev_line = text_lines
                .iter()
                .filter(|&&(p, lx, ly, ..)| {
                    p == page_idx && (lx - box_x).abs() < 250.0 && ly <= box_top_y + 0.5
                })
                .max_by(|a, b| a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal))
                .map(|(_, _, ly, fam, sz, is_cjk)| AdjacentTextLineIr {
                    gap_pt: (box_top_y - *ly).max(0.0),
                    font_family: fam.clone(),
                    font_size_pt: *sz,
                    is_cjk: *is_cjk,
                });

            let next_line = text_lines
                .iter()
                .filter(|&&(p, lx, ly, ..)| {
                    p == page_idx && (lx - box_x).abs() < 250.0 && ly > box_bot_y + 1.5
                })
                .min_by(|a, b| a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal))
                .map(|(_, _, ly, fam, sz, is_cjk)| AdjacentTextLineIr {
                    gap_pt: (*ly - box_bot_y).max(0.0),
                    font_family: fam.clone(),
                    font_size_pt: *sz,
                    is_cjk: *is_cjk,
                });

            self.layout
                .reference_layout
                .entry(shape_id)
                .or_default()
                .inline_box_context = Some(InlineBoxLineContextIr {
                shares_line_with_text,
                prev_line,
                next_line,
            });
        }
    }

    fn collect_inline_shape_ids(inlines: &[InlineNode], out: &mut Vec<NodeId>) {
        for inl in inlines {
            match inl {
                InlineNode::ShapeInline(shape) if shape.id.is_set() => out.push(shape.id),
                InlineNode::Link { content, .. }
                | InlineNode::Ref { content, .. }
                | InlineNode::Citation { content, .. }
                | InlineNode::Field { content, .. } => {
                    Self::collect_inline_shape_ids(content, out);
                }
                _ => {}
            }
        }
    }

    fn walk_inline_box_line_env(
        &self,
        nodes: &[TreeNode],
        offset: Point,
        base_font_pt: f64,
        text_lines: &mut Vec<(usize, f64, f64, Option<String>, f64, bool)>,
        box_frames: &mut Vec<(Option<u128>, usize, f64, f64, f64)>,
    ) {
        for node in nodes {
            match node {
                TreeNode::Text {
                    text,
                    pos,
                    baseline_shift_pt,
                    ..
                } => {
                    if text.text.trim().is_empty() {
                        continue;
                    }
                    let abs_x = (offset.x + pos.x).to_pt();
                    let raw_y = (offset.y + pos.y).to_pt() + baseline_shift_pt.unwrap_or(0.0);
                    let (page_idx, local_y, x_pt) =
                        crate::frame_tree::decode_page_and_local_y(raw_y, abs_x);
                    let fam = Some(text.font.info().family.clone());
                    let sz = text.size.to_pt();
                    let has_cjk = text.text.chars().any(is_cjk_char);
                    text_lines.push((page_idx, x_pt, local_y, fam, sz, has_cjk));
                }
                TreeNode::Element {
                    elem,
                    loc,
                    pos,
                    children,
                } => {
                    if Self::is_page_furniture_elem(elem)
                        || elem.is::<typst::layout::HideElem>()
                        || elem.is::<typst::text::SubElem>()
                        || elem.is::<typst::text::SuperElem>()
                        || elem.is::<typst::model::FootnoteElem>()
                        || elem.is::<typst::math::EquationElem>()
                    {
                        continue;
                    }
                    if let Some(box_elem) = elem.to_packed::<typst::layout::BoxElem>() {
                        let chain = self.scoped_style_chain(Some(*loc));
                        let has_fill_or_stroke = box_elem.fill.get_ref(chain).is_some()
                            || box_elem
                                .stroke
                                .resolve(chain)
                                .iter()
                                .any(|s| s.as_ref().is_some_and(|o| o.is_some()));
                        if has_fill_or_stroke
                            && let Some((gpos, gw, gh)) = children.iter().find_map(|c| match c {
                                TreeNode::Group { group, pos: gp, .. } => {
                                    Some((*gp, group.frame.size().x.to_pt(), group.frame.size().y.to_pt()))
                                }
                                _ => None,
                            })
                        {
                            // Record spatial box bounds and do not descend into its inner text.
                            if gh > base_font_pt * 1.35 || gw > 24.0 {
                                let abs_x = (offset.x + gpos.x).to_pt();
                                let raw_y = (offset.y + gpos.y).to_pt();
                                let (p, top_y, x_pt) =
                                    crate::frame_tree::decode_page_and_local_y(raw_y, abs_x);
                                box_frames.push((Some(loc.hash()), p, x_pt, top_y, top_y + gh));
                                continue;
                            }
                        }
                    }
                    if Self::is_native_shape_elem(elem) {
                        let (spos, sh) = children
                            .iter()
                            .find_map(|c| match c {
                                TreeNode::Group { group, pos: gp, .. } => {
                                    Some((*gp, group.frame.size().y.to_pt()))
                                }
                                _ => None,
                            })
                            .unwrap_or_else(|| {
                                let (_, _, _, h) = Self::estimate_nodes_bbox(children);
                                (*pos, h)
                            });
                        let abs_x = (offset.x + spos.x).to_pt();
                        let raw_y = (offset.y + spos.y).to_pt();
                        let (p, top_y, x_pt) =
                            crate::frame_tree::decode_page_and_local_y(raw_y, abs_x);
                        box_frames.push((Some(loc.hash()), p, x_pt, top_y, top_y + sh));
                        continue;
                    }
                    self.walk_inline_box_line_env(
                        children,
                        offset,
                        base_font_pt,
                        text_lines,
                        box_frames,
                    );
                }
                TreeNode::Group {
                    group,
                    pos,
                    children,
                } => {
                    let gh = group.frame.size().y.to_pt().abs();
                    if gh > base_font_pt * 1.35 && Self::group_has_direct_bg_shape(children) {
                        let abs_x = (offset.x + pos.x).to_pt();
                        let raw_y = (offset.y + pos.y).to_pt();
                        let (p, top_y, x_pt) =
                            crate::frame_tree::decode_page_and_local_y(raw_y, abs_x);
                        box_frames.push((None, p, x_pt, top_y, top_y + gh));
                        continue;
                    }
                    self.walk_inline_box_line_env(
                        children,
                        offset + *pos,
                        base_font_pt,
                        text_lines,
                        box_frames,
                    );
                }
                _ => {}
            }
        }
    }
}

//! Inline-level extraction: `TreeNode`s inside paragraphs, headings, captions, ...
//! -> `InlineNode`s, tracking active inline styles (`strong`, `emph`, `underline`, ...).
//!
//! Submodules (mirroring `crate::docx::inlines`):
//! - `style`: inline formatting wrappers (`strong`, `emph`, `underline`, `strike`, `highlight`, ...)
//! - `box_elem`: inline `#box(...)` border, shading, and blank underline strips
//! - `link`: hyperlinks (`link`), cross-references (`ref`), and citations (`cite`)
//! - `footnote`: inline footnote references (`footnote`)
//! - `text`: `TextItem` -> `TextRunIr` conversion and run coalescing

mod box_elem;
mod footnote;
mod link;
mod style;
mod text;

use typst::foundations::Content;
use typst::introspection::Location;
use typst::layout::{HideElem, LayoutElem, MoveElem, Point, RepeatElem, RotateElem, ScaleElem};
use typst::math::EquationElem;
use typst::model::FootnoteElem;
use typst::syntax::Span;
use typst::text::LinebreakElem;
use typst::visualize::{ImageElem, Paint};

use compiler::compile::is_cetz_span;
use crate::ExtractorContext;
use crate::frame_tree::TreeNode;
use ir::{ColorHex, HAlignIr, InlineNode, ScriptKindIr, StrokeIr, TabLeaderIr, TextRunIr};

/// Active inline formatting context accumulated while walking inside a paragraph.
#[derive(Debug, Clone, Default)]
pub(crate) struct ActiveInlineState {
    pub(crate) scope_loc: Option<Location>,
    pub(crate) bold: bool,
    pub(crate) italic: bool,
    pub(crate) underline: Option<StrokeIr>,
    pub(crate) strike: Option<StrokeIr>,
    pub(crate) overline: Option<StrokeIr>,
    pub(crate) highlight: Option<ColorHex>,
    pub(crate) border: Option<StrokeIr>,
    pub(crate) script: ScriptKindIr,
    /// Unscaled surrounding text size (`pt`) at the enclosing `sub` / `super` element, so the
    /// IR records the base size regardless of whether Typst used typographic `subs`/`sups`
    /// glyphs (unscaled `TextItem::size`) or synthesized scaled glyphs.
    pub(crate) script_base_pt: Option<f64>,
    pub(crate) smallcaps: bool,
    pub(crate) is_code: bool,
    pub(crate) hidden: bool,
}

impl<'a> ExtractorContext<'a> {
    pub(crate) fn extract_inlines_flat(&mut self, nodes: &[TreeNode]) -> Vec<InlineNode> {
        self.extract_inlines_flat_with_bold(nodes, false)
    }

    pub(crate) fn extract_inlines_flat_with_bold(
        &mut self,
        nodes: &[TreeNode],
        force_bold: bool,
    ) -> Vec<InlineNode> {
        let mut out = Vec::new();
        let mut state = ActiveInlineState {
            scope_loc: self.scope.active_scope_loc,
            bold: force_bold,
            ..Default::default()
        };
        let mut last_y: Option<f64> = None;
        let mut last_x_end: Option<f64> = None;
        self.extract_inlines_from_nodes(nodes, &mut out, &mut state, &mut last_y, &mut last_x_end);
        out
    }

    pub(crate) fn extract_inlines_from_nodes(
        &mut self,
        nodes: &[TreeNode],
        out: &mut Vec<InlineNode>,
        state: &mut ActiveInlineState,
        last_y: &mut Option<f64>,
        last_x_end: &mut Option<f64>,
    ) {
        for node in nodes {
            match node {
                TreeNode::Text {
                    text,
                    pos,
                    tracking_pt,
                    baseline_shift_pt,
                } => {
                    if state.hidden {
                        continue;
                    }
                    let y_pt = pos.y.to_pt();
                    let line_y_pt = y_pt + baseline_shift_pt.unwrap_or(0.0);
                    let x_pt = pos.x.to_pt();

                    // Detect inter-word or inter-line spacing from laid-out glyph coordinates.
                    if let Some(prev_y) = *last_y {
                        if (line_y_pt - prev_y).abs() > text.size.to_pt() * 0.55
                            && state.script == ScriptKindIr::Normal
                        {
                            if Self::strip_trailing_soft_hyphen_on_line_wrap(out) {
                                // Word wrapped with a Typst soft hyphen (`\u{ad}`); re-join without space.
                            } else if Self::should_insert_line_join_space(out, &text.text) {
                                out.push(InlineNode::Text(TextRunIr {
                                    text: " ".to_string(),
                                    ..Self::text_item_to_run_with_metrics(
                                        text,
                                        state,
                                        *tracking_pt,
                                        *baseline_shift_pt,
                                    )
                                }));
                            }
                        } else if let Some(prev_x_end) = *last_x_end {
                            let gap_pt = x_pt - prev_x_end;
                            let after_inline_eq =
                                matches!(out.last(), Some(InlineNode::EquationInline(_)));
                            let starts_with_ws =
                                text.text.chars().next().is_some_and(char::is_whitespace);
                            if after_inline_eq && !starts_with_ws && gap_pt >= 1.8 && gap_pt <= 24.0
                            {
                                out.push(InlineNode::HorizontalSpace {
                                    width_pt: gap_pt,
                                    weak: gap_pt <= 4.5,
                                });
                            } else if gap_pt > text.size.to_pt() * 0.75 {
                                out.push(InlineNode::HorizontalSpace {
                                    width_pt: gap_pt,
                                    weak: false,
                                });
                            }
                        }
                    }

                    if state.script == ScriptKindIr::Normal {
                        *last_y = Some(line_y_pt);
                    }
                    *last_x_end = Some(x_pt + text.width().to_pt());

                    // None as a run color means automatic (usually black) in Word.
                    // Preserve the advance of transparent glyphs without writing visible text.
                    if matches!(&text.fill, Paint::Solid(c) if c.to_vec4_u8()[3] == 0)
                        && text.stroke.is_none()
                    {
                        out.push(InlineNode::HorizontalSpace {
                            width_pt: text.width().to_pt(),
                            weak: false,
                        });
                        continue;
                    }
                    if let Paint::Tiling(_) = &text.fill {
                        let unsup = self.record_unsupported_paint("text.fill", Span::detached());
                        out.push(InlineNode::UnsupportedInline(unsup));
                    }

                    out.push(InlineNode::Text(Self::text_item_to_run_with_metrics(
                        text,
                        state,
                        *tracking_pt,
                        *baseline_shift_pt,
                    )));
                }
                TreeNode::Image {
                    image, size, span, ..
                } => {
                    if let Some(img_ir) =
                        self.extract_image_item(image, *size, *span, HAlignIr::Left)
                    {
                        self.report.images_count += 1;
                        out.push(InlineNode::ImageInline(img_ir));
                    }
                }
                TreeNode::Shape { shape, span, pos } => {
                    if state.underline.is_some()
                        || state.strike.is_some()
                        || state.overline.is_some()
                        || state.highlight.is_some()
                    {
                        continue;
                    }
                    if let Some(shape_ir) =
                        self.extract_raw_shape_item(shape, *span, *pos, Vec::new(), HAlignIr::Left)
                    {
                        self.report.shapes_count += 1;
                        out.push(InlineNode::ShapeInline(shape_ir));
                    }
                }
                TreeNode::Group {
                    group,
                    pos,
                    children,
                } => {
                    if (Self::is_cetz_group_nodes(children)
                        || Self::is_vector_canvas_group(group, children))
                        && let Some(canvas) = self.extract_cetz_canvas(
                            children,
                            Some(group.frame.size()),
                            HAlignIr::Left,
                        )
                    {
                        self.report.cetz_canvases_count += 1;
                        out.push(InlineNode::CetzInline(canvas));
                        continue;
                    }

                    if let (Some(prev_y), Some(prev_x_end)) = (*last_y, *last_x_end)
                        && (pos.y.to_pt() - prev_y).abs() <= 12.0
                    {
                        let gap_pt = pos.x.to_pt() - prev_x_end;
                        if gap_pt > 2.0 {
                            out.push(InlineNode::HorizontalSpace {
                                width_pt: gap_pt,
                                weak: false,
                            });
                        }
                    }

                    let extracted = self.with_scope(|ctx| {
                        ctx.scope.group_origin_offset += *pos;
                        if ctx.try_extract_inline_box_group(
                            group, *pos, children, out, state, last_y, last_x_end,
                        ) {
                            return true;
                        }
                        let mut inner_y = None;
                        let mut inner_x = None;
                        ctx.extract_inlines_from_nodes(
                            children,
                            out,
                            state,
                            &mut inner_y,
                            &mut inner_x,
                        );
                        false
                    });
                    if extracted {
                        continue;
                    }
                    *last_x_end = Some(pos.x.to_pt() + group.frame.size().x.to_pt());
                }
                TreeNode::Element {
                    elem,
                    loc,
                    pos,
                    children,
                } => {
                    if elem.label().is_some()
                        && !elem.is::<FootnoteElem>()
                        && !elem.is::<EquationElem>()
                        && let Some(name) = self.anchors.bookmarks.get(loc)
                    {
                        out.push(InlineNode::Bookmark(name.clone()));
                    }
                    let prev_scope = state.scope_loc;
                    if self.compiled.semantics.get(*loc).is_some() {
                        state.scope_loc = Some(*loc);
                    }
                    self.extract_inline_element(
                        elem, *loc, *pos, children, out, state, last_y, last_x_end,
                    );
                    state.scope_loc = prev_scope;
                }
                TreeNode::Link { .. } => {}
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn extract_inline_element(
        &mut self,
        elem: &Content,
        loc: Location,
        pos: Point,
        children: &[TreeNode],
        out: &mut Vec<InlineNode>,
        state: &mut ActiveInlineState,
        last_y: &mut Option<f64>,
        last_x_end: &mut Option<f64>,
    ) {
        if Self::is_page_furniture_elem(elem) || elem.is::<HideElem>() {
            return;
        }

        // Convert inline leader `#repeat[.]` / `#repeat[-]` / `#repeat[_]` / `#repeat[·]`
        // (commonly used inside `#box(width: 1fr, repeat[.])` in custom TOCs and headers) into
        // a native Word right-tab leader (`<w:tab w:val="right" w:leader="..."/>`).
        if let Some(repeat) = elem.to_packed::<RepeatElem>()
            && let Some(leader) = Self::classify_repeat_tab_leader(repeat, children)
        {
            out.push(InlineNode::LeaderTab(leader));
            *last_x_end = None;
            return;
        }

        if let Some(unsup) = self.check_unsupported_element(elem, loc) {
            out.push(InlineNode::UnsupportedInline(unsup));
            return;
        }

        if elem.is::<typst::text::LinebreakElem>() {
            out.push(InlineNode::LineBreak);
            *last_y = None;
            *last_x_end = None;
            return;
        }

        if let Some(h) = elem.to_packed::<typst::layout::HElem>() {
            let chain = self.scoped_style_chain(Some(loc));
            let is_weak = h.weak.get(chain);
            match h.amount {
                typst::layout::Spacing::Rel(rel) => {
                    let base_em =
                        Self::resolve_length_pt(chain.get(typst::text::TextElem::size).0, 11.0);
                    let col_w = self.current_column_width_pt();
                    let w_pt =
                        Self::resolve_length_pt(rel.abs, base_em) + rel.rel.get() * col_w;
                    if w_pt > 0.5 {
                        out.push(InlineNode::HorizontalSpace {
                            width_pt: w_pt,
                            weak: is_weak,
                        });
                        if let Some(prev_x) = last_x_end.as_mut() {
                            *prev_x += w_pt;
                        }
                    }
                }
                // Fractional fill spacing (`#h(1fr)`) maps semantically to a flush-right tab;
                // reset `last_x_end` so the following glyph does not also synthesize a fixed gap.
                typst::layout::Spacing::Fr(fr) if fr.get() > 0.0 && !is_weak => {
                    out.push(InlineNode::Tab);
                    *last_x_end = None;
                }
                _ => {}
            }
            return;
        }

        if let Some(counter) = elem.to_packed::<typst::introspection::CounterDisplayElem>() {
            // Typst keeps counter-display's fields private and excludes them from
            // reflection. Compare the raw native element hash (no span/location)
            // with the page-numbering element constructed by Typst's page layouter.
            use typst::introspection::{Counter, CounterKey, CounterDisplayElem};
            if let Some(typst::model::Numbering::Pattern(pattern)) = self.compiled.document.pages().get(self.current_page_index).and_then(|p| p.numbering.clone()) {
                let both = pattern.pieces() >= 2;
                let expected = CounterDisplayElem::new(Counter::new(CounterKey::Page), typst::foundations::Smart::Custom(typst::model::Numbering::Pattern(pattern.clone())), both);
                if typst_utils::hash128(&**counter) == typst_utils::hash128(&expected) {
                    let cached = self.extract_inlines_flat(children);
                    let template = cached.iter().find_map(|i| if let InlineNode::Text(r) = i { Some(r.clone()) } else { None }).unwrap_or_default();
                    let count = if both { 2 } else { 1 };
                    for index in 0..count {
                        let Some((prefix, system)) = pattern.pieces.get(index).or_else(|| pattern.pieces.last()) else { break };
                        let mut prefix = prefix.to_string();
                        if index >= pattern.pieces.len() && prefix.is_empty() { prefix = pattern.suffix.to_string(); }
                        if !prefix.is_empty() { let mut r = template.clone(); r.text = prefix; out.push(InlineNode::Text(r)); }
                        let mut single = pattern.clone();
                        single.pieces = [(Default::default(), *system)].into_iter().collect();
                        single.suffix = Default::default();
                        let sample = single.apply(None, &[1]).unwrap_or_default();
                        let format = match sample.as_str() { "1" => Some("Arabic"), "i" => Some("roman"), "I" => Some("ROMAN"), "a" => Some("alphabetic"), "A" => Some("ALPHABETIC"), _ => None };
                        if format.is_none() {
                            self.report.compiler_warnings.push("Page numbering format is not supported by Word fields; using Arabic numerals".into());
                        }
                        let value = if index == 0 { 1 } else { self.compiled.document.pages().len() as u64 };
                        let mut run = template.clone();
                        run.text = single.apply(None, &[value]).unwrap_or_else(|_| value.to_string().into()).to_string();
                        out.push(InlineNode::Field { kind: if index == 0 { ir::FieldKindIr::Page } else { ir::FieldKindIr::NumPages }, format: Some(format.unwrap_or("Arabic").into()), content: vec![InlineNode::Text(run)] });
                    }
                    if !pattern.suffix.is_empty() { let mut r = template; r.text = pattern.suffix.to_string(); out.push(InlineNode::Text(r)); }
                    *last_y = None;
                    *last_x_end = None;
                    return;
                }
            }
            let auto_page = CounterDisplayElem::new(
                Counter::new(CounterKey::Page),
                typst::foundations::Smart::Auto,
                false,
            );
            if typst_utils::hash128(&**counter) == typst_utils::hash128(&auto_page) {
                let cached = self.extract_inlines_flat(children);
                let mut run = cached
                    .iter()
                    .find_map(|i| {
                        if let InlineNode::Text(r) = i {
                            Some(r.clone())
                        } else {
                            None
                        }
                    })
                    .unwrap_or_default();
                run.text = "1".to_string();
                out.push(InlineNode::Field {
                    kind: ir::FieldKindIr::Page,
                    format: Some("Arabic".into()),
                    content: vec![InlineNode::Text(run)],
                });
                *last_y = None;
                *last_x_end = None;
                return;
            }
        }

        // 1. Inline formatting & code tags (`style.rs`).
        if self.try_extract_inline_style_element(elem, children, out, state, last_y, last_x_end) {
            return;
        }

        // 2. Inline Equation (`EquationElem`).
        if let Some(eq) = elem.to_packed::<EquationElem>() {
            let (eq_x, eq_y, eq_w, eq_h) = Self::estimate_nodes_bbox(children);
            // Preserve resolved geometric spacing before an inline equation (e.g. Typst
            // `#show math.equation.where(block: false): it => h(0.25em, weak: true) + it + ...`
            // whose weak `HElem` is consumed by Typst's inline shaper into a `~3pt` x-gap).
            if eq_w > 0.5
                && eq_x.is_finite()
                && eq_y.is_finite()
                && let (Some(prev_y), Some(prev_x_end)) = (*last_y, *last_x_end)
            {
                let eq_base_est = eq_y + eq_h * 0.72;
                let same_line = (eq_base_est - prev_y).abs() <= (eq_h * 0.75).max(12.0);
                let gap_pt = eq_x - prev_x_end;
                let prev_has_space = matches!(
                    out.last(),
                    Some(
                        InlineNode::HorizontalSpace { .. }
                            | InlineNode::Tab
                            | InlineNode::LeaderTab(_)
                            | InlineNode::LineBreak
                    )
                ) || matches!(
                    out.last(),
                    Some(InlineNode::Text(r))
                        if r.text.chars().last().is_some_and(char::is_whitespace)
                );
                if same_line && !prev_has_space && (1.8..=24.0).contains(&gap_pt) {
                    out.push(InlineNode::HorizontalSpace {
                        width_pt: gap_pt,
                        weak: gap_pt <= 4.5,
                    });
                }
            }
            let eq_ir = self.extract_equation(eq, loc, children);
            self.report.equations_count += 1;
            out.push(InlineNode::EquationInline(eq_ir));
            if eq_w > 0.5 && eq_x.is_finite() && eq_y.is_finite() && eq_h <= 40.0 {
                *last_x_end = Some(eq_x + eq_w);
                if last_y.is_none() {
                    *last_y = Some(eq_y + eq_h * 0.72);
                }
            } else {
                *last_x_end = None;
            }
            return;
        }

        // 3. Footnote Reference (`footnote.rs`).
        if let Some(note) = elem.to_packed::<FootnoteElem>() {
            self.extract_inline_footnote(note, loc, children, out);
            *last_x_end = None;
            return;
        }

        // 4. Links, Cross-references, Citations (`link.rs`).
        if self.try_extract_inline_link_or_ref(elem, children, out, state, last_y, last_x_end) {
            return;
        }

        // 5. Inline Shapes (`RectElem`, `CircleElem`, etc. inside a paragraph or `#box(...)`).
        if (elem.is::<RotateElem>() || elem.is::<ScaleElem>() || elem.is::<MoveElem>())
            && let Some(shape_ir) =
                self.try_extract_transformed_shape(elem, pos, children, 0, HAlignIr::Left)
        {
            self.report.shapes_count += 1;
            out.push(InlineNode::ShapeInline(shape_ir));
            *last_x_end = None;
            return;
        }
        if Self::is_native_shape_elem(elem)
            && let Some(shape_ir) = self.extract_native_shape_elem(
                elem,
                pos,
                children,
                0,
                HAlignIr::Left,
                0.0,
                (1.0, 1.0),
            )
        {
            if let (Some(prev_y), Some(prev_x_end)) = (*last_y, *last_x_end)
                && (pos.y.to_pt() - prev_y).abs() <= 10.0
            {
                let gap_pt = pos.x.to_pt() - prev_x_end;
                if gap_pt > 1.5 {
                    out.push(InlineNode::HorizontalSpace {
                        width_pt: gap_pt,
                        weak: false,
                    });
                }
            }
            let w_pt = shape_ir.width_pt;
            self.report.shapes_count += 1;
            out.push(InlineNode::ShapeInline(shape_ir));
            *last_y = Some(pos.y.to_pt());
            *last_x_end = Some(pos.x.to_pt() + w_pt);
            return;
        }

        // 6. Inline CeTZ canvas.
        if (elem.is::<LayoutElem>() || elem.elem().name() == "context")
            && (is_cetz_span(elem.span()) || Self::contains_cetz_shapes_recursive(children))
            && let Some(canvas) = self.extract_cetz_canvas(children, None, HAlignIr::Left)
        {
            self.report.cetz_canvases_count += 1;
            out.push(InlineNode::CetzInline(canvas));
            *last_x_end = None;
            return;
        }

        // 7. Inline Image (`ImageElem`).
        if let Some(img_elem) = elem.to_packed::<ImageElem>()
            && let Some(img_ir) = self.extract_image_elem(img_elem, children, HAlignIr::Left)
        {
            self.report.images_count += 1;
            out.push(InlineNode::ImageInline(img_ir));
            *last_x_end = None;
            return;
        }

        // 8. Explicit Linebreak (`LinebreakElem`).
        if elem.is::<LinebreakElem>() {
            out.push(InlineNode::LineBreak);
            *last_y = None;
            *last_x_end = None;
            return;
        }

        // 9. Materialized inline `#box(...)` (`BoxElem`).
        if let Some(box_elem) = elem.to_packed::<typst::layout::BoxElem>() {
            self.extract_inline_box_element(
                box_elem, loc, pos, children, out, state, last_y, last_x_end,
            );
            return;
        }

        // 10. Recurse into children for any other container/tag.
        self.extract_inlines_from_nodes(children, out, state, last_y, last_x_end);
    }

    /// Classify an inline `#repeat[...]` element into a native Word tab-stop leader when its
    /// repeated payload consists purely of dot/middle-dot/hyphen/underscore/whitespace glyphs.
    fn classify_repeat_tab_leader(
        repeat: &typst::foundations::Packed<RepeatElem>,
        children: &[TreeNode],
    ) -> Option<TabLeaderIr> {
        fn contains_visual_media(nodes: &[TreeNode]) -> bool {
            nodes.iter().any(|n| match n {
                TreeNode::Image { .. } => true,
                TreeNode::Shape { shape, .. } => {
                    let sz = shape.geometry.bbox(None).size();
                    sz.x.to_pt().abs() > 0.5 || sz.y.to_pt().abs() > 0.5
                }
                TreeNode::Element { children, .. } | TreeNode::Group { children, .. } => {
                    contains_visual_media(children)
                }
                _ => false,
            })
        }

        if contains_visual_media(children) {
            return None;
        }
        let laid_out = Self::nodes_to_plain_text(children);
        let source_text = if laid_out.chars().all(char::is_whitespace) {
            repeat.body.plain_text().to_string()
        } else {
            laid_out
        };
        let non_ws: Vec<char> = source_text
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        if non_ws.is_empty() {
            return Some(TabLeaderIr::None);
        }
        if non_ws
            .iter()
            .all(|c| matches!(c, '.' | '．' | '…' | '⋯' | '․'))
        {
            return Some(TabLeaderIr::Dot);
        }
        if non_ws
            .iter()
            .all(|c| matches!(c, '·' | '・' | '•' | '∙' | '⋅'))
        {
            return Some(TabLeaderIr::MiddleDot);
        }
        if non_ws
            .iter()
            .all(|c| matches!(c, '-' | '–' | '—' | '─' | '‐' | '‑'))
        {
            return Some(TabLeaderIr::Hyphen);
        }
        if non_ws.iter().all(|c| matches!(c, '_' | '＿' | '▁')) {
            return Some(TabLeaderIr::Underscore);
        }
        None
    }

    pub(crate) fn inlines_to_plain_text(inlines: &[InlineNode]) -> String {
        let mut s = String::new();
        for inline in inlines {
            match inline {
                InlineNode::Text(r) => s.push_str(&r.text),
                InlineNode::Link { content, .. }
                | InlineNode::Ref { content, .. }
                | InlineNode::Citation { content, .. } => {
                    s.push_str(&Self::inlines_to_plain_text(content));
                }
                _ => {}
            }
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use compiler::{TypstWorld, compile_world};
    use ir::{BlockNode, InlineNode};

    use crate::extract_document_ir;

    #[test]
    fn literal_newline_in_text_string_emits_linebreak_not_space() {
        let src = r#"
#set page(paper: "a4", margin: 2cm)
#grid(
  columns: (1fr,),
  "BY\nWANG Dong-nan",
  "Supervised by\nProf. HU Pai-qiao\n and \nAssociate Prof. SU Xi-pu",
)
"#;
        let world = TypstWorld::from_str(src, None);
        let compiled = compile_world(&world).expect("compile");
        let doc = extract_document_ir(&compiled, &world);
        let tbl = doc
            .blocks
            .iter()
            .find_map(|b| match b {
                BlockNode::Table(t) => Some(t),
                _ => None,
            })
            .expect("expected Table");
        let BlockNode::Paragraph { content: row0, .. } = &tbl.rows[0].cells[0].blocks[0] else {
            panic!("expected Paragraph in row 0");
        };
        assert!(
            row0.iter().any(|inl| matches!(inl, InlineNode::LineBreak)),
            "expected LineBreak inside 'BY\\nWANG Dong-nan', got: {row0:?}"
        );
        let BlockNode::Paragraph { content: row1, .. } = &tbl.rows[1].cells[0].blocks[0] else {
            panic!("expected Paragraph in row 1");
        };
        let lb_count = row1
            .iter()
            .filter(|inl| matches!(inl, InlineNode::LineBreak))
            .count();
        assert_eq!(
            lb_count, 3,
            "expected 3 LineBreaks inside 4-line string, got {lb_count}: {row1:?}"
        );
    }
}

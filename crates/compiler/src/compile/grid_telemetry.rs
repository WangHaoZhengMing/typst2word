//! Exact Typst-solved grid/table geometry capture via non-interfering `INTERNAL_TAG_FLAGS`
//! metadata injected directly inside `BlockElem::multi_layouter` for `TableElem` and `GridElem`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::LazyLock;

use typst::diag::SourceResult;
use typst::engine::Engine;
use typst::foundations::{
    Array, Content, Dict, Label, NativeElement, NativeRuleMap, Packed, Smart, StyleChain, Target,
    Value,
};
use typst::introspection::{Location, Locator, MetadataElem, Tag};
use typst::layout::grid::resolve::CellGrid;
use typst::layout::{
    BlockBody, BlockElem, Dir, Fragment, Frame, FrameItem, GridCell, GridElem, Point, Regions,
    Sizing,
};
use typst::model::{TableCell, TableElem};
use typst::text::TextElem;

use super::routines::INTERNAL_TAG_FLAGS;

/// Internal label identifying per-slice Typst grid/table telemetry metadata.
pub const GRID_SLICE_LABEL: &str = "__typst2word_grid_slice";

static NATIVE_LAYOUT_RULES: LazyLock<NativeRuleMap> = LazyLock::new(|| {
    let mut rules = NativeRuleMap::new();
    typst_layout::register(&mut rules);
    rules
});

/// Laid-out geometry of a single page/region slice of a `TableElem` or `GridElem`.
#[derive(Debug, Clone)]
pub struct GridSliceGeometry {
    pub page_idx: usize,
    pub origin_x_pt: f64,
    pub origin_y_pt: f64,
    pub width_pt: f64,
    pub height_pt: f64,
    pub is_rtl: bool,
    pub col_starts_pt: Vec<(usize, f64)>,
    pub row_starts_pt: Vec<(usize, f64)>,
}

/// Aggregated Typst-solved geometry across all layout slices of a `TableElem` or `GridElem`.
#[derive(Debug, Clone, Default)]
pub struct GridTableGeometry {
    pub slices: Vec<GridSliceGeometry>,
}

impl GridTableGeometry {
    pub fn first_slice(&self) -> Option<&GridSliceGeometry> {
        self.slices.first()
    }

    pub fn table_width_pt(&self) -> Option<f64> {
        self.slices
            .iter()
            .map(|s| s.width_pt)
            .filter(|&w| w > 0.5)
            .reduce(f64::max)
    }

    pub fn origin_x_pt(&self) -> Option<f64> {
        self.slices.first().map(|s| s.origin_x_pt)
    }

    pub fn is_rtl(&self) -> bool {
        self.slices.first().is_some_and(|s| s.is_rtl)
    }

    /// Reconstruct exact solved column widths (including preceding positive column gutters
    /// when `grid.has_gutter`) from Typst's laid-out slice cell X origins and slice width.
    pub fn solved_col_widths_pt(
        &self,
        num_cols: usize,
        grid: &CellGrid,
        avail_w_pt: f64,
        base_font_pt: f64,
    ) -> Option<Vec<f64>> {
        if num_cols == 0 {
            return None;
        }
        let table_w = self.table_width_pt()?;
        let mut col_x: BTreeMap<usize, f64> = BTreeMap::new();
        for slice in &self.slices {
            for &(cx, x_pt) in &slice.col_starts_pt {
                if cx < num_cols && x_pt.is_finite() {
                    let clamped = x_pt.clamp(0.0, table_w);
                    col_x
                        .entry(cx)
                        .and_modify(|prev| *prev = prev.min(clamped))
                        .or_insert(clamped);
                }
            }
        }
        if col_x.is_empty() {
            return None;
        }
        col_x.entry(0).or_insert(0.0);

        let mut stops: Vec<(usize, f64)> = col_x.into_iter().collect();
        stops.push((num_cols, table_w));

        let factor = if grid.has_gutter { 2 } else { 1 };
        let mut widths = vec![0.0_f64; num_cols];
        for win in stops.windows(2) {
            let (a, xa) = win[0];
            let (b, xb) = win[1];
            let span_w = (xb - xa).max(0.0);
            if b <= a {
                continue;
            }
            if b == a + 1 {
                widths[a] = span_w;
                continue;
            }
            // Span covers multiple columns (e.g. a column only ever touched by `colspan > 1`).
            // Account for column gutters inside `a..b` first, then allocate explicit relative
            // column widths, then distribute remaining space across `Fr` tracks/gutters and `Auto`.
            let mut rem_w = span_w;
            let mut fr_sum = 0.0_f64;
            let mut auto_indices = Vec::new();
            let mut fr_indices = Vec::new();
            let mut gutter_abs = vec![0.0_f64; b - a];
            let mut gutter_fr_indices = Vec::new();

            if grid.has_gutter {
                for x in a..b {
                    if x + 1 >= num_cols {
                        continue;
                    }
                    let raw_g = x * 2 + 1;
                    match grid.cols.get(raw_g) {
                        Some(Sizing::Rel(rel)) => {
                            let g = rel.abs.abs.to_pt()
                                + rel.abs.em.get() * base_font_pt
                                + rel.rel.get() * avail_w_pt;
                            gutter_abs[x - a] = g;
                            if g > 0.0 {
                                rem_w = (rem_w - g).max(0.0);
                            }
                        }
                        Some(Sizing::Fr(fr)) => {
                            let f = fr.get().max(0.0);
                            if f > 0.0 {
                                fr_sum += f;
                                gutter_fr_indices.push((x - a, f));
                            }
                        }
                        _ => {}
                    }
                }
            }

            for (x, width_slot) in widths.iter_mut().enumerate().take(b).skip(a) {
                let raw_x = x * factor;
                match grid.cols.get(raw_x) {
                    Some(Sizing::Rel(rel)) => {
                        let w = (rel.abs.abs.to_pt()
                            + rel.abs.em.get() * base_font_pt
                            + rel.rel.get() * avail_w_pt)
                            .max(0.0)
                            .min(rem_w);
                        *width_slot = w;
                        rem_w = (rem_w - w).max(0.0);
                    }
                    Some(Sizing::Fr(fr)) => {
                        let f = fr.get().max(0.0);
                        fr_sum += f;
                        fr_indices.push((x, f));
                    }
                    Some(Sizing::Auto) | None => auto_indices.push(x),
                }
            }
            if (!fr_indices.is_empty() || !gutter_fr_indices.is_empty()) && fr_sum > 0.0 {
                let alloc = if auto_indices.is_empty() {
                    rem_w
                } else {
                    rem_w * 0.65
                };
                for (x, f) in fr_indices {
                    widths[x] = alloc * (f / fr_sum);
                }
                for (gi, f) in gutter_fr_indices {
                    gutter_abs[gi] += alloc * (f / fr_sum);
                }
                rem_w = (rem_w - alloc).max(0.0);
            } else {
                for (x, _) in fr_indices {
                    auto_indices.push(x);
                }
            }
            if !auto_indices.is_empty() {
                let each = rem_w / auto_indices.len() as f64;
                for x in auto_indices {
                    widths[x] = each;
                }
            }
            if grid.has_gutter {
                for x in a..b {
                    let g = gutter_abs[x - a];
                    if g > 0.0 {
                        widths[x] += g;
                    }
                }
            }
        }

        Some(widths)
    }

    /// Reconstruct exact Typst row heights (in slice coordinates, including row-gutter if any)
    /// across all laid-out slices, skipping multi-row jumps where an intermediate row has only
    /// `rowspan`-merged cells.
    pub fn solved_row_heights_pt(&self) -> HashMap<usize, f64> {
        self.solved_row_heights_pt_inner(None)
    }

    /// Grid-aware variant of [`Self::solved_row_heights_pt`] that also avoids attributing
    /// trailing `rowspan`-merged rows at the end of a slice to the preceding row.
    pub fn solved_row_heights_pt_for_grid(&self, grid: &CellGrid) -> HashMap<usize, f64> {
        self.solved_row_heights_pt_inner(Some(grid))
    }

    fn solved_row_heights_pt_inner(&self, grid: Option<&CellGrid>) -> HashMap<usize, f64> {
        let mut heights = HashMap::new();
        for slice in &self.slices {
            if slice.row_starts_pt.is_empty() {
                continue;
            }
            let mut by_row: BTreeMap<usize, f64> = BTreeMap::new();
            for &(ry, y_pt) in &slice.row_starts_pt {
                if y_pt.is_finite() {
                    let clamped = y_pt.clamp(0.0, slice.height_pt);
                    by_row
                        .entry(ry)
                        .and_modify(|prev| *prev = prev.min(clamped))
                        .or_insert(clamped);
                }
            }
            let mut rows_sorted: Vec<(usize, f64)> = by_row.into_iter().collect();
            rows_sorted.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
            for i in 0..rows_sorted.len() {
                let (ry, y0) = rows_sorted[i];
                let y1 = if let Some(&(next_ry, next_y)) = rows_sorted.get(i + 1) {
                    if next_ry != ry + 1 {
                        // Intermediate row(s) had no own cell start (e.g. fully covered by
                        // `rowspan`), so `next_y - y0` spans multiple rows rather than row `ry`.
                        continue;
                    }
                    next_y
                } else {
                    if let Some(g) = grid
                        && row_is_purely_merged(g, ry + 1)
                    {
                        continue;
                    }
                    slice.height_pt
                };
                let h = (y1 - y0).max(0.0);
                heights
                    .entry(ry)
                    .and_modify(|prev: &mut f64| *prev = prev.max(h))
                    .or_insert(h);
            }
        }
        heights
    }
}

fn row_is_purely_merged(grid: &CellGrid, non_gutter_y: usize) -> bool {
    let num_rows = grid.non_gutter_row_count();
    let num_cols = grid.non_gutter_column_count();
    if non_gutter_y >= num_rows || num_cols == 0 {
        return false;
    }
    let factor = if grid.has_gutter { 2 } else { 1 };
    let raw_y = non_gutter_y * factor;
    let mut saw_merged = false;
    for x in 0..num_cols {
        match grid.entry(x * factor, raw_y) {
            Some(typst::layout::grid::resolve::Entry::Cell(_)) => return false,
            Some(typst::layout::grid::resolve::Entry::Merged { .. }) => saw_merged = true,
            None => {}
        }
    }
    saw_merged
}

pub(super) fn layout_table_traced(
    elem: &Packed<TableElem>,
    engine: &mut Engine,
    locator: Locator,
    styles: StyleChain,
    regions: Regions,
) -> SourceResult<Fragment> {
    let packed = elem.clone().pack();
    layout_grid_like_traced(&packed, engine, locator, styles, regions)
}

pub(super) fn layout_grid_traced(
    elem: &Packed<GridElem>,
    engine: &mut Engine,
    locator: Locator,
    styles: StyleChain,
    regions: Regions,
) -> SourceResult<Fragment> {
    let packed = elem.clone().pack();
    layout_grid_like_traced(&packed, engine, locator, styles, regions)
}

fn layout_grid_like_traced(
    packed: &Content,
    engine: &mut Engine,
    locator: Locator,
    styles: StyleChain,
    regions: Regions,
) -> SourceResult<Fragment> {
    let Some(rule) = NATIVE_LAYOUT_RULES.get(Target::Paged, packed) else {
        return Ok(Fragment::frame(Frame::soft(typst::layout::Size::zero())));
    };
    let mut split_loc = locator.relayout().split();
    let block_content = rule.apply(packed, engine, styles)?;
    let Some(block) = block_content.to_packed::<BlockElem>() else {
        return Ok(Fragment::frame(Frame::soft(typst::layout::Size::zero())));
    };
    let Some(BlockBody::MultiLayouter(cb)) = block.body.get_cloned(styles) else {
        return Ok(Fragment::frame(Frame::soft(typst::layout::Size::zero())));
    };

    let fragment = cb.call(engine, locator, styles, regions)?;
    let is_rtl = styles.resolve(TextElem::dir) == Dir::RTL;
    let span = packed.span();

    let mut out_frames = Vec::with_capacity(fragment.len());
    for (slice_idx, mut frame) in fragment.into_frames().into_iter().enumerate() {
        let size = frame.size();
        let frame_w = size.x.to_pt();
        let frame_h = size.y.to_pt();

        let mut col_starts: BTreeMap<usize, f64> = BTreeMap::new();
        let mut row_starts: BTreeMap<usize, f64> = BTreeMap::new();
        let mut nested_locs: HashSet<Location> = HashSet::new();
        walk_frame_for_cells(
            &frame,
            Point::zero(),
            None,
            frame_w,
            is_rtl,
            &mut nested_locs,
            &mut col_starts,
            &mut row_starts,
        );

        let dict = encode_slice_dict(frame_w, frame_h, is_rtl, &col_starts, &row_starts);
        let mut marker = MetadataElem::new(Value::Dict(dict)).pack().spanned(span);
        marker.set_label(
            Label::new(typst_utils::PicoStr::intern(GRID_SLICE_LABEL))
                .expect("nonempty grid slice label"),
        );
        let key = typst_utils::hash128(&(GRID_SLICE_LABEL, slice_idx, span));
        let loc = split_loc.next_location(engine, key, span);
        marker.set_location(loc);
        frame.prepend_multiple([
            (
                Point::zero(),
                typst::layout::FrameItem::Tag(typst::introspection::Tag::Start(
                    marker,
                    INTERNAL_TAG_FLAGS,
                )),
            ),
            (
                Point::zero(),
                typst::layout::FrameItem::Tag(typst::introspection::Tag::End(
                    loc,
                    key,
                    INTERNAL_TAG_FLAGS,
                )),
            ),
        ]);
        out_frames.push(frame);
    }

    Ok(Fragment::frames(out_frames))
}

#[allow(clippy::too_many_arguments)]
fn walk_frame_for_cells(
    frame: &Frame,
    offset: Point,
    enclosing_group_w: Option<f64>,
    table_w: f64,
    is_rtl: bool,
    nested_locs: &mut HashSet<Location>,
    col_starts: &mut BTreeMap<usize, f64>,
    row_starts: &mut BTreeMap<usize, f64>,
) {
    for (pos, item) in frame.items() {
        let abs_pos = offset + *pos;
        match item {
            FrameItem::Tag(Tag::Start(inner, _)) => {
                if nested_locs.is_empty() {
                    if let Some(tc) = inner.to_packed::<TableCell>() {
                        if !tc.is_repeated.get(StyleChain::default())
                            && let (Smart::Custom(x), Smart::Custom(y)) = (
                                tc.x.get(StyleChain::default()),
                                tc.y.get(StyleChain::default()),
                            )
                        {
                            record_cell_coords(
                                x,
                                y,
                                tc.colspan.get(StyleChain::default()).get(),
                                abs_pos,
                                enclosing_group_w,
                                table_w,
                                is_rtl,
                                col_starts,
                                row_starts,
                            );
                        }
                    } else if let Some(gc) = inner.to_packed::<GridCell>() {
                        if !gc.is_repeated.get(StyleChain::default())
                            && let (Smart::Custom(x), Smart::Custom(y)) = (
                                gc.x.get(StyleChain::default()),
                                gc.y.get(StyleChain::default()),
                            )
                        {
                            record_cell_coords(
                                x,
                                y,
                                gc.colspan.get(StyleChain::default()).get(),
                                abs_pos,
                                enclosing_group_w,
                                table_w,
                                is_rtl,
                                col_starts,
                                row_starts,
                            );
                        }
                    }
                }
                if (inner.is::<TableElem>() || inner.is::<GridElem>())
                    && let Some(loc) = inner.location()
                {
                    nested_locs.insert(loc);
                }
            }
            FrameItem::Tag(Tag::End(loc, _, _)) => {
                nested_locs.remove(loc);
            }
            FrameItem::Group(group) => {
                walk_frame_for_cells(
                    &group.frame,
                    abs_pos,
                    Some(group.frame.size().x.to_pt()),
                    table_w,
                    is_rtl,
                    nested_locs,
                    col_starts,
                    row_starts,
                );
            }
            _ => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn record_cell_coords(
    x: usize,
    y: usize,
    colspan: usize,
    abs_pos: Point,
    enclosing_group_w: Option<f64>,
    table_w: f64,
    is_rtl: bool,
    col_starts: &mut BTreeMap<usize, f64>,
    row_starts: &mut BTreeMap<usize, f64>,
) {
    let x_pt = if is_rtl {
        // In RTL, only single-column cells uniquely determine the right-to-left track start.
        if colspan == 1 {
            let cell_w = enclosing_group_w.unwrap_or(0.0);
            (table_w - (abs_pos.x.to_pt() + cell_w)).max(0.0)
        } else {
            f64::NAN
        }
    } else {
        abs_pos.x.to_pt()
    };
    if x_pt.is_finite() {
        col_starts
            .entry(x)
            .and_modify(|prev| *prev = prev.min(x_pt))
            .or_insert(x_pt);
    }
    let y_pt = abs_pos.y.to_pt();
    if y_pt.is_finite() {
        row_starts
            .entry(y)
            .and_modify(|prev| *prev = prev.min(y_pt))
            .or_insert(y_pt);
    }
}

fn encode_slice_dict(
    width_pt: f64,
    height_pt: f64,
    is_rtl: bool,
    col_starts: &BTreeMap<usize, f64>,
    row_starts: &BTreeMap<usize, f64>,
) -> Dict {
    let cols_arr: Array = col_starts
        .iter()
        .map(|(&idx, &pt)| Value::Array(Array::from_iter([Value::Int(idx as i64), Value::Float(pt)])))
        .collect();
    let rows_arr: Array = row_starts
        .iter()
        .map(|(&idx, &pt)| Value::Array(Array::from_iter([Value::Int(idx as i64), Value::Float(pt)])))
        .collect();
    let mut dict = Dict::new();
    dict.insert("w".into(), Value::Float(width_pt));
    dict.insert("h".into(), Value::Float(height_pt));
    dict.insert("rtl".into(), Value::Bool(is_rtl));
    dict.insert("cols".into(), Value::Array(cols_arr));
    dict.insert("rows".into(), Value::Array(rows_arr));
    dict
}

pub(crate) fn parse_grid_slice_metadata(
    elem: &Content,
    page_idx: usize,
    abs_pos: Point,
) -> Option<GridSliceGeometry> {
    let meta = elem.to_packed::<MetadataElem>()?;
    let Value::Dict(dict) = &meta.value else {
        return None;
    };
    let width_pt = dict_f64(dict, "w")?;
    let height_pt = dict_f64(dict, "h")?;
    let is_rtl = matches!(dict.get("rtl"), Ok(Value::Bool(true)));
    let col_starts_pt = dict_pairs(dict, "cols");
    let row_starts_pt = dict_pairs(dict, "rows");
    Some(GridSliceGeometry {
        page_idx,
        origin_x_pt: abs_pos.x.to_pt(),
        origin_y_pt: abs_pos.y.to_pt(),
        width_pt,
        height_pt,
        is_rtl,
        col_starts_pt,
        row_starts_pt,
    })
}

fn dict_f64(dict: &Dict, key: &str) -> Option<f64> {
    match dict.get(key).ok()? {
        Value::Float(v) => Some(*v),
        Value::Int(v) => Some(*v as f64),
        _ => None,
    }
}

fn dict_pairs(dict: &Dict, key: &str) -> Vec<(usize, f64)> {
    let Ok(Value::Array(arr)) = dict.get(key) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|item| {
            let Value::Array(pair) = item else {
                return None;
            };
            let slice = pair.as_slice();
            let idx = match slice.first()? {
                Value::Int(i) if *i >= 0 => *i as usize,
                _ => return None,
            };
            let pt = match slice.get(1)? {
                Value::Float(f) => *f,
                Value::Int(i) => *i as f64,
                _ => return None,
            };
            Some((idx, pt))
        })
        .collect()
}

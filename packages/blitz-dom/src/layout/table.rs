use blitz_traits::node_id::NodeId;
use std::{collections::HashMap, range, sync::Arc};
use style::computed_values::position::T as Position;
use style::computed_values::visibility::T as Visibility;
use style::logical_geometry::WritingMode;
use style::properties::ComputedValues;
use stylo_taffy::{CopyStyleGetters, WritingModeExt};

use atomic_refcell::AtomicRefCell;
use markup5ever::local_name;
use style::properties::style_structs::Border;
use style::selector_parser::{PseudoElement, RestyleDamage};
use style::servo_arc::Arc as ServoArc;
use style::typed_om::NumericBaseType;
use style::values::computed::calc::CalcPercentageLeaf;
use style::values::computed::length_percentage::{
    CalcLengthPercentage, CalcNode, ComputedLeaf, Unpacked as UnpackedLengthPercentage,
};
use style::values::computed::{Display, Length, LengthPercentage};
use style::values::generics::Optional;
use style::values::specified::box_::{DisplayInside, DisplayOutside};
use style::{
    Atom, computed_values::border_collapse::T as BorderCollapse,
    computed_values::caption_side::T as CaptionSide,
    computed_values::table_layout::T as TableLayout, values::computed::BorderStyle,
};
use style_traits::values::specified::AllowedNumericType;
use taffy::{
    AvailableSpace, Baselines, CalcHandle, CoreStyle as _, DetailedGridInfo, Layout, LayoutInput,
    LayoutOutput, LayoutPartialTree as _, MaybeMath as _, MaybeResolve as _, OofCandidate,
    OofCandidates, OofPositioningArea, Point, RequestedAxis, RequestedBaselines, ResolveOrZero,
    RunMode, Size, TrackSizingFunction, compute_grid_layout, compute_oof_layout_for_area,
    style_helpers,
};

use crate::layout::LayoutPassState;
use crate::node::{NodeFlags, SpecialElementData};
use crate::traversal::iter_children_and_pseudos;
use crate::{BaseDocument, Node};

use super::construct::flush_pseudo_elements;
use super::damage::{CONSTRUCT_BOX, CONSTRUCT_DESCENDENT, CONSTRUCT_FC};
use super::resolve_calc_value;

pub struct TableTreeWrapper<'a, 'doc> {
    pub(crate) doc: &'a mut LayoutPassState<'doc>,
    pub(crate) ctx: Arc<TableContext>,
    pub(super) grid_offset: f32,
    /// See [`LayoutPassState::parent_measures_table`]
    pub(super) is_measured_by_parent: bool,
    /// The table's style with column widths from the automatic table layout
    /// algorithm, when they could be computed (see [`Self::auto_layout_style`]).
    pub(crate) style_override: Option<taffy::Style<Atom>>,
    /// The out-of-flow boxes in the cells, by the index of the cell, until the cells are in place
    pub(super) cell_candidates: Vec<(usize, OofCandidates)>,
    /// The area of the parts that `position: relative` moved, relative to the padding box
    pub(super) moved_overflow: Option<taffy::Rect<f32>>,
    /// Where the grid puts the cells while hidden tracks still take space (see
    /// [`Self::layout_visible_tracks`])
    pub(super) full_grid: Option<FullGrid>,
    /// Whether the width stays that of all columns even if some are hidden
    pub(super) keeps_width: bool,
}

/// A grid whose cells are not laid out yet
#[derive(Default)]
pub(super) struct FullGrid {
    /// The inputs to lay out each cell with, and its box
    cells: Vec<(LayoutInput, Layout)>,
    info: Option<DetailedGridInfo<Atom>>,
}

impl TableTreeWrapper<'_, '_> {
    /// The table's style with its columns set to the widths the automatic table
    /// layout algorithm gives them, for a table laid out at a definite width.
    ///
    /// Taffy sizes `auto` grid tracks by handing free space out equally, so
    /// narrow columns (a quantity, a unit) reach their max-content width while a
    /// column of long text stays narrow and its rows grow tall. Browsers hand
    /// space out in proportion to each column's max-content width instead, and
    /// honour percentage widths on cells. This follows Blink's table layout
    /// (see [`distribute_auto_table_width`]).
    ///
    /// A table whose specified width is less than its columns' min-content
    /// widths is widened to them, as in browsers: also during intrinsic sizing,
    /// so that a float or a cell holding the table makes room for it. During
    /// intrinsic sizing an auto-width table is as wide as its columns' min- or
    /// max-content widths. A cell's own `width` sets its column's width but
    /// not its min-content width, so a nested table of fixed-width cells still
    /// shrinks to fit its container.
    ///
    /// Sizing keywords in `min-width` and `max-width` are for the columns' widths as well.
    ///
    /// A fixed-layout table is at least as wide as the columns that have a width. Its spare
    /// width goes to the others or, if there are none, to all (CSS 2.1 17.5.2.1). Its cells are
    /// not measured.
    ///
    /// Returns `None` (keeping Taffy's sizing) for fixed-layout tables with `calc()` columns, or
    /// without a definite width if the content of a column counts for it, and for `<col>` sizes
    /// other than auto and lengths.
    pub(crate) fn auto_layout_style(
        &mut self,
        inputs: taffy::LayoutInput,
    ) -> Option<taffy::Style<Atom>> {
        if self.ctx.cells.is_empty() {
            return None;
        }
        let style = &self.ctx.style;
        let (min_style, max_style) = (style.min_size.width, style.max_size.width);
        let has_keyword_limits = inputs.known_dimensions.width.is_none()
            && (min_style.is_sizing_keyword() || max_style.is_sizing_keyword());
        // During intrinsic sizing (min- or max-content), a table without a
        // specified length is as wide as its columns' min- or max-content
        // widths in the table algorithm. Taffy's would differ: a column with a
        // fixed width would not shrink below it.
        // `width: min-content` and `max-content` ask for those widths in any space, except
        // where a flex container measures the content (its `flex-basis`, its minimum size).
        let space = match style.size.width.tag() {
            _ if inputs.sizing_mode == taffy::SizingMode::ContentSize => {
                inputs.available_space.width
            }
            taffy::CompactLength::MIN_CONTENT_TAG => taffy::AvailableSpace::MinContent,
            taffy::CompactLength::MAX_CONTENT_TAG => taffy::AvailableSpace::MaxContent,
            _ => inputs.available_space.width,
        };
        let (available_width, intrinsic) = match (space, inputs.known_dimensions.width) {
            (_, Some(width)) | (taffy::AvailableSpace::Definite(width), None) => (width, None),
            (space, None) => (0.0, Some(space)),
        };
        let has_length_width = style.size.width.tag() == taffy::CompactLength::LENGTH_TAG;
        let tracks = style.grid_template_columns.as_track_list()?;
        let n = tracks.len();
        if n == 0 {
            return None;
        }
        let mut columns: Vec<ColumnWidth> = Vec::with_capacity(n);
        // The `min-width` of `<col>`s, or the widths of the columns of a fixed-layout table
        let mut floors: Vec<f32> = Vec::with_capacity(n);
        let mut percent_extras: Vec<f32> = Vec::new();
        for &(column, extra) in self.ctx.fixed_columns.iter().flatten() {
            columns.push(column);
            floors.push(match column {
                ColumnWidth::Fixed(width) => width,
                _ => 0.0,
            });
            percent_extras.push(extra);
        }
        for track in tracks.iter().skip(columns.len()) {
            let taffy::GridTemplateComponent::Single(track) = track else {
                return None;
            };
            let max = track.max.into_raw();
            columns.push(match max.tag() {
                taffy::CompactLength::LENGTH_TAG => ColumnWidth::Fixed(max.value()),
                taffy::CompactLength::AUTO_TAG => ColumnWidth::Auto,
                _ => return None,
            });
            let floor = track.min.into_raw();
            floors.push(match floor.tag() {
                taffy::CompactLength::LENGTH_TAG if max.tag() == taffy::CompactLength::AUTO_TAG => {
                    floor.value()
                }
                _ => 0.0,
            });
        }
        let parent_width = inputs.parent_size.width;
        let padding = style
            .padding
            .resolve_or_zero(parent_width, resolve_calc_value);
        let border = style
            .border
            .resolve_or_zero(parent_width, resolve_calc_value);
        let gap = style
            .gap
            .width
            .resolve_or_zero(parent_width, resolve_calc_value);
        let extras = padding.left + padding.right + border.left + border.right;
        let gaps = gap * (n - 1) as f32;
        // `min-width` and `max-width` limit the box that the columns share. A width the
        // parent has already fixed takes them into account.
        let border_box_width = |width: Option<f32>| {
            width.map(|width| match style.box_sizing {
                taffy::BoxSizing::ContentBox => width + extras,
                taffy::BoxSizing::BorderBox => width,
            })
        };
        let min_width = style
            .min_size
            .width
            .maybe_resolve(parent_width, resolve_calc_value);
        let mut min_width = border_box_width(min_width).unwrap_or(0.0);
        let max_width = style
            .max_size
            .width
            .maybe_resolve(parent_width, resolve_calc_value);
        let mut max_width = border_box_width(max_width).unwrap_or(f32::INFINITY);
        // The table's border-box width if it is known or specified; otherwise
        // (`width: auto`) it is clamped to the columns' content widths below.
        let is_flex_minimum = self.is_flex_minimum(inputs);
        let specified = inputs.known_dimensions.width.or_else(|| {
            if intrinsic.is_some() && !has_length_width || is_flex_minimum {
                return None;
            }
            let width = style
                .size
                .width
                .maybe_resolve(parent_width, resolve_calc_value);
            border_box_width(width)
        });
        if self.ctx.is_fixed && specified.is_none() && columns.contains(&ColumnWidth::Auto) {
            return None;
        }

        // Min- and max-content widths of the columns, from the cells that span
        // one column; then widened for the cells that span several.
        let mut min = vec![0.0f32; n];
        let mut max = vec![0.0f32; n];
        let mut spanning = Vec::new();
        // The cells of a fixed-layout table do not count.
        let measured = if self.ctx.is_fixed {
            0
        } else {
            self.ctx.cells.len()
        };
        for index in 0..measured {
            let cell = &self.ctx.cells[index];
            let (column, colspan, width) =
                (cell.column as usize, cell.colspan as usize, cell.width);
            if column >= n {
                continue;
            }
            let mut measure = |space: taffy::AvailableSpace| {
                self.compute_child_layout(
                    index.into(),
                    taffy::LayoutInput {
                        known_dimensions: taffy::Size::NONE,
                        known_dimensions_are_definite: taffy::Size {
                            width: true,
                            height: true,
                        },
                        parent_size: taffy::Size::NONE,
                        available_space: taffy::Size {
                            width: space,
                            height: taffy::AvailableSpace::MaxContent,
                        },
                        // A cell's `width` sets its column's width, not its
                        // min-content width: measure the content alone.
                        sizing_mode: taffy::SizingMode::ContentSize,
                        axis: taffy::RequestedAxis::Horizontal,
                        run_mode: taffy::RunMode::ComputeSize,
                        vertical_margins_are_collapsible: taffy::Line::FALSE,
                        requested_baselines: RequestedBaselines::NONE,
                    },
                )
                .size
                .width
            };
            let content_min = measure(taffy::AvailableSpace::MinContent);
            let content_max = measure(taffy::AvailableSpace::MaxContent);
            let (floor, ceiling) = self.ctx.cells[index].width_limits();
            let cell_min = content_min.min(ceiling).max(floor);
            let cell_max = content_max.min(ceiling).max(cell_min);
            let colspan = colspan.min(n - column);
            if colspan == 1 {
                min[column] = min[column].max(cell_min);
                max[column] = max[column].max(cell_max);
                columns[column] = columns[column].with_cell(width);
            } else {
                let cell_max = match width {
                    ColumnWidth::Fixed(width) => width.max(cell_min),
                    _ => cell_max,
                };
                spanning.push((column, colspan, cell_min, cell_max));
            }
        }
        for ((min, max), &floor) in min.iter_mut().zip(&mut max).zip(&floors) {
            *min = min.max(floor);
            *max = max.max(floor);
        }
        // The width of a fixed column is its max-content width, whatever its content.
        for ((max, &min), column) in max.iter_mut().zip(&min).zip(&columns) {
            if let ColumnWidth::Fixed(width) = *column {
                *max = min.max(width);
            }
        }
        // A spanning cell wider than its columns widens those that `grows` selects, in
        // proportion to their widths (equally if they are empty).
        let widen = |sizes: &mut [f32], wanted: f32, grows: &dyn Fn(usize) -> bool| {
            let current: f32 = sizes.iter().sum::<f32>() + gap * (sizes.len() - 1) as f32;
            let extra = wanted - current;
            if extra > 0.0 {
                let growing = || (0..sizes.len()).filter(|&column| grows(column));
                let total: f32 = growing().map(|column| sizes[column]).sum();
                let count = growing().count() as f32;
                for (column, size) in sizes.iter_mut().enumerate() {
                    if grows(column) {
                        *size += extra
                            * if total > 0.0 {
                                *size / total
                            } else {
                                1.0 / count
                            };
                    }
                }
            }
        };
        for (column, colspan, cell_min, cell_max) in spanning {
            let range = column..column + colspan;
            // A narrow table is as wide as its columns' min-content widths, so they get the widths
            // here that they have in it.
            let space = cell_min - gap * (colspan - 1) as f32;
            let (columns_min, columns_max) = (&mut min[range.clone()], &max[range.clone()]);
            let widths = distribute_auto_table_width(
                space,
                columns_min,
                columns_max,
                &columns[range.clone()],
                &[],
            );
            for (min, width) in columns_min.iter_mut().zip(widths) {
                *min = min.max(width);
            }
            // Columns with a width of their own keep it if there are others to grow.
            let columns = &mut columns[range.clone()];
            let has_auto = columns.contains(&ColumnWidth::Auto);
            widen(&mut max[range.clone()], cell_max, &|column| {
                !has_auto || columns[column] == ColumnWidth::Auto
            });
            for (column, &max) in columns.iter_mut().zip(&max[range]) {
                if let ColumnWidth::Fixed(width) = column {
                    *width = width.max(max);
                }
            }
        }
        for ((max, &min), column) in max.iter_mut().zip(&min).zip(&columns) {
            *max = match *column {
                ColumnWidth::Fixed(f) => min.max(f),
                _ => max.max(min),
            };
        }
        let sum_min: f32 = min.iter().sum();
        // Percentage columns widen a table without a specified width so that each gets its
        // share with its max-content width in it.
        let wanted = percent_max_width(&max, &columns);
        let content_max = if wanted.is_finite() {
            wanted
        } else {
            max.iter().sum()
        };
        if has_keyword_limits {
            let margin = self
                .ctx
                .style
                .margin
                .resolve_or_zero(parent_width, resolve_calc_value)
                .horizontal_axis_sum();
            let fitted = |width: f32| (width - extras - gaps).min(content_max).max(sum_min);
            let keyword_width = |limit: taffy::Dimension| {
                let width = match (limit.tag(), inputs.available_space.width) {
                    (taffy::CompactLength::MIN_CONTENT_TAG, _) => sum_min,
                    (taffy::CompactLength::MAX_CONTENT_TAG, _) => content_max,
                    (taffy::CompactLength::FIT_CONTENT_KEYWORD_TAG, space) => match space {
                        taffy::AvailableSpace::MinContent => sum_min,
                        taffy::AvailableSpace::MaxContent => content_max,
                        taffy::AvailableSpace::Definite(width) => fitted(width),
                    },
                    // The argument is a margin-box width
                    (taffy::CompactLength::FIT_CONTENT_PX_TAG, _) => fitted(limit.value() - margin),
                    (taffy::CompactLength::FIT_CONTENT_PERCENT_TAG, _) => {
                        fitted(parent_width? * limit.value() - margin)
                    }
                    _ if limit.is_fit_content_calc() => {
                        fitted(resolve_calc_value(limit.calc_value(), parent_width?) - margin)
                    }
                    // Without a parent's width, this is for the parent's own content-based width
                    (taffy::CompactLength::STRETCH_TAG, taffy::AvailableSpace::Definite(width))
                        if parent_width.is_some() =>
                    {
                        width - extras - gaps
                    }
                    _ => return None,
                };
                Some(width + extras + gaps)
            };
            min_width = keyword_width(min_style).unwrap_or(min_width);
            max_width = keyword_width(max_style).unwrap_or(max_width);
        }
        let limit = |width: f32| width.min(max_width).max(min_width);
        // A width that the parent has fixed is limited already
        let specified = match inputs.known_dimensions.width {
            Some(_) => specified,
            None => specified.map(limit),
        };
        let mut available = match (specified, intrinsic) {
            (Some(width), _) => width - extras - gaps,
            (None, Some(taffy::AvailableSpace::MinContent)) => sum_min,
            (None, Some(_)) => content_max,
            (None, None) => (available_width - extras - gaps).min(wanted).max(sum_min),
        };
        if specified.is_none() {
            available = limit(available + extras + gaps) - extras - gaps;
        }
        let mut style = self.ctx.style.clone();
        if is_flex_minimum {
            style.size.width = style_helpers::auto();
        }
        let box_sizing_width = |border_box: f32| match self.ctx.style.box_sizing {
            taffy::BoxSizing::ContentBox => border_box - extras,
            taffy::BoxSizing::BorderBox => border_box,
        };
        if has_keyword_limits {
            // The grid limits its size itself
            style.min_size.width = style_helpers::length(box_sizing_width(min_width).max(0.0));
            style.max_size.width = if max_width.is_finite() {
                style_helpers::length(box_sizing_width(max_width).max(0.0))
            } else {
                style_helpers::auto()
            };
        }
        if available + 0.01 < sum_min {
            // Narrower than its columns' min-content widths: browsers widen
            // the table, over its `width` and `max-width`. A width the parent
            // has already fixed is kept (the content overflows).
            if inputs.known_dimensions.width.is_some() {
                return None;
            }
            available = sum_min;
            let width = box_sizing_width(sum_min + gaps + extras);
            style.size.width = style_helpers::length(width);
            style.min_size.width = style_helpers::length(width);
            style.max_size.width = style_helpers::auto();
        }
        let widths = distribute_auto_table_width(available, &min, &max, &columns, &percent_extras);
        style.grid_template_columns = widths.into_iter().map(style_helpers::length).collect();
        Some(style)
    }

    /// Whether a flex container measures the minimum size of this item: that of its columns and
    /// captions, whatever its `width` is
    fn is_flex_minimum(&self, inputs: LayoutInput) -> bool {
        inputs.sizing_mode == taffy::SizingMode::ContentSize
            && inputs.known_dimensions.width.is_none()
            && inputs.available_space.width == AvailableSpace::MinContent
            && !self.ctx.is_fixed
    }

    fn is_flex_or_grid_item(&self, id: taffy::NodeId) -> bool {
        let table = &self.doc.nodes[crate::dom_node_id(id)];
        let parent = table.layout_parent.get().map(|id| &self.doc.nodes[id]);
        !table.layout_style().position().is_out_of_flow()
            && parent.is_some_and(|parent| {
                matches!(
                    parent.taffy_display(),
                    taffy::Display::Flex | taffy::Display::Grid | taffy::Display::GridLanes
                )
            })
    }
}

/// The width a table without a specified width wants for its columns' content (the
/// spacing between them left out), as Blink's automatic table layout
/// (`TableLayoutAlgorithmAuto::CalcEffectiveLogicalWidth`) has it: the largest of the
/// columns' summed max-content widths, each percentage column's max-content width over
/// its percentage, and the other columns' summed max-content widths over the percentage
/// left to them. Percentages are taken in column order and cut where they pass 100% in
/// total. Infinite when a column with content gets no percentage left (the table then
/// takes all the width it is offered).
fn percent_max_width(max: &[f32], columns: &[ColumnWidth]) -> f32 {
    let mut wanted: f32 = max.iter().sum();
    let mut percent_left = 1.0f32;
    let mut other_max = 0.0f32;
    let mut has_percent = false;
    for (&max, column) in max.iter().zip(columns) {
        match *column {
            ColumnWidth::Percent(p) => {
                has_percent = true;
                let p = p.min(percent_left).max(0.0);
                percent_left -= p;
                if max > 0.0 {
                    wanted = wanted.max(if p > 0.0 { max / p } else { f32::INFINITY });
                }
            }
            _ => other_max += max,
        }
    }
    if has_percent && other_max > 0.0 {
        wanted = wanted.max(if percent_left > 0.0 {
            other_max / percent_left
        } else {
            f32::INFINITY
        });
    }
    wanted
}

/// A column's width in the automatic table layout algorithm.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ColumnWidth {
    Auto,
    /// A border-box length
    Fixed(f32),
    /// A fraction (0 to 1) of the table's content width
    Percent(f32),
}

impl ColumnWidth {
    /// The column's width once a cell with `cell` width is in it: percentages
    /// win over lengths, and the larger of two of a kind wins.
    fn with_cell(self, cell: ColumnWidth) -> ColumnWidth {
        use ColumnWidth::*;
        match (self, cell) {
            (Percent(a), Percent(b)) => Percent(a.max(b)),
            (Percent(_), _) => self,
            (_, Percent(_)) => cell,
            (Fixed(a), Fixed(b)) => Fixed(a.max(b)),
            (Fixed(_), Auto) => self,
            (Auto, _) => cell,
        }
    }
}

/// The column widths Blink's table layout (`DistributeInlineSizeToComputedInlineSizeAuto`)
/// gives a table `available` wide (its content width less the spacing between
/// columns), following CSS Tables 3's width distribution: four guesses, each
/// at least as wide as the one before:
///
/// 1. min: every column at its min-content width;
/// 2. percentage: percentage columns at their share of the table;
/// 3. specified: fixed columns at their width as well;
/// 4. max: auto columns at their max-content width as well.
///
/// Between two guesses the columns that change grow from the narrower guess to
/// the wider one, in proportion to how much they grow: an auto column of long
/// text and a short one both get the same fraction of the way from their
/// min-content to their max-content width. Above the max guess, auto columns
/// share what is left in proportion to their max-content width; without auto
/// columns, fixed columns do, in proportion to their width; otherwise
/// percentage columns, in proportion to their percentage. It does not matter what
/// makes the table wider than its columns: its `width`, its `min-width`, or a
/// percentage. In a table with fixed layout a percentage is for the content box of
/// a cell, and `percent_extras` holds the edges that come on top of it. There,
/// fixed columns with a width of 0 leave the space to percentage columns.
fn distribute_auto_table_width(
    available: f32,
    min: &[f32],
    max: &[f32],
    columns: &[ColumnWidth],
    percent_extras: &[f32],
) -> Vec<f32> {
    // Percentages beyond 100% in total are cut from the last columns.
    let mut percent_left = 1.0f32;
    let percent: Vec<Option<f32>> = columns
        .iter()
        .map(|column| match *column {
            ColumnWidth::Percent(p) => {
                let p = p.min(percent_left).max(0.0);
                percent_left -= p;
                Some(p)
            }
            _ => None,
        })
        .collect();
    let is_fixed = |c: usize| matches!(columns[c], ColumnWidth::Fixed(_));
    // A fixed column's max-content width is its width (at least its
    // min-content width), whatever its content.
    let max: Vec<f32> = (0..min.len())
        .map(|c| match columns[c] {
            ColumnWidth::Fixed(f) => min[c].max(f),
            _ => max[c],
        })
        .collect();
    let max = &max[..];
    let target = available.max(min.iter().sum());
    let with_extra = |c: usize, p: f32| p * target + percent_extras.get(c).unwrap_or(&0.0);
    let percent_width = |c: usize, p: f32| min[c].max(with_extra(c, p));

    let n = min.len();
    let (mut min_guess, mut percent_guess, mut specified_guess, mut max_guess) =
        (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    let (mut percent_count, mut fixed_count, mut auto_count) = (0usize, 0usize, 0usize);
    let (mut total_percent, mut fixed_sum, mut auto_sum) = (0.0f32, 0.0f32, 0.0f32);
    for c in 0..n {
        min_guess += min[c];
        if let Some(p) = percent[c] {
            let w = percent_width(c, p);
            percent_guess += w;
            specified_guess += w;
            max_guess += w;
            percent_count += 1;
            total_percent += with_extra(c, p);
        } else if is_fixed(c) {
            percent_guess += min[c];
            specified_guess += max[c];
            max_guess += max[c];
            fixed_count += 1;
            fixed_sum += max[c];
        } else {
            percent_guess += min[c];
            specified_guess += min[c];
            max_guess += max[c];
            auto_count += 1;
            auto_sum += max[c];
        }
    }

    let is_percent = |c: usize| percent[c].is_some();
    let is_auto = |c: usize| !is_percent(c) && !is_fixed(c);
    let percent_of = |c: usize| percent[c].map_or(min[c], |p| percent_width(c, p));
    // Each column's width in the guesses after the min guess.
    let percent_widths: Vec<f32> = (0..n).map(percent_of).collect();
    let specified_widths: Vec<f32> = (0..n)
        .map(|c| {
            if is_fixed(c) {
                max[c]
            } else {
                percent_widths[c]
            }
        })
        .collect();
    let max_widths: Vec<f32> = (0..n)
        .map(|c| {
            if is_auto(c) {
                max[c]
            } else {
                specified_widths[c]
            }
        })
        .collect();
    // Between guesses `from` and `to`, the `count` columns of `kind` share
    // `space` in proportion to how much they grow.
    let between =
        |from: &[f32], to: &[f32], kind: &dyn Fn(usize) -> bool, count: usize, space: f32| {
            let increase: f32 = (0..n).filter(|&c| kind(c)).map(|c| to[c] - from[c]).sum();
            (0..n)
                .map(|c| match () {
                    _ if !kind(c) => to[c],
                    _ if increase > 0.0 => from[c] + space * (to[c] - from[c]) / increase,
                    _ => from[c] + space / count as f32,
                })
                .collect::<Vec<f32>>()
        };

    if target <= min_guess {
        min.to_vec()
    } else if target <= percent_guess {
        between(
            min,
            &percent_widths,
            &is_percent,
            percent_count,
            target - min_guess,
        )
    } else if target <= specified_guess {
        between(
            &percent_widths,
            &specified_widths,
            &is_fixed,
            fixed_count,
            target - percent_guess,
        )
    } else if target <= max_guess {
        between(
            &specified_widths,
            &max_widths,
            &is_auto,
            auto_count,
            target - specified_guess,
        )
    } else {
        let space = target - max_guess;
        let share = |weight: f32, sum: f32, count: usize| {
            if sum > 0.0 {
                space * weight / sum
            } else {
                space / count as f32
            }
        };
        let is_fixed_layout = !percent_extras.is_empty();
        let fixed_takes_space =
            fixed_count > 0 && (fixed_sum > 0.0 || percent_count == 0 || !is_fixed_layout);
        (0..n)
            .map(|c| {
                let base = if is_percent(c) { percent_of(c) } else { max[c] };
                base + if auto_count > 0 {
                    if is_auto(c) {
                        share(max[c], auto_sum, auto_count)
                    } else {
                        0.0
                    }
                } else if fixed_takes_space {
                    if is_fixed(c) {
                        share(max[c], fixed_sum, fixed_count)
                    } else {
                        0.0
                    }
                } else if percent_count > 0 {
                    match percent[c] {
                        Some(p) => share(with_extra(c, p), total_percent, percent_count),
                        None => 0.0,
                    }
                } else {
                    0.0
                }
            })
            .collect()
    }
}

// Deliberately not `Clone`: `style` may hold raw pointers into `calc_values`.
#[derive(Debug)]
pub struct TableContext {
    pub style: taffy::Style<Atom>,
    pub(super) collapsed: bool,
    pub cells: Vec<TableCell>,
    pub(super) captions: Vec<NodeId>,
    top_caption_count: usize,
    /// Physical offsets from the wrapper to the grid, populated only by full layout.
    pub(super) grid_insets: AtomicRefCell<taffy::Rect<f32>>,
    /// Absolutely positioned descendants of the table's row groups and rows (and of the
    /// table itself). They take no part in the table grid.
    pub oof_children: Vec<(NodeId, taffy::Position)>,
    pub rows: Vec<TableRow>,
    pub columns: Vec<TableColumn>,
    pub computed_grid_info: AtomicRefCell<Option<DetailedGridInfo<Atom>>>,
    /// Where the last full layout moved the rows from their place in the grid
    pub row_shifts: AtomicRefCell<Vec<RowShift>>,
    /// The rows and columns with `visibility: collapse`, if there are any
    pub(super) hidden_tracks: Option<HiddenTracks>,
    pub border_style: Option<ServoArc<Border>>,
    pub border_collapse: BorderCollapse,
    /// Whether the table uses the fixed table layout algorithm
    pub is_fixed: bool,
    /// The columns of a fixed-layout table, with the padding and border that come on top of a
    /// percentage, unless one of them has a `calc()` width
    fixed_columns: Option<Vec<(ColumnWidth, f32)>>,
    /// Backing storage for `calc()` track sizes synthesised by the table layout code.
    /// Taffy stores calc values as raw pointers, so these must outlive the `style`.
    #[allow(dead_code)]
    calc_values: Vec<LengthPercentage>,
}

/// How far a row is from its place in the grid, in the writing mode of the table
#[derive(Debug, Clone, Copy)]
pub struct RowShift {
    /// By the `position: relative` of its row group, and by captions
    pub group: Point<f32>,
    /// That of the group and by the `position: relative` of the row
    pub row: Point<f32>,
}

/// The rows and columns that `visibility: collapse` hides
#[derive(Debug)]
pub(super) struct HiddenTracks {
    rows: HiddenAxis,
    columns: HiddenAxis,
}

impl HiddenTracks {
    /// Whether nothing of a cell is rendered. As in browsers it goes with the row that it starts in.
    fn hides(&self, cell: &TableCell) -> bool {
        let columns = cell.columns();
        self.rows.is_hidden(cell.row as usize)
            || self.columns.count_in(columns.clone()) == columns.len()
    }

    /// Whether a cell loses a part of its box
    fn cuts(&self, cell: &TableCell) -> bool {
        !self.hides(cell)
            && self.rows.count_in(cell.rows()) + self.columns.count_in(cell.columns()) > 0
    }
}

/// The number of hidden tracks before each track, and before the end
#[derive(Debug)]
struct HiddenAxis(Vec<usize>);

impl HiddenAxis {
    fn new(hidden: impl Iterator<Item = bool>) -> Self {
        let mut before = vec![0];
        before.extend(hidden.scan(0, |count, is_hidden| {
            *count += usize::from(is_hidden);
            Some(*count)
        }));
        Self(before)
    }

    fn count_in(&self, tracks: std::ops::Range<usize>) -> usize {
        // Very many spanning cells reach past the last column that is counted
        let before = |track: usize| self.0[track.min(self.0.len() - 1)];
        before(tracks.end) - before(tracks.start)
    }

    fn is_hidden(&self, track: usize) -> bool {
        self.count_in(track..track + 1) > 0
    }

    fn any(&self) -> bool {
        self.count_in(0..self.0.len() - 1) > 0
    }

    /// Whether there are visible tracks before `start` and from `end` on
    fn is_visible_around(&self, tracks: std::ops::Range<usize>) -> (bool, bool) {
        let after = tracks.end..self.0.len() - 1;
        (
            self.count_in(0..tracks.start) < tracks.start,
            self.count_in(after.clone()) < after.len(),
        )
    }

    /// Close up the tracks where hidden ones were, along with the spacing beside these. Returns
    /// how much space that saves at the end, which is on the left if the tracks are `reversed`.
    fn take_out(&self, tracks: &mut [taffy::Line<f32>], reversed: bool) -> f32 {
        let sign = if reversed { -1.0 } else { 1.0 };
        let (mut old_end, mut end) = (None, None);
        for (index, track) in tracks.iter_mut().enumerate() {
            let (start, size) = if reversed {
                (track.end, track.end - track.start)
            } else {
                (track.start, track.end - track.start)
            };
            let gap = old_end.map_or(0.0, |old_end| start - old_end);
            old_end = Some(start + sign * size);
            let is_first = self.count_in(0..index) == index;
            let new_start = match end {
                None => start,
                Some(end) if is_first || self.is_hidden(index) => end,
                Some(end) => end + gap,
            };
            let size = if self.is_hidden(index) { 0.0 } else { size };
            let new_end = new_start + sign * size;
            end = Some(new_end);
            // Tracks before the first hidden one stay exactly where they are
            if self.count_in(0..index + 1) > 0 {
                *track = taffy::Line {
                    start: new_start.min(new_end),
                    end: new_start.max(new_end),
                };
            }
        }
        let saved = old_end.zip(end).map_or(0.0, |(old, new)| old - new);
        saved * sign
    }
}

impl TableContext {
    /// Whether the table is narrower than its columns are together, as some are hidden
    pub(super) fn has_hidden_columns(&self) -> bool {
        (self.hidden_tracks.as_ref()).is_some_and(|tracks| tracks.columns.any())
    }

    /// The indices of the first and the last row of a row or row group
    fn rows_of_part(&self, part: NodeId) -> Option<(usize, usize)> {
        let is_in_part = |row: &TableRow| row.node_id == Some(part) || row.group == Some(part);
        let first = self.rows.iter().position(is_in_part)?;
        let count = self.rows[first..].iter().take_while(|row| is_in_part(row));
        Some((first, first + count.count() - 1))
    }

    /// The box of the rows from `first` to `last`, which are all rows of `part`, relative to the
    /// border box of the table and in its writing mode
    fn part_rect(&self, part: NodeId, (first, last): (usize, usize)) -> Option<taffy::Rect<f32>> {
        let info = self.computed_grid_info.borrow();
        let info = info.as_ref()?;
        let shift = *self.row_shifts.borrow().get(first)?;
        let shift = if self.rows[first].node_id == Some(part) {
            shift.row
        } else {
            shift.group
        };
        // The columns of a right-to-left table are in reverse order.
        let columns = &info.columns.positions;
        let (a, b) = (columns.first()?, columns.last()?);
        Some(taffy::Rect {
            left: a.start.min(b.start) + shift.x,
            right: a.end.max(b.end) + shift.x,
            top: info.rows.positions.get(first)?.start + shift.y,
            bottom: info.rows.positions.get(last)?.end + shift.y,
        })
    }
}

impl Node {
    /// Whether this is a table part without a box of its own: the cells are laid out directly in
    /// the grid of the table.
    pub(crate) fn is_boxless_table_part(&self) -> bool {
        self.display_style().is_some_and(|display| {
            matches!(
                display.inside(),
                DisplayInside::TableRow
                    | DisplayInside::TableRowGroup
                    | DisplayInside::TableHeaderGroup
                    | DisplayInside::TableFooterGroup
                    | DisplayInside::TableColumn
                    | DisplayInside::TableColumnGroup
            )
        })
    }

    /// Whether this table part has `visibility: collapse`
    fn is_collapsed_part(&self) -> bool {
        self.primary_styles()
            .is_some_and(|style| style.clone_visibility() == Visibility::Collapse)
    }

    /// Whether this is a row or row group that is hidden by its own `visibility: collapse`, or by
    /// that of the group around it
    pub(super) fn is_in_collapsed_part(&self) -> bool {
        self.is_collapsed_part() || self.parts_around().any(Node::is_collapsed_part)
    }

    /// Whether this is a cell in collapsed tracks only. Nothing of it is rendered, not even its
    /// descendants with `visibility: visible`.
    pub fn is_collapsed_cell(&self) -> bool {
        self.flags.contains(NodeFlags::COLLAPSED_CELL) && self.is_table_cell()
    }

    /// Whether this is a cell that spans collapsed tracks. Its content is clipped.
    pub fn is_cut_cell(&self) -> bool {
        self.flags.contains(NodeFlags::CUT_CELL) && self.is_table_cell()
    }

    fn is_table_cell(&self) -> bool {
        self.display_style()
            .is_some_and(|display| display.inside() == DisplayInside::TableCell)
    }

    /// The row and the row group of a cell that is laid out in a table
    pub fn row_and_group(&self) -> impl Iterator<Item = &Node> {
        let is_cell = self
            .display_style()
            .is_some_and(|display| display.inside() == DisplayInside::TableCell);
        self.parts_around().filter(move |_| is_cell)
    }

    /// The table parts without a box that this node is directly in
    pub(crate) fn parts_around(&self) -> impl Iterator<Item = &Node> {
        std::iter::successors(self.parent_node(), |node| node.parent_node())
            .take_while(|node| {
                node.is_boxless_table_part()
                    || node
                        .display_style()
                        .is_some_and(|display| display.inside() == DisplayInside::Contents)
            })
            .filter(|node| node.is_boxless_table_part())
    }

    /// Whether this is a cell that is positioned, or whose row or row group is
    pub fn is_in_flow_positioned_cell(&self) -> bool {
        let is_cell = self
            .display_style()
            .is_some_and(|display| display.inside() == DisplayInside::TableCell);
        is_cell && (self.position() != Position::Static || self.is_in_positioned_row())
    }

    /// Whether the row or the row group of a cell is positioned. The cells stand for these boxes
    /// in painting.
    pub fn is_in_positioned_row(&self) -> bool {
        self.row_and_group()
            .any(|part| part.position() != Position::Static)
    }

    #[inline]
    pub(super) fn table_context(&self) -> Option<&TableContext> {
        if self.flags.is_table_root()
            && let SpecialElementData::TableRoot(table) = &self.element_data()?.special_data
        {
            return Some(table);
        }
        None
    }

    /// Physical offsets from the box of the table with its captions to that of its rows
    pub(crate) fn caption_insets(&self) -> taffy::Rect<f32> {
        self.captioned_table()
            .map_or(taffy::Rect::ZERO, |table| *table.grid_insets.borrow())
    }

    pub(super) fn captioned_table(&self) -> Option<&TableContext> {
        self.table_context()
            .filter(|table| !table.captions.is_empty())
    }
}

// #[derive(Debug, Clone, Eq, PartialEq)]
// pub enum TableItemKind {
//     Row,
//     Cell,
// }

#[derive(Debug, Clone)]
pub struct TableCell {
    // kind: TableItemKind,
    pub node_id: NodeId,
    /// Index (into `TableContext::rows`) of the row the cell originates in
    pub row: u32,
    /// Index of the column the cell originates in
    pub column: u16,
    /// The number of columns the cell spans
    pub colspan: u16,
    /// The number of rows the cell spans
    rowspan: u32,
    /// The cell's specified width (border-box lengths and percentages)
    pub width: ColumnWidth,
    /// Definite height in the cell's box-sizing units, before adding edges.
    height: Option<f32>,
    /// The width of the cell's own left and right borders, which its content is measured
    /// with even if the table collapses them
    border_width: f32,
    style: taffy::Style<Atom>,
}

impl TableCell {
    /// The indices of the rows that the cell spans
    fn rows(&self) -> std::ops::Range<usize> {
        self.row as usize..(self.row + self.rowspan) as usize
    }

    /// The indices of the columns that the cell spans
    fn columns(&self) -> std::ops::Range<usize> {
        self.column as usize..self.column as usize + self.colspan as usize
    }

    /// The area of the cell between the given tracks. A right-to-left table has its columns in
    /// reverse order.
    fn area(
        &self,
        columns: &[taffy::Line<f32>],
        rows: &[taffy::Line<f32>],
    ) -> Option<taffy::Rect<f32>> {
        // A grid has fewer columns than such cells can span
        let column = |index: usize| columns.get(index).or(columns.last());
        let (first, last) = (
            column(self.column as usize)?,
            column(self.columns().end - 1)?,
        );
        let rows = rows.get(self.rows())?;
        Some(taffy::Rect {
            left: first.start.min(last.start),
            right: first.end.max(last.end),
            top: rows.first()?.start,
            bottom: rows.last()?.end,
        })
    }

    /// The smallest and the largest border-box width that the cell's `min-width` and
    /// `max-width` allow, if they are lengths
    fn width_limits(&self) -> (f32, f32) {
        let style = &self.style;
        let padding = style.padding.resolve_or_zero(None, resolve_calc_value);
        let extras = padding.left + padding.right + self.border_width;
        let limit = |size: Option<f32>| {
            size.map(|size| match style.box_sizing {
                taffy::BoxSizing::ContentBox => size + extras,
                taffy::BoxSizing::BorderBox => size.max(extras),
            })
        };
        let min = style.min_size.width.maybe_resolve(None, resolve_calc_value);
        let max = style.max_size.width.maybe_resolve(None, resolve_calc_value);
        (
            limit(min).unwrap_or(0.0),
            limit(max).unwrap_or(f32::INFINITY),
        )
    }
}

/// The most columns that a cell or a `<col>` can span
/// (<https://html.spec.whatwg.org/multipage/tables.html#attr-tdth-colspan>)
const MAX_SPAN: u16 = 1000;

/// The most rows that a cell can span, unless it spans all rows left in its row group
/// (<https://html.spec.whatwg.org/multipage/tables.html#attr-tdth-rowspan>)
const MAX_ROWSPAN: u32 = 65534;

/// The value of a `colspan`, `rowspan` or `span` attribute, as HTML parses non-negative integers
/// (<https://html.spec.whatwg.org/multipage/common-microsyntaxes.html#rules-for-parsing-non-negative-integers>)
fn parse_span(value: &str) -> Option<u32> {
    let value = value.trim_ascii_start();
    let value = value.strip_prefix('+').unwrap_or(value);
    let end = value.find(|c: char| !c.is_ascii_digit());
    let digits = &value[..end.unwrap_or(value.len())];
    // Only a number that is too large is no `u32`
    (!digits.is_empty()).then(|| digits.parse().unwrap_or(u32::MAX))
}

fn parse_colspan(value: &str) -> Option<u16> {
    parse_span(value).map(|span| span.clamp(1, MAX_SPAN as u32) as u16)
}

/// Tracks the current column position while walking the table's cells, which skip the columns
/// still occupied by rowspan cells from earlier rows:
/// <https://html.spec.whatwg.org/multipage/tables.html#algorithm-for-processing-rows>
#[derive(Debug, Default)]
struct ColumnCursor {
    /// The column the next cell in the current row will be placed in
    col: u16,
    /// The total number of columns seen so far
    num_columns: u16,
    /// For each column, the number of rows it is occupied by a cell, counted from the current row
    rowspans: Vec<u32>,
    /// The index of the first cell of the current row group
    group_start: usize,
    /// The row that a cell goes into, if there is one
    open_row: Option<RowKind>,
    /// The anonymous cell that the next child goes into if it is not a table part
    open_cell: Option<NodeId>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum RowKind {
    Element,
    /// Generated around children of a table or row group that belong in a row
    Anonymous,
}

impl ColumnCursor {
    fn start_row(&mut self, kind: RowKind) {
        self.open_row = Some(kind);
        self.open_cell = None;
        self.col = 0;
        for remaining in self.rowspans.iter_mut() {
            *remaining = remaining.saturating_sub(1);
        }
    }

    /// Advance past occupied columns, returning the column of the next cell
    fn next_free(&mut self) -> u16 {
        while self.rowspans.get(self.col as usize).is_some_and(|r| *r > 0) {
            self.col += 1;
        }
        self.col
    }

    fn place(&mut self, colspan: u16, rowspan: u32) {
        let end = self.col.saturating_add(colspan);
        if self.rowspans.len() < end as usize {
            self.rowspans.resize(end as usize, 0);
        }
        for remaining in &mut self.rowspans[self.col as usize..end as usize] {
            // Cells can overlap: a colspan reaches into columns that are still occupied.
            *remaining = rowspan.max(*remaining);
        }
        self.col = end;
        self.num_columns = self.num_columns.max(end);
    }

    /// End the anonymous boxes around the children before a table part that is not a cell
    fn close_run(&mut self) {
        self.open_cell = None;
        self.open_row.take_if(|kind| *kind == RowKind::Anonymous);
    }

    /// End the current row group (which may be a run of rows without a group element).
    /// No cell spans rows past its end:
    /// <https://html.spec.whatwg.org/multipage/tables.html#algorithm-for-ending-a-row-group>
    fn end_row_group(&mut self, cells: &mut [TableCell], rows: &mut [TableRow]) {
        for cell in &mut cells[self.group_start..] {
            let rows_left = rows.len().saturating_sub(cell.row as usize).max(1);
            cell.rowspan = cell.rowspan.min(rows_left as u32);
            cell.style.grid_row = grid_row(cell.row, cell.rowspan);
            if cell.rowspan == 1
                && cell.height.is_some()
                && let Some(row) = rows.get_mut(cell.row as usize)
            {
                row.is_constrained = true;
            }
        }
        self.group_start = cells.len();
        self.open_row = None;
        self.open_cell = None;
        self.rowspans.fill(0);
    }
}

/// The grid placement of a cell that starts in the column with the index `column`
fn grid_column(column: u16, colspan: u16) -> taffy::Line<taffy::GridPlacement<Atom>> {
    taffy::Line {
        start: style_helpers::line(column.saturating_add(1).min(i16::MAX as u16) as i16),
        end: style_helpers::span(colspan),
    }
}

/// The grid placement of a cell that starts in the row with the index `row`. Both ends are lines
/// because a span has 16 bits only.
fn grid_row(row: u32, rowspan: u32) -> taffy::Line<taffy::GridPlacement<Atom>> {
    let line = |row: u32| taffy::GridPlacement::Line((row as i32 + 1).into());
    taffy::Line {
        start: line(row),
        end: line(row + rowspan),
    }
}

#[derive(Debug, Clone)]
pub struct TableColumn {
    pub node_id: NodeId,
    /// The column group (if any) that contains the column
    pub group: Option<NodeId>,
}

#[derive(Debug, Clone)]
pub struct TableRow {
    // kind: TableItemKind,
    /// The row's element, unless it is an anonymous row
    pub node_id: Option<NodeId>,
    /// The row group (if any) that contains the row
    pub group: Option<NodeId>,
    /// The row's specified `height`, if it is a length
    pub height: Option<f32>,
    /// Whether the row or any cell originating in it (and spanning only this row) has a
    /// specified length `height`. Such rows do not receive excess table height when there
    /// are unconstrained rows to receive it instead.
    pub is_constrained: bool,
}

/// The space between the columns and between the rows: the `border-spacing`, or the borders of the
/// cells if they collapse
fn cell_gaps(
    border_collapse: BorderCollapse,
    border_spacing: taffy::Size<f32>,
    first_cell_border: Option<&Border>,
) -> taffy::Size<f32> {
    match (border_collapse, first_cell_border) {
        (BorderCollapse::Separate, _) => border_spacing,
        (BorderCollapse::Collapse, None) => taffy::Size::ZERO,
        (BorderCollapse::Collapse, Some(border)) => taffy::Size {
            width: side_width(border.border_left_width.0, border.border_left_style).max(
                side_width(border.border_right_width.0, border.border_right_style),
            ),
            height: side_width(border.border_top_width.0, border.border_top_style).max(side_width(
                border.border_bottom_width.0,
                border.border_bottom_style,
            )),
        },
    }
}

/// The used width of one border side: border widths are not adjusted for
/// border-style in computed styles, so a border with `none`/`hidden` style
/// must be treated as zero-width.
/// The writing mode the table's grid runs in (the table's own)
#[cfg_attr(not(feature = "writing-mode"), allow(unused_variables))]
fn table_wm(doc: &BaseDocument, table_root_node_id: NodeId) -> WritingMode {
    #[cfg(feature = "writing-mode")]
    {
        if doc.try_root_element().map(|root| root.id) == Some(table_root_node_id) {
            doc.root_layout_wm(table_root_node_id)
        } else {
            doc.nodes[table_root_node_id].writing_mode()
        }
    }
    #[cfg(not(feature = "writing-mode"))]
    {
        WritingMode::empty()
    }
}

/// Convert a table part's style into the table's writing mode
fn table_taffy_style(style: &ComputedValues, table_wm: WritingMode) -> taffy::Style<Atom> {
    stylo_taffy::to_taffy_style_in(style, table_wm)
}

fn side_width(width: app_units::Au, style: BorderStyle) -> f32 {
    if style.none_or_hidden() {
        0.0
    } else {
        width.to_f32_px()
    }
}

/// Build a `calc(<percent> + <length>)` track sizing function. The calc value is
/// boxed and stored in `calc_values` so that the raw pointer Taffy holds stays valid.
fn percent_plus_length(
    calc_values: &mut Vec<LengthPercentage>,
    percent: f32,
    length: f32,
) -> TrackSizingFunction {
    let node = CalcNode::Sum(
        vec![
            CalcNode::Leaf(ComputedLeaf::Percentage(CalcPercentageLeaf::new(
                percent,
                Optional::Some(NumericBaseType::Length),
            ))),
            CalcNode::Leaf(ComputedLeaf::Length(Length::new(length))),
        ]
        .into(),
    );
    let value = LengthPercentage::new_calc(node, AllowedNumericType::NonNegative);
    let dim = match value.unpack() {
        UnpackedLengthPercentage::Calc(calc) => {
            let ptr = calc as *const CalcLengthPercentage as *const ();
            // SAFETY: the pointer targets the heap allocation owned by `value`, which
            // is kept alive by `calc_values` for as long as the TableContext exists.
            unsafe {
                taffy::Dimension::from_raw(taffy::CompactLength::calc(CalcHandle::from_ptr(ptr)))
            }
        }
        UnpackedLengthPercentage::Length(len) => style_helpers::length(len.px()),
        UnpackedLengthPercentage::Percentage(p) => style_helpers::percent(p.0),
    };
    calc_values.push(value);
    dim.into()
}

// §3.10 counts boxes before empty tracks are discarded. A bare row or cell
// generates its missing ancestors, and display:contents generates no box.
fn has_table_part(doc: &BaseDocument, node: &Node, in_columns: bool) -> bool {
    node.children
        .iter()
        .copied()
        .chain(node.before())
        .chain(node.after())
        .any(|id| {
            let child = &doc.nodes[id];
            let Some(display) = child.display_style() else {
                return !in_columns
                    && matches!(&child.data, crate::NodeData::Text(_))
                    && !child.is_whitespace_node();
            };
            match display.inside() {
                DisplayInside::Contents => has_table_part(doc, child, in_columns),
                DisplayInside::None => false,
                _ if child.is_out_of_flow() => false,
                DisplayInside::TableColumn => in_columns,
                DisplayInside::TableColumnGroup => !in_columns && has_table_part(doc, child, true),
                // Other in-flow boxes get an anonymous row unless they are captions or groups.
                _ => !in_columns,
            }
        })
}

/// Update the generated content of the parts below `node_id` that are no layout children. Box
/// construction does not visit them.
fn flush_pseudos_of_parts(doc: &mut BaseDocument, node_id: NodeId) {
    doc.iter_children_mut(node_id, |id, doc| {
        match doc.nodes[id].display_style().map(|d| d.inside()) {
            Some(
                DisplayInside::TableRowGroup
                | DisplayInside::TableHeaderGroup
                | DisplayInside::TableFooterGroup
                | DisplayInside::TableRow
                | DisplayInside::Contents,
            ) => {
                flush_pseudo_elements(doc, id);
                flush_pseudos_of_parts(doc, id);
            }
            Some(DisplayInside::None) => flush_pseudo_elements(doc, id),
            _ => {}
        }
    });
}

pub(crate) fn build_table_context(
    doc: &mut BaseDocument,
    table_root_node_id: NodeId,
) -> (TableContext, Vec<NodeId>) {
    let mut cells: Vec<TableCell> = Vec::new();
    let mut captions = Vec::new();
    let mut oof_children: Vec<(NodeId, taffy::Position)> = Vec::new();
    let mut rows: Vec<TableRow> = Vec::new();
    let mut row = 0u32;
    let mut cursor = ColumnCursor::default();

    flush_pseudos_of_parts(doc, table_root_node_id);

    let wm = table_wm(doc, table_root_node_id);
    let quirks = doc.quirks_mode() == crate::QuirksMode::Quirks;
    let collapsed = quirks
        && doc.nodes[table_root_node_id].display_style()
            == Some(style::values::computed::Display::Table)
        && !has_table_part(doc, &doc.nodes[table_root_node_id], false);
    let root_node = &mut doc.nodes[table_root_node_id];

    let (before, after) = (root_node.before(), root_node.after());
    let children = std::mem::take(&mut root_node.children);

    let Some(stylo_styles) = root_node.primary_styles() else {
        panic!("Ignoring table because it has no styles");
    };

    let mut style = table_taffy_style(&stylo_styles, wm);
    style.item_is_table = true;
    style.grid_auto_columns = Vec::new();
    style.grid_auto_rows = Vec::new();

    // The fixed table layout algorithm only applies when the table has a non-auto width
    let is_fixed = match stylo_styles.clone_table_layout() {
        TableLayout::Fixed => !style.size.width.is_auto(),
        TableLayout::Auto => false,
    };

    let border_collapse = stylo_styles.clone_border_collapse();
    let border_spacing = stylo_styles.clone_border_spacing().0;
    let border_spacing = taffy::Size {
        width: border_spacing.width.px(),
        height: border_spacing.height.px(),
    };

    drop(stylo_styles);

    let mut columns: Vec<TableColumn> = Vec::new();
    let mut column_sizes: Vec<taffy::TrackSizingFunction> = Vec::new();
    for child_id in children.iter().copied() {
        collect_columns(doc, child_id, wm, &mut columns, &mut column_sizes);
    }
    // Percentage column widths only take effect in the fixed table layout algorithm
    if !is_fixed {
        for column in column_sizes.iter_mut() {
            if column.max.into_raw().tag() == taffy::CompactLength::PERCENT_TAG {
                *column = style_helpers::auto();
            }
        }
    }
    let mut first_cell_border: Option<ServoArc<Border>> = None;
    // Percentage widths set on first-row cells: (column index, percentage, padding + border)
    let mut percent_columns: Vec<(u16, f32, f32)> = Vec::new();
    let mut calc_values: Vec<LengthPercentage> = Vec::new();
    // Header row groups are laid out before other rows, and footer row groups after
    let row_group_order = |doc: &BaseDocument, child_id: NodeId| -> u8 {
        let display = doc.nodes[child_id]
            .primary_styles()
            .map(|s| s.clone_display());
        match display.map(|d| d.inside()) {
            Some(DisplayInside::TableHeaderGroup) => 0,
            Some(DisplayInside::TableFooterGroup) => 2,
            _ => 1,
        }
    };
    // Only quirks tables use the logical block size for row constraints.
    let collect = if quirks && wm.swaps_axes() {
        collect_table_cells::<true>
    } else {
        collect_table_cells::<false>
    };
    for order in 0..3 {
        for child_id in before
            .into_iter()
            .chain(children.iter().copied())
            .chain(after)
        {
            if row_group_order(doc, child_id) != order {
                // The rows on both sides of a header or footer are not in the same group.
                cursor.end_row_group(&mut cells, &mut rows);
                continue;
            }
            collect(
                doc,
                child_id,
                DisplayInside::Table,
                wm,
                is_fixed,
                border_collapse,
                border_spacing,
                &mut row,
                &mut cursor,
                &mut cells,
                &mut captions,
                &mut oof_children,
                &mut rows,
                &mut column_sizes,
                &mut first_cell_border,
                &mut percent_columns,
            );
        }
    }
    cursor.end_row_group(&mut cells, &mut rows);
    if quirks {
        for cell in &mut cells {
            let node = &doc.nodes[cell.node_id];
            let s = &mut cell.style;
            // §3.13: the grid item has auto width. Keep its width limits in
            // outer units before asking Taffy to use border-box heights.
            let content_box = s.box_sizing == taffy::BoxSizing::ContentBox;
            if content_box {
                let padding = s.padding.resolve_or_zero(None, resolve_calc_value);
                let extra = padding.left + padding.right + cell.border_width;
                for limit in [&mut s.min_size.width, &mut s.max_size.width] {
                    if limit.into_raw().tag() == taffy::CompactLength::LENGTH_TAG {
                        *limit = style_helpers::length(limit.into_raw().value() + extra);
                    }
                }
                s.box_sizing = taffy::BoxSizing::BorderBox;
            }
            // §3.9: use the outer width already computed for the column, not
            // the width attribute. Raise the floor even for spanning cells.
            if !is_fixed
                && let ColumnWidth::Fixed(width) = cell.width
                && node.element_data().is_some_and(|el| {
                    el.name.ns == markup5ever::ns!(html)
                        && matches!(el.name.local, local_name!("td") | local_name!("th"))
                        && el.attr(local_name!("nowrap")).is_some()
                })
                && node.layout_style().size().width.value() > 0.
            {
                // Collapsed borders are gutters outside the track. Content-box
                // widths already exclude them in ColumnWidth::Fixed.
                let width = if !content_box && border_collapse == BorderCollapse::Collapse {
                    (width - cell.border_width).max(0.)
                } else {
                    width
                };
                cell.width = ColumnWidth::Fixed(width);
                let min = s
                    .min_size
                    .width
                    .maybe_resolve(None, resolve_calc_value)
                    .unwrap_or_default();
                s.min_size.width = style_helpers::length(min.max(width));
            }
        }
    }
    let remaining_column = if is_fixed {
        style_helpers::minmax(style_helpers::length(0.0), style_helpers::fr(1.0))
    } else {
        style_helpers::auto()
    };
    // Trailing `<col>` columns which contain no cells and have no definite width
    // (i.e. would be zero-width) are dropped, so they don't add border-spacing.
    while column_sizes.len() > cursor.num_columns as usize
        && column_sizes
            .last()
            .is_some_and(|c| c.min.into_raw().tag() == taffy::CompactLength::AUTO_TAG)
    {
        column_sizes.pop();
        columns.pop();
    }
    let num_columns = cursor.num_columns.max(column_sizes.len() as u16);
    column_sizes.resize(num_columns as usize, remaining_column);
    if !is_fixed {
        merge_columns_without_cells(&mut cells, &mut columns, &mut column_sizes);
    }
    let mut fixed_columns: Option<Vec<(ColumnWidth, f32)>> = None;
    if is_fixed {
        fixed_columns = column_sizes
            .iter()
            .enumerate()
            .map(|(index, column)| {
                let width = column.max.into_raw();
                Some(match width.tag() {
                    taffy::CompactLength::LENGTH_TAG => (ColumnWidth::Fixed(width.value()), 0.0),
                    taffy::CompactLength::PERCENT_TAG => {
                        let cell = percent_columns.iter().find(|cell| cell.0 as usize == index);
                        let extra = cell.map_or(0.0, |&(_, _, extra)| extra);
                        (ColumnWidth::Percent(width.value()), extra)
                    }
                    taffy::CompactLength::AUTO_TAG | taffy::CompactLength::FR_TAG => {
                        (ColumnWidth::Auto, 0.0)
                    }
                    _ => return None,
                })
            })
            .collect();
        // Percentages above 100% in total are scaled down.
        let percentages = fixed_columns.iter_mut().flatten();
        let percentages = percentages.filter_map(|(column, _)| match column {
            ColumnWidth::Percent(p) => Some(p),
            _ => None,
        });
        let mut percentages: Vec<&mut f32> = percentages.collect();
        let total: f32 = percentages.iter().map(|p| **p).sum();
        for p in &mut percentages {
            **p /= total.max(1.0);
        }
        // In the fixed table layout algorithm, percentage column widths resolve against
        // the table's content width minus the horizontal border-spacing between columns,
        // whereas Taffy resolves percentage tracks against the container's inner width
        // (from which only the outer border-spacing has been removed via padding). Fold
        // the inner border-spacing into the percentage using `calc(N% - N * spacing)`.
        let spacing_x = match border_collapse {
            BorderCollapse::Separate => border_spacing.width,
            BorderCollapse::Collapse => 0.0,
        };
        let inner_spacing = spacing_x * num_columns.saturating_sub(1) as f32;
        let mut percent_track = |percent: f32, extra: f32| -> TrackSizingFunction {
            let extra = extra - percent * inner_spacing;
            if extra == 0.0 {
                style_helpers::percent(percent)
            } else {
                percent_plus_length(&mut calc_values, percent, extra)
            }
        };

        for column in column_sizes.iter_mut() {
            if column.max.is_auto() {
                *column = remaining_column;
            } else if column.max.into_raw().tag() == taffy::CompactLength::PERCENT_TAG {
                *column = percent_track(column.max.into_raw().value(), 0.0);
            }
        }

        // Percentage widths on cells apply to the cell's content box, so the
        // cell's horizontal padding and border must be added to the column width.
        for (col_idx, percent, extra) in percent_columns {
            if let Some(column) = column_sizes.get_mut(col_idx as usize) {
                *column = percent_track(percent, extra);
            }
        }
    }

    style.grid_template_columns = column_sizes.into_iter().map(|dim| dim.into()).collect();
    // A row's `height` is a minimum: the row grows to fit the content of its cells.
    // Excess table height is distributed to unconstrained rows (via the stretching of
    // `auto` tracks) if there are any, and to all rows otherwise. So constrained rows
    // use a `max-content` (rather than `auto`) maximum when there are unconstrained rows.
    let has_unconstrained_rows = rows.iter().any(|row| !row.is_constrained);
    style.grid_template_rows = rows
        .iter()
        .map(|row| {
            let min = match row.height {
                Some(height) => style_helpers::length(height),
                None => style_helpers::auto(),
            };
            let max = if row.is_constrained && has_unconstrained_rows {
                style_helpers::max_content()
            } else {
                style_helpers::auto()
            };
            style_helpers::minmax(min, max)
        })
        .collect();

    // Without columns there is nothing to space out in the rows, and they are empty then unless
    // they have a height.
    let has_rows = num_columns > 0 && !rows.is_empty() || rows.iter().any(|r| r.height.is_some());
    let border_spacing = taffy::Size {
        width: if num_columns > 0 {
            border_spacing.width
        } else {
            0.0
        },
        height: if has_rows { border_spacing.height } else { 0.0 },
    };
    let gaps = cell_gaps(
        border_collapse,
        border_spacing,
        first_cell_border.as_deref(),
    );
    style.gap = gaps.map(style_helpers::length);
    if border_collapse == BorderCollapse::Separate {
        // In the separated borders model, `border-spacing` also applies between
        // the table border and the outermost cells, in addition to between cells.
        let padding = style.padding.resolve_or_zero(None, resolve_calc_value);
        style.padding = taffy::Rect {
            left: style_helpers::length(padding.left + gaps.width),
            right: style_helpers::length(padding.right + gaps.width),
            top: style_helpers::length(padding.top + gaps.height),
            bottom: style_helpers::length(padding.bottom + gaps.height),
        };
    }

    if border_collapse == BorderCollapse::Collapse {
        // A table with collapsed borders has no padding (CSS 2.1 17.6.2)
        style.padding = taffy::Rect::ZERO.map(style_helpers::length);
        style.border = taffy::Rect {
            left: style.gap.width,
            right: style.gap.width,
            top: style.gap.height,
            bottom: style.gap.height,
        };
    }

    let tracks = style.grid_template_columns.as_track_list();
    let num_tracks = tracks.map_or(0, |tracks| tracks.len());
    let hidden_tracks = find_hidden_tracks(doc, table_root_node_id, &rows, &columns, num_tracks);
    for cell in &cells {
        let hides = (hidden_tracks.as_ref()).is_some_and(|tracks| tracks.hides(cell));
        let cuts = (hidden_tracks.as_ref()).is_some_and(|tracks| tracks.cuts(cell));
        let node = &mut doc.nodes[cell.node_id];
        if node.flags.contains(NodeFlags::CUT_CELL) != cuts {
            // A box that clips its content has other paint lists. The cell itself may be unchanged.
            node.insert_damage(RestyleDamage::REBUILD_STACKING_CONTEXT);
        }
        node.flags.set(NodeFlags::CUT_CELL, cuts);
        node.flags.set(NodeFlags::COLLAPSED_CELL, hides);
    }

    if collapsed {
        style.size.height = style_helpers::length(0.);
        style.min_size.height = style_helpers::length(0.);
        style.border = taffy::Rect::ZERO.map(style_helpers::length);
        // No rows or columns to separate from the edges.
        style.padding = doc.nodes[table_root_node_id].layout_style().padding();
    }
    doc.nodes[table_root_node_id].children = children;
    // Header/footer reordering affects rows, not the order of captions on each side.
    let bottom = |id: NodeId| {
        *doc.nodes[id].primary_styles().unwrap().get_caption_side() == CaptionSide::Bottom
    };
    captions.sort_by(|&a, &b| {
        bottom(a)
            .cmp(&bottom(b))
            .then_with(|| doc.compare_document_order(a, b))
    });
    let top_caption_count = captions.partition_point(|&id| !bottom(id));
    let (top, bottom) = captions.split_at(top_caption_count);
    let layout_children = top
        .iter()
        .copied()
        .chain(cells.iter().map(|cell| cell.node_id))
        .chain(bottom.iter().copied())
        .chain(oof_children.iter().map(|(node_id, _)| *node_id))
        .collect();

    (
        TableContext {
            style,
            collapsed,
            cells,
            captions,
            top_caption_count,
            grid_insets: AtomicRefCell::new(taffy::Rect::ZERO),
            oof_children,
            rows,
            columns,
            computed_grid_info: AtomicRefCell::new(None),
            row_shifts: AtomicRefCell::new(Vec::new()),
            hidden_tracks,
            border_collapse,
            border_style: first_cell_border,
            is_fixed,
            fixed_columns,
            calc_values,
        },
        layout_children,
    )
}

/// The tracks with `visibility: collapse`. Rows are hidden along with their group, whatever their own
/// `visibility` is. Columns only inherit it from their group, as in browsers.
fn find_hidden_tracks(
    doc: &BaseDocument,
    table: NodeId,
    rows: &[TableRow],
    columns: &[TableColumn],
    num_columns: usize,
) -> Option<HiddenTracks> {
    let is_row_hidden = |row: &TableRow| match row.node_id.or(row.group) {
        Some(part) => doc.nodes[part].is_in_collapsed_part(),
        // An anonymous row inherits it from the table
        None => doc.nodes[table].is_collapsed_part(),
    };
    let is_column_hidden = |index: usize| {
        let column = columns.get(index);
        column.is_some_and(|column| doc.nodes[column.node_id].is_collapsed_part())
    };
    let tracks = HiddenTracks {
        rows: HiddenAxis::new(rows.iter().map(is_row_hidden)),
        columns: HiddenAxis::new((0..num_columns).map(is_column_hidden)),
    };
    (tracks.rows.any() || tracks.columns.any()).then_some(tracks)
}

/// Merges the columns that no cell starts in, and that have no size of their own, into the
/// column before them. Otherwise they would take a share of the table's width.
///
/// See <https://drafts.csswg.org/css-tables-3/#track-merging>
fn merge_columns_without_cells(
    cells: &mut [TableCell],
    columns: &mut Vec<TableColumn>,
    column_sizes: &mut Vec<TrackSizingFunction>,
) {
    let mut is_kept: Vec<bool> = column_sizes
        .iter()
        .map(|size| *size != style_helpers::auto())
        .collect();
    if let Some(first) = is_kept.first_mut() {
        *first = true;
    }
    for cell in cells.iter() {
        if let Some(is_kept) = is_kept.get_mut(cell.column as usize) {
            *is_kept = true;
        }
    }
    if !is_kept.contains(&false) {
        return;
    }

    // The new index of each column, and of the end of the last one
    let mut indices: Vec<u16> = Vec::with_capacity(is_kept.len() + 1);
    let mut index = 0;
    for &is_kept in &is_kept {
        indices.push(index);
        index += u16::from(is_kept);
    }
    indices.push(index);

    for cell in cells.iter_mut() {
        let end = (cell.column as usize + cell.colspan as usize).min(is_kept.len());
        let column = indices[cell.column as usize];
        cell.colspan = indices[end].saturating_sub(column).max(1);
        cell.column = column;
        cell.style.grid_column = grid_column(column, cell.colspan);
    }
    let mut kept = is_kept.iter();
    column_sizes.retain(|_| *kept.next().unwrap_or(&true));
    let mut kept = is_kept.iter();
    columns.retain(|_| *kept.next().unwrap_or(&true));
}

/// Collect `<col>` elements (and `display: table-column` elements) along with their
/// widths, which take precedence over cell widths in the fixed table layout algorithm.
/// Columns without a specified width are recorded as `auto`.
fn collect_columns(
    doc: &mut BaseDocument,
    node_id: NodeId,
    wm: WritingMode,
    columns: &mut Vec<TableColumn>,
    column_sizes: &mut Vec<TrackSizingFunction>,
) {
    let node = &doc.nodes[node_id];
    if !node.is_element() {
        return;
    }
    let Some(display) = node.display_style() else {
        return;
    };

    match display.inside() {
        DisplayInside::TableColumnGroup if has_table_part(doc, node, true) => {
            let first_column = columns.len();
            let children = std::mem::take(&mut doc.nodes[node_id].children);
            for child_id in children.iter().copied() {
                collect_columns(doc, child_id, wm, columns, column_sizes);
            }
            doc.nodes[node_id].children = children;
            for column in &mut columns[first_column..] {
                column.group.get_or_insert(node_id);
            }
        }
        // A group without columns stands for as many as its `span`
        DisplayInside::TableColumn | DisplayInside::TableColumnGroup => {
            let style = table_taffy_style(&node.primary_styles().unwrap(), wm);
            let span: u16 = node
                .attr(local_name!("span"))
                .and_then(parse_colspan)
                .unwrap_or(1);
            let column: TrackSizingFunction = match style.size.width.tag() {
                taffy::CompactLength::LENGTH_TAG => {
                    // A definite `max-width` clamps the column width; a zero width is treated as auto
                    let mut width = style.size.width.value();
                    if style.max_size.width.into_raw().tag() == taffy::CompactLength::LENGTH_TAG {
                        width = width.min(style.max_size.width.into_raw().value());
                    }
                    if width > 0.0 {
                        style_helpers::length(width)
                    } else {
                        style_helpers::auto()
                    }
                }
                taffy::CompactLength::PERCENT_TAG => {
                    style_helpers::percent(style.size.width.value())
                }
                // Browsers treat calc() widths on columns as auto
                _ => style_helpers::auto(),
            };
            // A definite `min-width` on a column acts as a floor on its width
            let column = match style.min_size.width.into_raw().tag() {
                taffy::CompactLength::LENGTH_TAG if column.max.is_auto() => style_helpers::minmax(
                    style_helpers::length(style.min_size.width.into_raw().value()),
                    style_helpers::auto(),
                ),
                _ => column,
            };
            for _ in 0..span {
                columns.push(TableColumn {
                    node_id,
                    group: None,
                });
                column_sizes.push(column);
            }
        }
        _ => {}
    }
}

/// Whether a child of a table, row group or row belongs in an anonymous cell because it is not a
/// table part, or not one that can be in the box `around` it. `open` says that the child before it
/// is in such a cell.
fn goes_in_anonymous_cell(
    doc: &BaseDocument,
    node: &Node,
    around: DisplayInside,
    open: bool,
) -> bool {
    let Some(display) = node.display_style() else {
        // White space alone generates no cell, but is kept between the boxes in one
        // (https://drafts.csswg.org/css-tables-3/#fixup-algorithm).
        return matches!(node.data, crate::NodeData::Text(_))
            && (open || !node.is_whitespace_node());
    };
    match display.inside() {
        DisplayInside::None => false,
        // Not looked through if it can go into the cell as a whole, so that its text keeps
        // the style it inherits from the node.
        DisplayInside::Contents => {
            has_table_part(doc, node, false) && !contents_hold_internal_box(doc, node)
        }
        _ if node.is_out_of_flow() => open,
        _ => !is_internal_table_box(display) || is_misplaced_part(display, around),
    }
}

/// Whether a table part is in a row or row group that cannot have it as a child. It goes into an
/// anonymous cell, with an anonymous table of its own. Captions are given to the table instead.
fn is_misplaced_part(display: Display, around: DisplayInside) -> bool {
    match around {
        _ if display.outside() == DisplayOutside::TableCaption => false,
        DisplayInside::TableRow => display.inside() != DisplayInside::TableCell,
        DisplayInside::TableRowGroup
        | DisplayInside::TableHeaderGroup
        | DisplayInside::TableFooterGroup => !matches!(
            display.inside(),
            DisplayInside::TableRow | DisplayInside::TableCell
        ),
        _ => false,
    }
}

fn is_internal_table_box(display: Display) -> bool {
    matches!(
        display.outside(),
        DisplayOutside::TableCaption | DisplayOutside::InternalTable
    )
}

/// Whether a `display: contents` node adds rows, cells or other table parts to the table around it
fn contents_hold_internal_box(doc: &BaseDocument, node: &Node) -> bool {
    let children = node.children.iter().copied();
    let mut children = children.chain(node.before()).chain(node.after());
    children.any(|id| {
        let child = &doc.nodes[id];
        child.display_style().is_some_and(|display| {
            if display.inside() == DisplayInside::Contents {
                contents_hold_internal_box(doc, child)
            } else {
                is_internal_table_box(display)
            }
        })
    })
}

/// Create an anonymous cell around a child of a table, row group or row, which owns the cell.
fn wrap_in_anonymous_cell(doc: &mut BaseDocument, child_id: NodeId) -> NodeId {
    let parent = doc.nodes[child_id].parent.unwrap();
    let cell = doc.create_anonymous_box(parent, &PseudoElement::ServoAnonymousTableCell);
    doc.nodes[parent].anonymous_blocks.push(cell);
    // The new box carries damage, so the pass that clears it must come by.
    doc.nodes[parent].mark_damaged();
    doc.nodes[cell].children.push(child_id);
    cell
}

#[allow(clippy::too_many_arguments)]
fn collect_table_cells<const VERTICAL_ROWS: bool>(
    doc: &mut BaseDocument,
    node_id: NodeId,
    around: DisplayInside,
    wm: WritingMode,
    is_fixed: bool,
    border_collapse: BorderCollapse,
    border_spacing: taffy::Size<f32>,
    row: &mut u32,
    cursor: &mut ColumnCursor,
    cells: &mut Vec<TableCell>,
    captions: &mut Vec<NodeId>,
    oof_children: &mut Vec<(NodeId, taffy::Position)>,
    rows: &mut Vec<TableRow>,
    columns: &mut Vec<TrackSizingFunction>,
    first_cell_border: &mut Option<ServoArc<Border>>,
    percent_columns: &mut Vec<(u16, f32, f32)>,
) {
    // CSS 2.1 17.2.1: consecutive children that are not table parts share an anonymous cell.
    let node = &doc.nodes[node_id];
    let is_wrapped = goes_in_anonymous_cell(doc, node, around, cursor.open_cell.is_some());
    let mut node_id = node_id;
    if is_wrapped {
        if let Some(cell) = cursor.open_cell {
            doc.nodes[cell].children.push(node_id);
            return;
        }
        node_id = wrap_in_anonymous_cell(doc, node_id);
    }

    let node = &mut doc.nodes[node_id];

    if node.element_data().is_none() {
        return;
    }

    let Some(display) = node.display_style() else {
        #[cfg(feature = "tracing")]
        tracing::info!("Ignoring table descendent because it has no styles");
        return;
    };

    // display:contents also has no outer box, but its children still participate.
    if display.is_none() {
        node.remove_damage(CONSTRUCT_DESCENDENT | CONSTRUCT_FC | CONSTRUCT_BOX);
        doc.discard_layout_box(node_id);
        return;
    }

    // Absolutely positioned boxes are out-of-flow: they are laid out by their containing
    // block rather than as part of the table grid.
    let position = node.primary_styles().unwrap().clone_position();
    if position.is_absolutely_positioned() {
        oof_children.push((node_id, stylo_taffy::convert::position(position)));
        return;
    }

    if display.outside() == DisplayOutside::TableCaption {
        cursor.close_run();
        captions.push(node_id);
        return;
    }

    match display.inside() {
        DisplayInside::TableRowGroup
        | DisplayInside::TableHeaderGroup
        | DisplayInside::TableFooterGroup
        | DisplayInside::Contents => {
            node.remove_damage(CONSTRUCT_DESCENDENT | CONSTRUCT_FC | CONSTRUCT_BOX);
            doc.discard_layout_box(node_id);
            let is_group = display.inside() != DisplayInside::Contents;
            if is_group {
                cursor.end_row_group(cells, rows);
            }
            let around = if is_group { display.inside() } else { around };
            let first_row = rows.len();
            iter_children_and_pseudos!(doc.nodes[node_id], |child_id| {
                collect_table_cells::<VERTICAL_ROWS>(
                    doc,
                    child_id,
                    around,
                    wm,
                    is_fixed,
                    border_collapse,
                    border_spacing,
                    row,
                    cursor,
                    cells,
                    captions,
                    oof_children,
                    rows,
                    columns,
                    first_cell_border,
                    percent_columns,
                );
            });
            if is_group {
                cursor.end_row_group(cells, rows);
                for row in &mut rows[first_row..] {
                    row.group.get_or_insert(node_id);
                }
            }
        }
        DisplayInside::TableRow => {
            node.remove_damage(CONSTRUCT_DESCENDENT | CONSTRUCT_FC | CONSTRUCT_BOX);
            *row += 1;
            cursor.start_row(RowKind::Element);

            let height = node.primary_styles().and_then(|style| {
                let height = stylo_taffy::convert::dimension(if VERTICAL_ROWS {
                    &style.get_position().width
                } else {
                    style.get_height()
                });
                (height.tag() == taffy::CompactLength::LENGTH_TAG).then(|| height.value())
            });
            rows.push(TableRow {
                node_id: Some(node_id),
                group: None,
                height,
                is_constrained: height.is_some(),
            });

            doc.discard_layout_box(node_id);
            iter_children_and_pseudos!(doc.nodes[node_id], |child_id| {
                collect_table_cells::<VERTICAL_ROWS>(
                    doc,
                    child_id,
                    DisplayInside::TableRow,
                    wm,
                    is_fixed,
                    border_collapse,
                    border_spacing,
                    row,
                    cursor,
                    cells,
                    captions,
                    oof_children,
                    rows,
                    columns,
                    first_cell_border,
                    percent_columns,
                );
            });
            cursor.open_row = None;
            cursor.open_cell = None;
        }
        DisplayInside::TableCell => {
            // node.remove_damage(CONSTRUCT_DESCENDENT | CONSTRUCT_FC | CONSTRUCT_BOX);
            if cursor.open_row.is_none() {
                *row += 1;
                cursor.start_row(RowKind::Anonymous);
                rows.push(TableRow {
                    node_id: None,
                    group: None,
                    height: None,
                    is_constrained: false,
                });
            }
            cursor.open_cell = is_wrapped.then_some(node_id);
            let stylo_style = &node.primary_styles().unwrap();
            let colspan: u16 = node
                .attr(local_name!("colspan"))
                .and_then(parse_colspan)
                .unwrap_or(1);
            // 0 stands for all rows left in the row group (see `end_row_group`)
            let rowspan: u32 = node
                .attr(local_name!("rowspan"))
                .and_then(parse_span)
                .map(|v| if v == 0 { u32::MAX } else { v.min(MAX_ROWSPAN) })
                .unwrap_or(1);
            let mut style = table_taffy_style(stylo_style, wm);
            let col = cursor.next_free();

            let border = style.border.resolve_or_zero(None, resolve_calc_value);
            let border_width = border.left + border.right;

            // In the collapsed borders model the borders are laid out as gutters between
            // the cells (see the table's `gap`) rather than as part of the cells
            if border_collapse == BorderCollapse::Collapse {
                style.border = taffy::Rect::ZERO.map(style_helpers::length);
            }

            if first_cell_border.is_none() && !is_wrapped {
                *first_cell_border = Some(stylo_style.clone_border());
            }

            // In the fixed table layout algorithm the widths of columns are not
            // affected by cell contents, so cells must not impose a min-content
            // floor on their tracks.
            if is_fixed {
                style.min_size.width = style_helpers::length(0.0);
            }

            // In the automatic layout, the width of a spanning cell is for all of its columns
            // together (see `auto_layout_style`)
            if *row == 1 && (is_fixed || colspan == 1) {
                let span = colspan as f32;
                let extra = match style.box_sizing {
                    taffy::BoxSizing::ContentBox => {
                        let padding = style.padding.resolve_or_zero(None, resolve_calc_value);
                        let border = style.border.resolve_or_zero(None, resolve_calc_value);
                        padding.left + padding.right + border.left + border.right
                    }
                    taffy::BoxSizing::BorderBox => 0.0,
                };
                // The width is divided over the columns, less the spacing between them.
                let column: TrackSizingFunction = match style.size.width.tag() {
                    taffy::CompactLength::LENGTH_TAG => {
                        let border = first_cell_border.as_deref();
                        let gap = cell_gaps(border_collapse, border_spacing, border).width;
                        let width = style.size.width.value() + extra - gap * (span - 1.0);
                        style_helpers::length((width / span).max(0.0))
                    }
                    taffy::CompactLength::PERCENT_TAG if is_fixed => {
                        style_helpers::percent(style.size.width.value() / span)
                    }
                    taffy::CompactLength::PERCENT_TAG | taffy::CompactLength::AUTO_TAG => {
                        style_helpers::auto()
                    }
                    _ if colspan > 1 => style_helpers::auto(),
                    // Dimension values are always length, percentage, auto or calc(),
                    // so any other tag is a calc() value. Pass it through so that
                    // Taffy resolves it against the table's inner width.
                    _ => style.size.width.into(),
                };
                let end = col.saturating_add(colspan) as usize;
                if columns.len() < end {
                    columns.resize(end, style_helpers::auto());
                }
                for (index, size) in columns.iter_mut().enumerate().take(end).skip(col as usize) {
                    // Column widths from `<col>` elements take precedence over cell widths
                    if !size.max.is_auto() || column.max.is_auto() {
                        continue;
                    }
                    *size = column;
                    if column.max.into_raw().tag() == taffy::CompactLength::PERCENT_TAG {
                        // The padding only comes on top of a percentage for a single column.
                        // Resolved in `build_table_context` once the column count is known.
                        let extra = if colspan == 1 { extra } else { 0.0 };
                        percent_columns.push((index as u16, column.max.into_raw().value(), extra));
                    }
                }
            }

            // The margin properties do not apply to table-internal elements
            style.margin = taffy::Rect::ZERO.map(style_helpers::length);
            // `move_relative_parts` applies them: percentages do not refer to the grid area.
            style.inset = taffy::Rect::auto();

            style.grid_column = grid_column(col, colspan);
            // `end_row_group` sets the row
            // CSS 2.1 §17.5.3: a cell height is a floor on the row, not a
            // definite grid item size. Let the cell stretch to the final track.
            let height = style.size.height.maybe_resolve(None, resolve_calc_value);
            if height.is_some() {
                style.size.height = style_helpers::auto();
            }

            let width = match style.size.width.tag() {
                taffy::CompactLength::LENGTH_TAG => {
                    let len = style.size.width.value();
                    ColumnWidth::Fixed(match style.box_sizing {
                        taffy::BoxSizing::ContentBox => {
                            let padding = style.padding.resolve_or_zero(None, resolve_calc_value);
                            let border = style.border.resolve_or_zero(None, resolve_calc_value);
                            len + padding.left + padding.right + border.left + border.right
                        }
                        taffy::BoxSizing::BorderBox => len,
                    })
                }
                taffy::CompactLength::PERCENT_TAG if style.size.width.value() > 0.0 => {
                    ColumnWidth::Percent(style.size.width.value())
                }
                _ => ColumnWidth::Auto,
            };
            style.size.width = style_helpers::auto();
            cells.push(TableCell {
                node_id,
                row: row.saturating_sub(1),
                column: col,
                colspan: colspan.max(1),
                rowspan,
                width,
                height,
                border_width,
                style,
            });

            cursor.place(colspan, rowspan);
        }
        // Only columns are left, which `collect_columns` has handled.
        _ => {
            cursor.close_run();
            node.remove_damage(CONSTRUCT_DESCENDENT | CONSTRUCT_FC | CONSTRUCT_BOX);
            // A previously laid-out subtree may now be ignored by the table.
            doc.iter_subtree_mut(node_id, |id, doc| doc.discard_layout_box(id));
        }
    }
}

impl TableTreeWrapper<'_, '_> {
    /// Lay out the grid, with the columns sized by [`Self::auto_layout_style`] for these inputs.
    fn layout_grid(&mut self, id: taffy::NodeId, mut inputs: LayoutInput) -> LayoutOutput {
        self.style_override = None;
        let only_width =
            inputs.run_mode == RunMode::ComputeSize && inputs.axis == RequestedAxis::Horizontal;
        if self.ctx.is_fixed && inputs.known_dimensions.width.is_none() && !only_width {
            // Percentage columns need the width of the table, which may depend on their content. Taffy
            // sizes them again once it is known, but not in a measurement: that has too few rows of text.
            let measure = LayoutInput {
                run_mode: RunMode::ComputeSize,
                axis: RequestedAxis::Horizontal,
                requested_baselines: RequestedBaselines::NONE,
                ..inputs
            };
            inputs.known_dimensions.width = Some(self.layout_grid(id, measure).size.width);
            self.style_override = None;
        }
        self.style_override = self.auto_layout_style(inputs);
        if inputs.known_dimensions.width.is_some() {
            // It may be more than `max-width`, to make room for the columns and captions
            let ctx = &self.ctx;
            let style = self.style_override.get_or_insert_with(|| ctx.style.clone());
            style.min_size.width = style_helpers::auto();
            style.max_size.width = style_helpers::auto();
        }
        // A flex container leaves out the size that it knows, but not this one. The automatic
        // minimum size is the height of the rows alone.
        if self.is_measured_by_parent && inputs.available_space.height != AvailableSpace::MinContent
        {
            inputs.sizing_mode = taffy::SizingMode::InherentSize;
        }
        self.resolve_height_keywords(id, inputs);
        self.make_room_for_rows(id, &mut inputs);
        // The width that the table asks for is that of all columns
        if self.ctx.hidden_tracks.is_some() && !only_width {
            return self.layout_visible_tracks(id, inputs);
        }
        compute_grid_layout(self, id, inputs)
    }

    /// Lay out the grid with all of its tracks, then take out the hidden ones. They count for the
    /// sizes of the others, but the cells are laid out with what is left (CSS 2.1 17.5.5).
    fn layout_visible_tracks(&mut self, id: taffy::NodeId, inputs: LayoutInput) -> LayoutOutput {
        let ctx = Arc::clone(&self.ctx);
        let tracks = ctx.hidden_tracks.as_ref().unwrap();
        let run_mode = inputs.run_mode;
        self.full_grid = Some(FullGrid {
            cells: vec![(LayoutInput::HIDDEN, Layout::new()); ctx.cells.len()],
            info: None,
        });
        // A measurement does not tell where the tracks are
        let full = LayoutInput {
            run_mode: RunMode::PerformLayout,
            ..inputs
        };
        let mut output = compute_grid_layout(self, id, full);
        let grid = self.full_grid.take().unwrap();
        let Some(mut info) = grid.info else {
            return output;
        };

        let columns = info.columns.positions.clone();
        let rows = info.rows.positions.clone();
        let is_rtl = ctx.style.direction.is_rtl();
        let mut saved = Size {
            width: tracks.columns.take_out(&mut info.columns.positions, is_rtl),
            height: tracks.rows.take_out(&mut info.rows.positions, false),
        };
        if self.keeps_width {
            saved.width = 0.0;
        } else if is_rtl {
            for column in &mut info.columns.positions {
                *column = column.map(|x| x - saved.width);
            }
        }
        output.size = output.size - saved;
        if let Some(area) = &mut output.oof_positioning_area {
            area.size = area.size - saved;
        }

        // The cells in the rows that give the table its baselines: column, baseline, bottom edge
        let (mut first_row, mut last_row) = (Vec::new(), Vec::new());
        for (index, (mut inputs, mut layout)) in grid.cells.into_iter().enumerate() {
            let cell = &ctx.cells[index];
            let old = cell.area(&columns, &rows);
            let new = cell.area(&info.columns.positions, &info.rows.positions);
            let (Some(old), Some(mut new)) = (old, new) else {
                continue;
            };
            if tracks.rows.is_hidden(cell.row as usize) {
                new.bottom = new.top;
            }
            layout.location.x += new.left - old.left;
            layout.location.y += new.top - old.top;
            let mut loss = Size::ZERO;
            if tracks.columns.count_in(cell.columns()) > 0 {
                loss.width = (old.right - old.left) - (new.right - new.left);
            }
            if tracks.rows.count_in(cell.rows()) > 0 {
                loss.height = (old.bottom - old.top) - (new.bottom - new.top);
            }
            let cut = |size: Size<Option<f32>>| {
                size.zip_map(loss, |size, loss| size.map(|size| (size - loss).max(0.0)))
            };
            layout.size = (layout.size - loss).map(|size| size.max(0.0));
            inputs.known_dimensions = cut(inputs.known_dimensions);
            inputs.parent_size = cut(inputs.parent_size);
            inputs.available_space =
                (inputs.available_space).zip_map(loss, |space, loss| space.maybe_sub(loss));
            inputs.run_mode = run_mode;
            let requested = inputs.requested_baselines;
            if inputs.run_mode == RunMode::ComputeSize && requested.is_empty() {
                continue;
            }
            let cell_output = self.compute_child_layout(index.into(), inputs);
            if inputs.run_mode == RunMode::PerformLayout {
                layout.scrollable_overflow_rect = cell_output.scrollable_overflow_rect;
                self.set_unrounded_layout(index.into(), &layout);
            }
            let bottom = layout.location.y + layout.size.height;
            let baseline = |baseline: Option<f32>| {
                (cell.column, baseline.map(|y| layout.location.y + y), bottom)
            };
            if requested.first() {
                first_row.push(baseline(cell_output.baselines.first()));
            }
            if requested.last() {
                last_row.push(baseline(cell_output.baselines.last()));
            }
        }
        // Those that end in a row can start in others, so they are not in the order of their columns
        last_row.sort_by_key(|&(column, ..)| std::cmp::Reverse(column));
        let baseline = |row: Vec<(u16, Option<f32>, f32)>| {
            let found = row.iter().find_map(|&(_, baseline, _)| baseline);
            found.or(row.first().map(|&(.., bottom)| bottom))
        };
        output.baselines = Baselines::new(baseline(first_row), baseline(last_row));
        if run_mode == RunMode::PerformLayout {
            *ctx.computed_grid_info.borrow_mut() = Some(info);
        }
        output
    }

    /// Replace the sizing keywords in `min-height` and `max-height`, which flex and grid containers apply
    /// to their items. `stretch` is not supported for tables with captions.
    fn resolve_height_keywords(&mut self, id: taffy::NodeId, inputs: LayoutInput) {
        let style = self.style_override.as_ref().unwrap_or(&self.ctx.style);
        let limits =
            style.min_size.height.is_sizing_keyword() || style.max_size.height.is_sizing_keyword();
        if !limits || self.is_flex_or_grid_item(id) {
            return;
        }
        let is_out_of_flow = self.doc.nodes[crate::dom_node_id(id)]
            .layout_style()
            .position()
            .is_out_of_flow();
        let edges = |rect: taffy::Rect<taffy::LengthPercentage>| {
            rect.resolve_or_zero(inputs.parent_size.width, resolve_calc_value)
                .vertical_axis_sum()
        };
        let margin = style
            .margin
            .resolve_or_zero(inputs.parent_size.width, resolve_calc_value);
        let stretch = match inputs.available_space.height {
            _ if !self.ctx.captions.is_empty() => None,
            AvailableSpace::Definite(height) if is_out_of_flow => Some(height),
            _ => (inputs.parent_size.height).map(|height| height - margin.vertical_axis_sum()),
        };
        let adjustment = match style.box_sizing {
            taffy::BoxSizing::ContentBox => edges(style.padding) + edges(style.border),
            taffy::BoxSizing::BorderBox => 0.0,
        };
        let resolve = |limit: taffy::Dimension| match (limit.tag(), stretch) {
            (taffy::CompactLength::STRETCH_TAG, Some(height)) => {
                style_helpers::length((height - adjustment).max(0.0))
            }
            (taffy::CompactLength::STRETCH_TAG, None) => style_helpers::auto(),
            // The height of the rows is the least in any case
            _ if limit.is_sizing_keyword() => style_helpers::length(0.0),
            _ => limit,
        };
        let (min, max) = (
            resolve(style.min_size.height),
            resolve(style.max_size.height),
        );
        let mut style = style.clone();
        (style.min_size.height, style.max_size.height) = (min, max);
        self.style_override = Some(style);
    }

    /// Raise the minimum height of the table to the height of its rows: its `height` and
    /// `max-height` never make it shorter than them (CSS 2.1 17.5.3), nor does a height that
    /// the parent gives it.
    fn make_room_for_rows(&mut self, id: taffy::NodeId, inputs: &mut LayoutInput) {
        let style = self.style_override.as_ref().unwrap_or(&self.ctx.style);
        let is_auto = style.size.height.is_auto()
            && style.max_size.height.is_auto()
            && inputs.known_dimensions.height.is_none();
        let only_width =
            inputs.run_mode == RunMode::ComputeSize && inputs.axis == RequestedAxis::Horizontal;
        if is_auto || only_width {
            return;
        }
        let mut style = style.clone();
        let mut content = style.clone();
        content.size.height = style_helpers::auto();
        content.max_size.height = style_helpers::auto();
        self.style_override = Some(content);
        let mut measure = LayoutInput {
            run_mode: RunMode::ComputeSize,
            axis: RequestedAxis::Vertical,
            requested_baselines: RequestedBaselines::NONE,
            ..*inputs
        };
        measure.known_dimensions.height = None;
        let mut rows = compute_grid_layout(self, id, measure).size.height;
        if let Some(height) = &mut inputs.known_dimensions.height {
            *height = height.max(rows);
            self.style_override = Some(style);
            return;
        }
        let parent_size = inputs.parent_size;
        if style.box_sizing == taffy::BoxSizing::ContentBox {
            let padding = style
                .padding
                .resolve_or_zero(parent_size.width, resolve_calc_value);
            let border = style
                .border
                .resolve_or_zero(parent_size.width, resolve_calc_value);
            rows -= (padding + border).sum_axes().height;
        }
        let min = style
            .min_size
            .height
            .maybe_resolve(parent_size.height, resolve_calc_value)
            .unwrap_or(0.0);
        style.min_size.height = style_helpers::length(min.max(rows));
        self.style_override = Some(style);
    }

    /// Lay out the grid, then apply the relative positions, which do not change it.
    fn layout_and_move_grid(&mut self, id: taffy::NodeId, mut inputs: LayoutInput) -> LayoutOutput {
        if self.ctx.hidden_tracks.is_some()
            && let Some(height) = inputs.known_dimensions.height
        {
            // A height that the parent has measured is without the hidden rows, which would take
            // their part of it once more.
            let mut own = inputs;
            own.known_dimensions.height = None;
            let measure = LayoutInput {
                run_mode: RunMode::ComputeSize,
                axis: RequestedAxis::Both,
                requested_baselines: RequestedBaselines::NONE,
                ..own
            };
            if (self.layout_grid(id, measure).size.height - height).abs() < 0.01 {
                inputs = own;
            }
        }
        self.cell_candidates.clear();
        let mut output = self.layout_grid(id, inputs);
        if inputs.run_mode == RunMode::PerformLayout {
            self.move_relative_parts(inputs, &mut output);
        }
        output
    }

    /// Move the cells by the insets of their row groups, their rows and their own if these are
    /// `position: relative`. Each refers to the box of the part around it.
    fn move_relative_parts(&mut self, inputs: LayoutInput, output: &mut LayoutOutput) {
        let ctx = Arc::clone(&self.ctx);
        let style = &ctx.style;
        let parent_width = inputs.parent_size.width;
        let padding = (style.padding).resolve_or_zero(parent_width, resolve_calc_value);
        let border = (style.border).resolve_or_zero(parent_width, resolve_calc_value);
        let rows_size = output.size - (padding + border).sum_axes();
        // The outer border spacing is part of the padding here, but not of what is around it.
        let spacing = match ctx.border_collapse {
            BorderCollapse::Separate => style.gap.map(|gap| gap.into_raw().value()),
            BorderCollapse::Collapse => Size::ZERO,
        };
        let table_height = style.size.height;
        let has_height = table_height.maybe_resolve(inputs.parent_size.height, resolve_calc_value);
        let table_area = Size {
            width: Some(rows_size.width + 2.0 * spacing.width),
            height: has_height.map(|_| rows_size.height + 2.0 * spacing.height),
        };
        let part_area = |height: Option<f32>| Size {
            width: Some(rows_size.width),
            height,
        };
        let is_rtl = style.direction.is_rtl();
        let above = Point {
            x: 0.0,
            y: self.grid_offset,
        };

        let mut shifts: Vec<RowShift> = Vec::with_capacity(ctx.rows.len());
        let mut group = (None, above, None);
        for row in &ctx.rows {
            if row.group != group.0 || row.group.is_none() {
                let shift = row.group.map_or(Point::ZERO, |id| {
                    self.doc.relative_shift(id, table_area, is_rtl)
                });
                let height = row.group.and_then(|id| {
                    let height = self
                        .doc
                        .child_layout_style(&self.doc.nodes[id])
                        .size()
                        .height;
                    (height.tag() == taffy::CompactLength::LENGTH_TAG).then(|| height.value())
                });
                group = (row.group, above + shift, height);
            }
            let shift = row.node_id.map_or(Point::ZERO, |id| {
                self.doc.relative_shift(id, part_area(group.2), is_rtl)
            });
            shifts.push(RowShift {
                group: group.1,
                row: group.1 + shift,
            });
        }

        for cell in &ctx.cells {
            let Some(shift) = shifts.get(cell.row as usize) else {
                continue;
            };
            let area = part_area(ctx.rows[cell.row as usize].height);
            let own = self.doc.relative_shift(cell.node_id, area, is_rtl);
            let shift = Point {
                x: shift.row.x + own.x,
                y: shift.row.y - self.grid_offset + own.y,
            };
            if shift != Point::ZERO {
                let layout = self.doc.nodes[cell.node_id].unrounded_layout_mut();
                layout.location = layout.location + shift;
                let layout = *layout;
                self.note_moved_box(&layout, border);
            }
        }
        *ctx.row_shifts.borrow_mut() = shifts;

        self.cell_candidates.sort_by_key(|&(index, _)| index);
        for (index, mut candidates) in std::mem::take(&mut self.cell_candidates) {
            let cell = &self.doc.nodes[ctx.cells[index].node_id];
            let mut location = cell.unrounded_layout().location;
            location.y -= self.grid_offset;
            candidates.translate(location);
            output.oof_candidates.append(&mut candidates);
        }
    }

    /// Count a box that has been moved as overflow of the table.
    fn note_moved_box(&mut self, layout: &Layout, border: taffy::Rect<f32>) {
        let (x, y) = (
            layout.location.x - border.left,
            layout.location.y - border.top,
        );
        let rect = taffy::Rect {
            left: x,
            right: x + layout.size.width,
            top: y,
            bottom: y + layout.size.height,
        };
        let moved = self.moved_overflow.unwrap_or(taffy::Rect::ZERO);
        self.moved_overflow = Some(moved.union(rect));
    }

    fn wrapper_width(&mut self, id: taffy::NodeId, inputs: LayoutInput) -> f32 {
        // Measure the grid independently: only the captions' outer min-content
        // widths, never their max-content widths, contribute to auto sizing.
        inputs.known_dimensions.width.unwrap_or_else(|| {
            let mut width = self
                .layout_grid(
                    id,
                    LayoutInput {
                        run_mode: RunMode::ComputeSize,
                        axis: RequestedAxis::Horizontal,
                        ..inputs
                    },
                )
                .size
                .width;
            if matches!(
                self.ctx.style.size.width.tag(),
                taffy::CompactLength::AUTO_TAG
                    | taffy::CompactLength::MIN_CONTENT_TAG
                    | taffy::CompactLength::MAX_CONTENT_TAG
                    | taffy::CompactLength::FIT_CONTENT_KEYWORD_TAG
            ) || self.is_flex_minimum(inputs)
            {
                for &caption in &self.ctx.captions {
                    let margin = self
                        .doc
                        .child_layout_style(&self.doc.nodes[caption])
                        .margin()
                        .resolve_or_zero(None, resolve_calc_value);
                    let min = self.doc.compute_child_layout(
                        crate::taffy_node_id(caption),
                        LayoutInput {
                            run_mode: RunMode::ComputeSize,
                            axis: RequestedAxis::Horizontal,
                            available_space: Size {
                                width: AvailableSpace::MinContent,
                                height: AvailableSpace::MaxContent,
                            },
                            ..LayoutInput::HIDDEN
                        },
                    );
                    width = width.max(min.size.width + margin.horizontal_axis_sum());
                }
            }
            width
        })
    }

    pub(super) fn layout(&mut self, id: taffy::NodeId, mut inputs: LayoutInput) -> LayoutOutput {
        if self.ctx.has_hidden_columns() {
            // These parents give the table the width that they have measured, or one of their own, and
            // do not look at the one that it is laid out with.
            let keeps_width = self.is_flex_or_grid_item(id)
                || self.doc.nodes[crate::dom_node_id(id)].is_out_of_flow();
            let is_measured = inputs.run_mode == RunMode::ComputeSize;
            self.keeps_width =
                keeps_width && (is_measured || inputs.known_dimensions.width.is_some());
        }
        if self.ctx.captions.is_empty() {
            return self.layout_and_move_grid(id, inputs);
        }

        let width = self.wrapper_width(id, inputs);
        if inputs.run_mode == RunMode::ComputeSize && inputs.axis == RequestedAxis::Horizontal {
            return LayoutOutput::from_outer_size(Size { width, height: 0. });
        }

        let height = self
            .ctx
            .style
            .size
            .height
            .maybe_resolve(inputs.parent_size.height, resolve_calc_value);
        let mut caption_width = width;
        if self.ctx.has_hidden_columns() && !self.keeps_width {
            let mut measure = inputs;
            measure.known_dimensions.width = Some(width);
            measure.run_mode = RunMode::ComputeSize;
            measure.axis = RequestedAxis::Both;
            measure.requested_baselines = RequestedBaselines::NONE;
            caption_width = self.layout_grid(id, measure).size.width;
        }
        let (top, bottom) = self.ctx.captions.split_at(self.ctx.top_caption_count);
        let is_rtl = self.ctx.style.direction.is_rtl();
        let (above, mut candidates) = layout_captions(
            self.doc,
            top,
            0,
            caption_width,
            height,
            is_rtl,
            inputs.run_mode,
        );
        let (below, mut trailing) = layout_captions(
            self.doc,
            bottom,
            top.len() + self.ctx.cells.len(),
            caption_width,
            height,
            is_rtl,
            inputs.run_mode,
        );
        self.grid_offset = above;
        let caption_height = above + below;
        inputs.known_dimensions.width = Some(width);
        inputs.sizing_mode = taffy::SizingMode::InherentSize;
        // A flex/grid parent may have already sized the whole wrapper.
        inputs.known_dimensions.height = if height.is_some() {
            None
        } else {
            inputs
                .known_dimensions
                .height
                .map(|h| (h - caption_height).max(0.))
        };
        let mut output = self.layout_and_move_grid(id, inputs);
        let grid_end = above + output.size.height;
        output.size.height = (grid_end + below).max(0.);
        output.baselines = Baselines::new(
            output.baselines.first().map(|b| b + above),
            output.baselines.last().map(|b| b + above),
        );
        if inputs.run_mode == RunMode::PerformLayout {
            let wm = table_wm(self.doc, crate::dom_node_id(id));
            *self.ctx.grid_insets.borrow_mut() = wm.physical_rect(taffy::Rect {
                top: above,
                bottom: below,
                ..taffy::Rect::ZERO
            });
            for &caption in &self.ctx.captions[self.ctx.top_caption_count..] {
                self.doc.nodes[caption].unrounded_layout_mut().location.y += grid_end;
            }
            let border = (self.ctx.style.border)
                .resolve_or_zero(inputs.parent_size.width, resolve_calc_value);
            for index in 0..self.ctx.captions.len() {
                let caption = &self.doc.nodes[self.ctx.captions[index]];
                if caption.position() == Position::Relative {
                    let layout = *caption.unrounded_layout();
                    self.note_moved_box(&layout, border);
                }
            }
            output.oof_candidates.translate(Point { x: 0., y: above });
            trailing.translate(Point { x: 0., y: grid_end });
            candidates.append(&mut output.oof_candidates);
            candidates.append(&mut trailing);
            output.oof_candidates = candidates;
            if let Some(area) = &mut output.oof_positioning_area {
                area.size.height += caption_height;
            }
        }
        output
    }
}

impl LayoutPassState<'_> {
    /// How far `position: relative` moves a table part in a containing block of the size `area`.
    /// The table's direction decides which of two insets counts, not that of the part around.
    fn relative_shift(&self, part: NodeId, area: Size<Option<f32>>, is_rtl: bool) -> Point<f32> {
        let node = &self.nodes[part];
        if node.position() != Position::Relative {
            return Point::ZERO;
        }
        let inset = self.child_layout_style(node).inset();
        let resolve = |inset: taffy::LengthPercentageAuto, basis: Option<f32>| {
            inset.maybe_resolve(basis, resolve_calc_value)
        };
        let left = resolve(inset.left, area.width);
        let right = resolve(inset.right, area.width).map(|right| -right);
        let top = resolve(inset.top, area.height);
        let bottom = resolve(inset.bottom, area.height).map(|bottom| -bottom);
        let x = if is_rtl {
            right.or(left)
        } else {
            left.or(right)
        };
        Point {
            x: x.unwrap_or(0.0),
            y: top.or(bottom).unwrap_or(0.0),
        }
    }

    /// Lay out the out-of-flow boxes in the table whose containing block is a row or row group.
    /// These have no layout node, so the boxes become hoisted children of the table: the caller
    /// has to add them.
    pub(super) fn layout_oof_boxes_in_rows(
        &mut self,
        table: taffy::NodeId,
        output: &mut LayoutOutput,
    ) -> Vec<taffy::NodeId> {
        let mut hoisted = Vec::new();
        if output.oof_candidates.is_empty() {
            return hoisted;
        }
        let table_id = crate::dom_node_id(table);
        let Some(SpecialElementData::TableRoot(ctx)) = self.nodes[table_id]
            .element_data()
            .filter(|_| self.nodes[table_id].flags.is_table_root())
            .map(|element| &element.special_data)
        else {
            return hoisted;
        };
        let ctx = Arc::clone(ctx);

        // Successive boxes with the same containing block are laid out together.
        let mut runs: Vec<(NodeId, Vec<OofCandidate>)> = Vec::new();
        let mut unclaimed = OofCandidates::new();
        for candidate in output.oof_candidates.take().as_slice() {
            let node = crate::dom_node_id(candidate.node);
            match self.containing_table_part(table_id, node, candidate.position) {
                Some(part) if runs.last().is_some_and(|run| run.0 == part) => {
                    runs.last_mut().unwrap().1.push(*candidate);
                }
                Some(part) => runs.push((part, vec![*candidate])),
                None => unclaimed.push(*candidate),
            }
        }
        if runs.is_empty() {
            output.oof_candidates = unclaimed;
            return hoisted;
        }

        let mut rows_of_part: HashMap<NodeId, (usize, usize)> = HashMap::new();
        for (index, row) in ctx.rows.iter().enumerate() {
            for part in [row.node_id, row.group].into_iter().flatten() {
                rows_of_part.entry(part).or_insert((index, index)).1 = index;
            }
        }
        let border = ctx.style.border.resolve_or_zero(None, resolve_calc_value);
        let padding_box = OofPositioningArea {
            size: output.size - border.sum_axes(),
            offset: Point {
                x: border.left,
                y: border.top,
            },
        };
        for (part, candidates) in runs {
            let rows = rows_of_part.get(&part);
            let Some(rect) = rows.and_then(|&rows| ctx.part_rect(part, rows)) else {
                candidates.into_iter().for_each(|c| unclaimed.push(c));
                continue;
            };
            let area = OofPositioningArea {
                size: Size {
                    width: rect.right - rect.left,
                    height: rect.bottom - rect.top,
                },
                offset: Point {
                    x: rect.left,
                    y: rect.top,
                },
            };
            let style = self.child_layout_style(&self.nodes[part]);
            let (direction, claims) = (style.direction(), style.is_containing_block());
            drop(style);
            let mut result = compute_oof_layout_for_area(
                self,
                table,
                &candidates,
                area,
                direction,
                claims,
                padding_box,
            );
            hoisted.append(&mut result.hoisted);
            unclaimed.append(&mut result.unclaimed);
            if !self.is_scroll_container(table_id) {
                let overflow = output.scrollable_overflow_rect;
                output.scrollable_overflow_rect = taffy::ScrollableOverflow::new(
                    overflow.rect().union(result.scrollable_overflow_rect),
                    overflow.is_reversed(),
                );
            }
        }
        output.oof_candidates = unclaimed;
        hoisted
    }

    /// The table cell that a box is a child of
    pub(super) fn cell_around(&self, node: &Node) -> Option<&Node> {
        let parent = &self.nodes[node.layout_parent.get()?];
        let display = parent.display_style()?;
        (display.inside() == DisplayInside::TableCell).then_some(parent)
    }

    /// While the rows of a table are measured, the percentage heights of scroll containers in the
    /// cells count as zero, so that these fill the row and scroll instead of making it taller. As in
    /// browsers that is only if the cell or the table has a height
    /// (<https://drafts.csswg.org/css-tables-3/#row-layout>).
    pub(super) fn scroll_container_in_cell_inputs(
        &self,
        node_id: taffy::NodeId,
        mut inputs: LayoutInput,
    ) -> LayoutInput {
        if inputs.known_dimensions.height.is_some() || inputs.parent_size.height.is_some() {
            return inputs;
        }
        let node = &self.nodes[crate::dom_node_id(node_id)];
        if node.primary_styles().is_none() {
            return inputs;
        }
        let Some(cell) = self.cell_around(node) else {
            return inputs;
        };
        let style = self.child_layout_style(node);
        if style.size().height.tag() != taffy::CompactLength::PERCENT_TAG
            || !style.overflow().y.is_scroll_container()
            || style.position().is_out_of_flow()
        {
            return inputs;
        }
        let table = cell.layout_parent.get().map(|table| &self.nodes[table]);
        let has_height = |node: &Node| !self.child_layout_style(node).size().height.is_auto();
        if !has_height(cell) && !table.is_some_and(has_height) {
            return inputs;
        }
        let width = inputs.parent_size.width;
        let padding = (style.padding()).resolve_or_zero(width, resolve_calc_value);
        let border = (style.border()).resolve_or_zero(width, resolve_calc_value);
        let edges = (padding + border).sum_axes().height;
        let min = (style.min_size().height)
            .maybe_resolve(None, resolve_calc_value)
            .unwrap_or(0.0);
        inputs.known_dimensions.height = Some(match style.box_sizing() {
            taffy::BoxSizing::ContentBox => min + edges,
            taffy::BoxSizing::BorderBox => min.max(edges),
        });
        inputs
    }

    pub(super) fn is_scroll_container(&self, node: NodeId) -> bool {
        let overflow = self.nodes[node].layout_style().overflow();
        overflow.x.is_scroll_container() || overflow.y.is_scroll_container()
    }
}

impl BaseDocument {
    /// The table that a row or row group is laid out in
    pub(crate) fn table_of_part(&self, part: NodeId) -> Option<&Node> {
        let around = std::iter::successors(self.nodes[part].parent_node(), |n| n.parent_node())
            .find(|node| !node.is_boxless_table_part() && node.has_boxes())?;
        if around.table_context().is_some() {
            return Some(around);
        }
        // The table has no element, but the cells lead to it.
        let table = self.first_cell_of(part)?.layout_parent.get()?;
        Some(&self.nodes[table])
    }

    /// The first cell in a row or row group, which can be an anonymous one
    fn first_cell_of(&self, part: NodeId) -> Option<&Node> {
        let node = &self.nodes[part];
        let children = node.anonymous_blocks.iter().chain(&node.children);
        children
            .filter_map(|&id| self.nodes.get(id))
            .find_map(|child| match child.display_style()?.inside() {
                DisplayInside::TableCell => Some(child),
                DisplayInside::Contents => self.first_cell_of(child.id),
                _ if child.is_boxless_table_part() => self.first_cell_of(child.id),
                _ => None,
            })
    }

    /// How far a cell is from its place in `part`, the row or row group around it, because it or
    /// its row is `position: relative`; and the size that a row allows a cell that spans others
    /// too. In physical directions.
    pub(crate) fn cell_in_part(
        &self,
        cell: &Node,
        part: NodeId,
    ) -> Option<(Point<f32>, Option<Size<f32>>)> {
        let (table, entry) = self.table_of_cell(cell)?;
        let ctx = table.table_context()?;
        let info = ctx.computed_grid_info.borrow();
        let info = info.as_ref()?;
        let shift = *ctx.row_shifts.borrow().get(entry.row as usize)?;
        let is_row = ctx.rows[entry.row as usize].node_id == Some(part);
        let is_relative = |node: &Node| node.position() == Position::Relative;
        let is_moved = is_relative(cell) || (!is_row && shift.row != shift.group);
        let is_cut = is_row && entry.rowspan > 1;
        if !is_moved && !is_cut {
            return None;
        }
        let shift = if is_row { shift.row } else { shift.group };
        let first = entry.column as usize;
        let row = info.rows.positions.get(entry.row as usize)?;
        // The columns of a right-to-left table are in reverse order.
        let columns = &info.columns.positions;
        let last = columns.get(first + entry.colspan as usize - 1)?;
        let x = columns.get(first)?.start.min(last.start);
        let location = cell.unrounded_layout().location;
        let own = Point {
            x: location.x - x - shift.x,
            y: location.y - row.start - shift.y,
        };
        let height = row.end - row.start;
        let wm = table_wm(self, table.id);
        let (own, size) = if wm.is_vertical() {
            let x = if wm.is_vertical_lr() { own.y } else { -own.y };
            let size = Size {
                width: height,
                height: f32::INFINITY,
            };
            (Point { x, y: own.x }, size)
        } else {
            let size = Size {
                width: f32::INFINITY,
                height,
            };
            (own, size)
        };
        Some((own, is_cut.then_some(size)))
    }

    /// The row or row group that is the containing block of an out-of-flow box, if no box between
    /// this one and `table` is
    pub(crate) fn containing_table_part(
        &self,
        table: NodeId,
        node: NodeId,
        position: taffy::Position,
    ) -> Option<NodeId> {
        let first = self.nodes[node].parent_node();
        std::iter::successors(first, |node| node.parent_node())
            .take_while(|node| node.id != table)
            .find(|node| {
                node.is_boxless_table_part()
                    && node.primary_styles().is_some_and(|style| {
                        stylo_taffy::convert::containing_block_claims(&style).for_position(position)
                    })
            })
            .map(|node| node.id)
    }

    /// The table around a cell, and the entry of the cell in it
    pub fn table_of_cell(&self, cell: &Node) -> Option<(&Node, &TableCell)> {
        let table = &self.nodes[cell.layout_parent.get()?];
        let ctx = table.table_context()?;
        let index = cell.final_layout().order as usize;
        let entry = ctx.cells.get(index.saturating_sub(ctx.top_caption_count));
        let is_cell = |entry: &&TableCell| entry.node_id == cell.id;
        let entry = entry
            .filter(is_cell)
            .or_else(|| ctx.cells.iter().find(is_cell))?;
        Some((table, entry))
    }

    /// The space between the columns and between the rows of a table, in physical directions
    pub fn table_gap(&self, table: &Node) -> Size<f32> {
        let gap = table.table_context().map_or(Size::ZERO, |ctx| {
            ctx.style.gap.map(|gap| gap.into_raw().value())
        });
        if table_wm(self, table.id).is_vertical() {
            Size {
                width: gap.height,
                height: gap.width,
            }
        } else {
            gap
        }
    }

    /// How far the background of a cell reaches into the collapsed borders around it: to their
    /// middle, and not at all into the outer borders of the table. The borders are split on a whole
    /// pixel so that the backgrounds of adjacent cells tile exactly.
    pub fn table_cell_outset(&self, table: &Node, cell: &TableCell) -> taffy::Rect<f32> {
        let Some(ctx) = table
            .table_context()
            .filter(|ctx| ctx.border_collapse == BorderCollapse::Collapse)
        else {
            return taffy::Rect::ZERO;
        };
        let inner = |is_inner: bool| if is_inner { 1.0 } else { 0.0 };
        let columns = ctx.style.grid_template_columns.as_track_list();
        let columns = columns.map_or(0, |columns| columns.len());
        let mut inline = (cell.column > 0, cell.columns().end < columns);
        let mut block = (cell.row > 0, cell.rows().end < ctx.rows.len());
        if let Some(tracks) = &ctx.hidden_tracks {
            inline = tracks.columns.is_visible_around(cell.columns());
            block = tracks.rows.is_visible_around(cell.rows());
        }
        let (start, end) = (inner(inline.0), inner(inline.1));
        let is_rtl = ctx.style.direction.is_rtl();
        let (left, right) = if is_rtl { (end, start) } else { (start, end) };
        let sides = table_wm(self, table.id).physical_rect(taffy::Rect {
            left,
            right,
            top: inner(block.0),
            bottom: inner(block.1),
        });
        let gap = self.table_gap(table);
        let before = gap.map(|gap| (gap / 2.0).ceil());
        taffy::Rect {
            left: sides.left * before.width,
            right: sides.right * (gap.width - before.width),
            top: sides.top * before.height,
            bottom: sides.bottom * (gap.height - before.height),
        }
    }

    /// The table of a row or row group, and the box of that part relative to the border box of the
    /// table, unrounded and in physical directions. Sticky positions are left out.
    pub(crate) fn table_part_rect(&self, part: NodeId) -> Option<(NodeId, taffy::Rect<f32>)> {
        let node = &self.nodes[part];
        if !node.is_boxless_table_part() || !node.flags.is_in_document() {
            return None;
        }
        let table = self.table_of_part(part)?;
        let ctx = table.table_context()?;
        let rect = ctx.part_rect(part, ctx.rows_of_part(part)?)?;
        #[cfg(feature = "writing-mode")]
        let rect = {
            let (_, layout) = self.physical_unrounded_geometry(table.id);
            let wm = table.layout_data().writing_mode;
            super::writing_mode::physical_rect_in(rect, wm, layout.size)
        };
        Some((table.id, rect))
    }
}

/// Lay out a stack relative to its own start until the grid height is known.
fn layout_captions(
    doc: &mut LayoutPassState<'_>,
    captions: &[NodeId],
    order: usize,
    width: f32,
    height: Option<f32>,
    is_rtl: bool,
    run_mode: RunMode,
) -> (f32, OofCandidates) {
    let parent_size = Size {
        width: Some(width),
        height,
    };
    let mut candidates = OofCandidates::new();
    let mut y = 0.;
    for (index, &caption) in captions.iter().enumerate() {
        let style = doc.child_layout_style(&doc.nodes[caption]);
        let margins = style.margin();
        let mut margin = margins.resolve_or_zero(Some(width), resolve_calc_value);
        let padding = style
            .padding()
            .resolve_or_zero(Some(width), resolve_calc_value);
        let border = style
            .border()
            .resolve_or_zero(Some(width), resolve_calc_value);
        let available = (width - margin.horizontal_axis_sum()).max(0.);
        let auto = style.size().width.is_auto();
        drop(style);
        let mut child = doc.compute_child_layout(
            crate::taffy_node_id(caption),
            LayoutInput {
                run_mode,
                parent_size,
                known_dimensions: Size {
                    width: auto.then_some(available),
                    height: None,
                },
                available_space: Size {
                    width: AvailableSpace::Definite(available),
                    height: AvailableSpace::MaxContent,
                },
                ..LayoutInput::HIDDEN
            },
        );
        y += margin.top;
        if run_mode == RunMode::PerformLayout {
            let free = (available - child.size.width).max(0.);
            match (margins.left.is_auto(), margins.right.is_auto()) {
                (true, true) => (margin.left, margin.right) = (free / 2., free / 2.),
                (true, false) => margin.left = free,
                (false, true) => margin.right = free,
                _ => {}
            }
            let location =
                Point { x: margin.left, y } + doc.relative_shift(caption, parent_size, is_rtl);
            *doc.nodes[caption].unrounded_layout_mut() = Layout {
                location,
                size: child.size,
                padding,
                border,
                margin,
                scrollable_overflow_rect: child.scrollable_overflow_rect,
                ..Layout::with_order((order + index) as u32)
            };
            child.oof_candidates.translate(location);
            candidates.append(&mut child.oof_candidates);
        }
        y += child.size.height + margin.bottom;
    }
    (y, candidates)
}

pub struct RangeIter(range::RangeIter<usize>);

impl Iterator for RangeIter {
    type Item = taffy::NodeId;

    fn next(&mut self) -> Option<Self::Item> {
        self.0.next().map(taffy::NodeId::from)
    }
}

impl taffy::TraversePartialTree for TableTreeWrapper<'_, '_> {
    type ChildIter<'a>
        = RangeIter
    where
        Self: 'a;

    #[inline(always)]
    fn child_ids(&self, _node_id: taffy::NodeId) -> Self::ChildIter<'_> {
        RangeIter(range::Range::from(0..self.ctx.cells.len()).into_iter())
    }

    #[inline(always)]
    fn child_count(&self, _node_id: taffy::NodeId) -> usize {
        self.ctx.cells.len()
    }

    #[inline(always)]
    fn get_child_id(&self, _node_id: taffy::NodeId, index: usize) -> taffy::NodeId {
        index.into()
    }
}
impl taffy::TraverseTree for TableTreeWrapper<'_, '_> {}

impl taffy::LayoutPartialTree for TableTreeWrapper<'_, '_> {
    type CoreContainerStyle<'a>
        = &'a taffy::Style<Atom>
    where
        Self: 'a;

    type CustomIdent = Atom;

    fn get_core_container_style(&self, _node_id: taffy::NodeId) -> &taffy::Style<Atom> {
        self.style_override.as_ref().unwrap_or(&self.ctx.style)
    }

    fn resolve_calc_value(&self, calc: CalcHandle, parent_size: f32) -> f32 {
        resolve_calc_value(calc, parent_size)
    }

    fn set_unrounded_layout(&mut self, node_id: taffy::NodeId, layout: &taffy::Layout) {
        if let Some(grid) = &mut self.full_grid {
            grid.cells[usize::from(node_id)].1 = *layout;
            return;
        }
        let node_id = crate::taffy_node_id(self.ctx.cells[usize::from(node_id)].node_id);
        let mut layout = *layout;
        layout.location.y += self.grid_offset;
        layout.order += self.ctx.top_caption_count as u32;
        self.doc.set_unrounded_layout(node_id, &layout)
    }

    fn compute_child_layout(
        &mut self,
        node_id: taffy::NodeId,
        inputs: taffy::tree::LayoutInput,
    ) -> taffy::LayoutOutput {
        let index = usize::from(node_id);
        let mut inputs = inputs;
        if let Some(grid) = &mut self.full_grid
            && inputs.run_mode == RunMode::PerformLayout
        {
            grid.cells[index].0 = inputs;
            // The cells of a long table need not be measured once more
            let known = inputs.known_dimensions;
            if let (Some(width), Some(height)) = (known.width, known.height) {
                return LayoutOutput::from_outer_size(Size { width, height });
            }
            inputs.requested_baselines = RequestedBaselines::NONE;
            inputs.run_mode = RunMode::ComputeSize;
        }
        let cell = &self.ctx.cells[index];
        let node_id = crate::taffy_node_id(cell.node_id);
        if let Some(height) = cell.height
            && inputs.run_mode == RunMode::ComputeSize
            && inputs.axis != RequestedAxis::Horizontal
            && inputs.known_dimensions.height.is_none()
        {
            // Measure MIN without applying the DOM style's preferred height.
            // This also covers cells whose contribution spans several rows.
            let mut output = self.doc.compute_child_layout(
                node_id,
                LayoutInput {
                    sizing_mode: taffy::SizingMode::ContentSize,
                    ..inputs
                },
            );
            let s = &cell.style;
            let parent = inputs.parent_size;
            let padding = s.padding.resolve_or_zero(parent.width, resolve_calc_value);
            let border = s.border.resolve_or_zero(parent.width, resolve_calc_value);
            let edges = (padding + border).sum_axes().height;
            let adjustment = if s.box_sizing == taffy::BoxSizing::ContentBox {
                edges
            } else {
                0.
            };
            let resolve = |d: taffy::Dimension| d.maybe_resolve(parent.height, resolve_calc_value);
            let min = resolve(s.min_size.height).unwrap_or(0.);
            let max = resolve(s.max_size.height).unwrap_or(f32::INFINITY);
            output.size.height = output
                .size
                .height
                .max(height + adjustment)
                .min(max + adjustment)
                .max(min + adjustment)
                .max(edges);
            return output;
        }
        let mut output = self.doc.compute_child_layout(node_id, inputs);
        if inputs.run_mode == RunMode::PerformLayout {
            self.cell_candidates.retain(|&(other, _)| other != index);
            if !output.oof_candidates.is_empty() {
                self.cell_candidates
                    .push((index, output.oof_candidates.take()));
            }
        }
        output
    }
}

impl taffy::LayoutGridContainer for TableTreeWrapper<'_, '_> {
    type GridContainerStyle<'a>
        = &'a taffy::Style<Atom>
    where
        Self: 'a;

    type GridItemStyle<'a>
        = &'a taffy::Style<Atom>
    where
        Self: 'a;

    fn get_grid_container_style(&self, node_id: taffy::NodeId) -> Self::GridContainerStyle<'_> {
        self.get_core_container_style(node_id)
    }

    fn get_grid_child_style(&self, child_node_id: taffy::NodeId) -> Self::GridItemStyle<'_> {
        &self.ctx.cells[usize::from(child_node_id)].style
    }

    fn set_detailed_grid_info(
        &mut self,
        _node_id: taffy::NodeId,
        detailed_grid_info: DetailedGridInfo<Atom>,
    ) {
        if let Some(grid) = &mut self.full_grid {
            grid.info = Some(detailed_grid_info);
            return;
        }
        *self.ctx.computed_grid_info.borrow_mut() = Some(detailed_grid_info);
    }
}

#[cfg(test)]
mod tests {
    use super::{ColumnWidth, distribute_auto_table_width};
    use ColumnWidth::*;

    #[test]
    fn percentage_columns_widen_an_auto_table() {
        use super::percent_max_width;
        let w = |max: &[f32], columns: &[ColumnWidth]| {
            (percent_max_width(max, columns) * 100.0).round() / 100.0
        };
        // Each percentage column holds its max-content width at its share.
        assert_eq!(w(&[57.0, 56.0], &[Percent(0.3), Percent(0.3)]), 190.0);
        // Past 100%, the last percentages are cut: 56 / 0.4.
        assert_eq!(w(&[51.0, 56.0], &[Percent(0.6), Percent(0.6)]), 140.0);
        // The other columns share what the percentages leave: 56 / 0.5.
        assert_eq!(w(&[28.0, 56.0], &[Percent(0.5), Auto]), 112.0);
        // Without percentages the columns' max-content widths.
        assert_eq!(w(&[28.0, 56.0], &[Auto, Fixed(56.0)]), 84.0);
        // No percentage left for a column with content.
        assert!(percent_max_width(&[28.0, 56.0], &[Percent(1.0), Auto]).is_infinite());
    }

    fn round(widths: Vec<f32>) -> Vec<f32> {
        widths
            .into_iter()
            .map(|w| (w * 10.0).round() / 10.0)
            .collect()
    }

    #[test]
    fn auto_columns_grow_from_min_to_max_content_by_the_same_fraction() {
        // A quantity column (min 20, max 40) next to a description (min 60,
        // max 400) in 300px: the 220px above the min-content widths go in
        // proportion to how much each column can grow (20 : 340), as in
        // Chromium. WebKit gave shares of the max-content widths (27.3, 272.7).
        let widths =
            distribute_auto_table_width(300.0, &[20.0, 60.0], &[40.0, 400.0], &[Auto; 2], &[]);
        assert_eq!(round(widths), vec![32.2, 267.8]);
    }

    #[test]
    fn narrow_columns_keep_their_min_content_width() {
        // Proportional shares below a column's min-content width are raised to
        // it, and the columns after it give the difference back.
        let widths = distribute_auto_table_width(
            200.0,
            &[30.0, 30.0, 50.0],
            &[30.0, 30.0, 500.0],
            &[Auto; 3],
            &[],
        );
        assert_eq!(round(widths), vec![30.0, 30.0, 140.0]);
    }

    #[test]
    fn wide_tables_grow_auto_columns_in_proportion() {
        let widths =
            distribute_auto_table_width(400.0, &[10.0, 10.0], &[50.0, 150.0], &[Auto; 2], &[]);
        assert_eq!(round(widths), vec![100.0, 300.0]);
    }

    #[test]
    fn percentage_and_fixed_columns_come_first() {
        // 50% of 400 and a 100px column; the auto column gets the rest even
        // though its max-content width is larger.
        let widths = distribute_auto_table_width(
            400.0,
            &[10.0, 10.0, 10.0],
            &[20.0, 20.0, 900.0],
            &[Percent(0.5), Fixed(100.0), Auto],
            &[],
        );
        assert_eq!(round(widths), vec![200.0, 100.0, 100.0]);
    }

    #[test]
    fn overallocated_percentages_are_cut_from_the_last_columns() {
        let widths = distribute_auto_table_width(
            100.0,
            &[0.0, 0.0],
            &[10.0, 10.0],
            &[Percent(0.8), Percent(0.6)],
            &[],
        );
        assert_eq!(round(widths), vec![80.0, 20.0]);
    }

    #[test]
    fn min_content_widths_are_kept_when_space_runs_out() {
        // Fixed widths that do not fit shrink towards their min-content width.
        let widths = distribute_auto_table_width(
            100.0,
            &[20.0, 20.0],
            &[80.0, 80.0],
            &[Fixed(80.0), Fixed(80.0)],
            &[],
        );
        assert_eq!(round(widths), vec![50.0, 50.0]);
    }
}

/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: `subgrid`, <https://drafts.csswg.org/css-grid-2/#subgrids>.
//!
//! Taffy has none. A grid with subgrids is laid out a few times: once to know
//! where its items are, once more for each axis with the items of its subgrids
//! in place of them, which is what gives its tracks their size, and at last
//! with tracks of that size. In the last one a subgrid is a grid of its own,
//! whose tracks are the lengths of those it covers in its parent.

use std::ops::Range;

use app_units::Au;
use servo_arc::Arc;
use style::properties::ComputedValues;
use style::values::CustomIdent;
use style::values::computed::{CSSPixelLength, GridTemplateComponent, LengthPercentage, TrackSize};
use style::values::generics::NonNegative;
use style::values::generics::grid::{
    ImplicitGridTracks, LineNameList, LineNameListValue, RepeatCount, TrackBreadth, TrackList,
    TrackListValue,
};
use style::values::generics::length::GenericLengthPercentageOrNormal;
use style::{Atom, OwnedSlice};
use taffy::AvailableSpace;

use super::layout::{DUMMY_NODE_ID, TaffyContainerContext};
use super::{TaffyContainer, TaffyItemBox, TaffyItemBoxInner};
use crate::cell::ArcRefCell;
use crate::containing_block::{ContainingBlock, ContainingBlockSize};
use crate::context::LayoutContext;
use crate::formatting_contexts::IndependentFormattingContext;
use crate::fragment_tree::SpecificLayoutInfo;
use crate::positioned::PositioningContext;
use crate::sizing::SizeConstraint;

type GridInfo = taffy::DetailedGridInfo<Atom>;
type TracksInfo = taffy::DetailedGridTracksInfo<Atom>;
type Lines = taffy::Line<taffy::GridPlacement<Atom>>;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Axis {
    Columns,
    Rows,
}

/// Where an item was found to go.
#[derive(Clone)]
pub(super) struct Placement {
    pub row: Lines,
    pub column: Lines,
    /// What the edges of the subgrids it is in add to it.
    pub around: taffy::Size<f32>,
    /// Its width, when the columns it is in are not those of this grid.
    pub width: Option<f32>,
}

/// The items to lay out and their places; those with none have to be placed.
type PlacedItems = (Vec<ArcRefCell<TaffyItemBox>>, Vec<Option<Placement>>);

/// The lines that a grid's items are between, 0 being its first explicit one.
struct Area {
    column: Range<i32>,
    row: Range<i32>,
}

impl Area {
    fn all_of(info: &GridInfo) -> impl Iterator<Item = Area> {
        let first_column = i32::from(info.columns.negative_implicit_tracks) + 1;
        let first_row = i32::from(info.rows.negative_implicit_tracks) + 1;
        info.items.iter().map(move |item| Area {
            column: i32::from(item.column_start) - first_column..
                i32::from(item.column_end) - first_column,
            row: i32::from(item.row_start) - first_row..i32::from(item.row_end) - first_row,
        })
    }

    fn placement(&self, info: &GridInfo) -> Placement {
        // Lines before the first are counted back from the last.
        let line = |line: i32, tracks: &TracksInfo| {
            let line = match line {
                0.. => line + 1,
                _ => line - i32::from(tracks.explicit_tracks) - 1,
            };
            taffy::style_helpers::line(line.clamp(i16::MIN.into(), i16::MAX.into()) as i16)
        };
        Placement {
            row: taffy::Line {
                start: line(self.row.start, &info.rows),
                end: line(self.row.end, &info.rows),
            },
            column: taffy::Line {
                start: line(self.column.start, &info.columns),
                end: line(self.column.end, &info.columns),
            },
            around: taffy::Size::ZERO,
            width: None,
        }
    }
}

/// The part of the outermost grid that a grid inside it covers.
struct Frame {
    /// None for the outermost one itself.
    area: Option<Area>,
    /// Whether its lines are those of the outermost grid.
    has_columns: bool,
    has_rows: bool,
    /// Its margin, border and padding in the axis being sized, and those of
    /// the subgrids it is at the edge of.
    edges: taffy::Line<f32>,
}

impl Frame {
    fn lines(outer: Option<&Range<i32>>, is_shared: bool, inner: Range<i32>) -> Range<i32> {
        let Some(outer) = outer else {
            return inner;
        };
        if !is_shared {
            return outer.clone();
        }
        // A subgrid has no implicit tracks: what is out of it goes at its end.
        let start = (outer.start + inner.start).clamp(outer.start, outer.end - 1);
        let end = (outer.start + inner.end).clamp(start + 1, outer.end);
        start..end
    }
}

fn template(style: &ComputedValues, axis: Axis) -> &GridTemplateComponent {
    let position = style.get_position();
    match axis {
        Axis::Columns => &position.grid_template_columns,
        Axis::Rows => &position.grid_template_rows,
    }
}

fn length(px: f32) -> LengthPercentage {
    LengthPercentage::new_length(CSSPixelLength::new(px))
}

fn fixed(px: f32) -> TrackSize {
    TrackSize::Breadth(TrackBreadth::Breadth(length(px)))
}

/// `style` with explicit tracks of these sizes, and the implicit ones after.
fn with_tracks(
    style: &ComputedValues,
    axis: Axis,
    sizes: &[f32],
    names: Vec<Vec<CustomIdent>>,
    implicit: &[f32],
    gap: Option<f32>,
) -> Arc<ComputedValues> {
    let mut style = style.clone();
    let position = style.mutate_position();
    let (template, auto, style_gap) = match axis {
        Axis::Columns => (
            &mut position.grid_template_columns,
            &mut position.grid_auto_columns,
            &mut position.column_gap,
        ),
        Axis::Rows => (
            &mut position.grid_template_rows,
            &mut position.grid_auto_rows,
            &mut position.row_gap,
        ),
    };
    if !sizes.is_empty() {
        let values: Vec<_> = sizes
            .iter()
            .map(|size| TrackListValue::TrackSize(fixed(*size)))
            .collect();
        let names: Vec<OwnedSlice<_>> = names.into_iter().map(Into::into).collect();
        *template = GridTemplateComponent::TrackList(Box::new(TrackList {
            auto_repeat_index: usize::MAX,
            values: values.into(),
            line_names: names.into(),
        }));
    }
    if !implicit.is_empty() {
        let sizes: Vec<_> = implicit.iter().map(|size| fixed(*size)).collect();
        *auto = ImplicitGridTracks(sizes.into());
    }
    if let Some(gap) = gap {
        *style_gap = GenericLengthPercentageOrNormal::LengthPercentage(NonNegative(length(gap)));
    }
    Arc::new(style)
}

fn track_sizes(tracks: &TracksInfo) -> Vec<f32> {
    tracks
        .positions
        .iter()
        .map(|track| (track.end - track.start).max(0.))
        .collect()
}

/// The names that a subgrid gives itself to its lines.
fn own_line_names(names: &LineNameList<i32>, lines: usize) -> Vec<Vec<CustomIdent>> {
    let mut expanded = Vec::new();
    for value in names.line_names.iter() {
        match value {
            LineNameListValue::LineNames(names) => expanded.push(names.to_vec()),
            LineNameListValue::Repeat(repeat) => {
                let times = match repeat.count {
                    RepeatCount::Number(times) => times.max(0) as usize,
                    _ => {
                        lines.saturating_sub(names.expanded_line_names_length) /
                            repeat.line_names.len().max(1)
                    },
                };
                for _ in 0..times.min(lines) {
                    expanded.extend(repeat.line_names.iter().map(|names| names.to_vec()));
                }
            },
        }
    }
    expanded.resize(lines, Vec::new());
    expanded
}

/// The item's box and grid, when it is one.
fn with_grid<T>(
    item: &ArcRefCell<TaffyItemBox>,
    callback: impl FnOnce(&TaffyItemBox, &IndependentFormattingContext, &TaffyContainer) -> T,
) -> Option<T> {
    let item = item.borrow();
    let TaffyItemBoxInner::InFlowBox(context) = &item.taffy_level_box else {
        return None;
    };
    Some(callback(&item, context, context.grid()?))
}

fn is_in_flow(item: &ArcRefCell<TaffyItemBox>) -> bool {
    matches!(
        item.borrow().taffy_level_box,
        TaffyItemBoxInner::InFlowBox(..)
    )
}

/// What a layout of a grid by Taffy takes, less the grid.
pub(super) struct Run<'a> {
    pub layout_context: &'a LayoutContext<'a>,
    pub containing_block: &'a ContainingBlock<'a>,
    pub input: taffy::LayoutInput,
}

impl TaffyContainer {
    fn is_subgrid(&self, axis: Axis) -> bool {
        matches!(
            template(&self.style, axis),
            GridTemplateComponent::Subgrid(_)
        )
    }

    fn has_subgrids(&self, axis: Axis) -> bool {
        self.children
            .iter()
            .any(|child| with_grid(child, |_, _, grid| grid.is_subgrid(axis)) == Some(true))
    }

    /// Its style, with the tracks of its parent where it says `subgrid`.
    pub(super) fn used_style(&self) -> Arc<ComputedValues> {
        self.subgrid_style
            .borrow()
            .clone()
            .unwrap_or_else(|| self.style.clone())
    }

    fn run(&self, run: &Run, style: &ComputedValues, items: &PlacedItems) -> GridInfo {
        let mut context = TaffyContainerContext {
            source_child_nodes: &items.0,
            placements: &items.1,
            layout_context: run.layout_context,
            positioning_context: &mut PositioningContext::default(),
            content_box_size_override: run.containing_block,
            style,
            fragment_flags: self.fragment_flags,
            settled: run.input.known_dimensions.map(|size| size.is_some()),
            specific_layout_info: None,
            child_specific_layout_infos: vec![None; items.0.len()],
        };
        let input = taffy::LayoutInput {
            run_mode: taffy::RunMode::PerformLayout,
            ..run.input
        };
        taffy::compute_grid_layout(&mut context, DUMMY_NODE_ID, input);
        match context.specific_layout_info {
            Some(SpecificLayoutInfo::Grid(info)) => info.info,
            _ => unreachable!("Taffy tells of every grid it lays out"),
        }
    }

    /// Lay it out alone, `width` wide, to know where its items go in it.
    fn place_items(&self, layout_context: &LayoutContext, width: f32) -> GridInfo {
        let style = self.used_style();
        let containing_block = ContainingBlock {
            size: ContainingBlockSize::new(Au::from_f32_px(width), SizeConstraint::default()),
            style: &style,
        };
        let run = Run {
            layout_context,
            containing_block: &containing_block,
            input: taffy::LayoutInput {
                run_mode: taffy::RunMode::PerformLayout,
                sizing_mode: taffy::SizingMode::InherentSize,
                axis: taffy::RequestedAxis::Both,
                vertical_margins_are_collapsible: taffy::Line::FALSE,
                known_dimensions_are_definite: taffy::Size {
                    width: true,
                    height: true,
                },
                known_dimensions: taffy::Size {
                    width: Some(width),
                    height: None,
                },
                parent_size: taffy::Size {
                    width: Some(width),
                    height: None,
                },
                available_space: taffy::Size {
                    width: AvailableSpace::Definite(width),
                    height: AvailableSpace::MaxContent,
                },
            },
        };
        self.run(&run, &style, &(self.children.clone(), Vec::new()))
    }

    /// Give it the tracks `area` of its parent.
    fn take_tracks(
        &self,
        context: &IndependentFormattingContext,
        axis: Axis,
        area: &Area,
        parent: &GridInfo,
        containing_block: &ContainingBlock,
    ) {
        if !self.is_subgrid(axis) {
            return;
        }
        let (lines, tracks) = match axis {
            Axis::Columns => (&area.column, &parent.columns),
            Axis::Rows => (&area.row, &parent.rows),
        };
        let first = lines.start + i32::from(tracks.negative_implicit_tracks);
        let range = first.max(0) as usize..(first + lines.end - lines.start).max(0) as usize;
        let Some(positions) = tracks.positions.get(range.clone()) else {
            return;
        };
        let mut sizes: Vec<f32> = positions
            .iter()
            .map(|track| (track.end - track.start).max(0.))
            .collect();

        // A gap of its own is centered on its parent's.
        let parent_gap = positions
            .windows(2)
            .next()
            .map_or(0., |pair| {
                pair[0].start.max(pair[1].start) - pair[0].end.min(pair[1].end)
            })
            .max(0.);
        let position = self.style.get_position();
        let own_gap = match axis {
            Axis::Columns => &position.column_gap,
            Axis::Rows => &position.row_gap,
        };
        let gap = match own_gap {
            GenericLengthPercentageOrNormal::Normal => parent_gap,
            GenericLengthPercentageOrNormal::LengthPercentage(gap) => gap
                .0
                .to_used_value(containing_block.inline_size())
                .to_f32_px(),
        };
        let last = sizes.len().saturating_sub(1);
        let edges = edges_of(context, axis, containing_block);
        for (index, size) in sizes.iter_mut().enumerate() {
            let inner_sides = usize::from(index > 0) + usize::from(index < last);
            *size += (parent_gap - gap) / 2. * inner_sides as f32;
            if index == 0 {
                *size -= edges.start;
            }
            if index == last {
                *size -= edges.end;
            }
            *size = size.max(0.);
        }

        let mut names = match template(&self.style, axis) {
            GridTemplateComponent::Subgrid(names) => own_line_names(names, sizes.len() + 1),
            _ => vec![Vec::new(); sizes.len() + 1],
        };
        for (names, line) in names.iter_mut().zip(range.start..) {
            names.extend(tracks.names_for_line(line).iter().cloned().map(CustomIdent));
        }
        let style = with_tracks(&self.used_style(), axis, &sizes, names, &[], Some(gap));
        *self.subgrid_style.borrow_mut() = Some(style);
        context.base.clear_caches_for_subgrid();
    }

    fn give_tracks(&self, axis: Axis, info: &GridInfo, containing_block: &ContainingBlock) {
        let in_flow = self.children.iter().filter(|child| is_in_flow(child));
        for (child, area) in in_flow.zip(Area::all_of(info)) {
            with_grid(child, |_, context, grid| {
                grid.take_tracks(context, axis, &area, info, containing_block)
            });
        }
    }

    /// Its items as `info` places them, with those of its subgrids in `axis`
    /// in place of these.
    fn flatten(
        &self,
        run: &Run,
        axis: Axis,
        info: &GridInfo,
        outermost: &GridInfo,
        frame: &Frame,
        items: &mut PlacedItems,
    ) {
        let in_flow = self.children.iter().filter(|child| is_in_flow(child));
        for (child, inner) in in_flow.zip(Area::all_of(info)) {
            let outer_columns = frame.area.as_ref().map(|area| &area.column);
            let outer_rows = frame.area.as_ref().map(|area| &area.row);
            let (own, outer) = match axis {
                Axis::Columns => (&inner.column, outer_columns),
                Axis::Rows => (&inner.row, outer_rows),
            };
            let edges = taffy::Line {
                start: if own.start <= 0 { frame.edges.start } else { 0. },
                end: if outer.is_some_and(|outer| own.end >= outer.end - outer.start) {
                    frame.edges.end
                } else {
                    0.
                },
            };
            let area = Area {
                column: Frame::lines(outer_columns, frame.has_columns, inner.column),
                row: Frame::lines(outer_rows, frame.has_rows, inner.row),
            };

            let inner_frame = with_grid(child, |item, context, grid| {
                if !grid.is_subgrid(axis) {
                    return None;
                }
                let own_edges = edges_of(context, axis, run.containing_block);
                Some((
                    item.taffy_layout.size.width,
                    taffy::Line {
                        start: edges.start + own_edges.start,
                        end: edges.end + own_edges.end,
                    },
                    grid.is_subgrid(Axis::Columns) && frame.has_columns,
                    grid.is_subgrid(Axis::Rows) && frame.has_rows,
                ))
            })
            .flatten();
            let Some((width, edges, has_columns, has_rows)) = inner_frame else {
                let mut placement = area.placement(outermost);
                match axis {
                    Axis::Columns => placement.around.width = edges.start + edges.end,
                    Axis::Rows => placement.around.height = edges.start + edges.end,
                }
                if axis == Axis::Rows && !std::ptr::eq(info, outermost) {
                    placement.width = Some(child.borrow().taffy_layout.size.width);
                }
                items.0.push(child.clone());
                items.1.push(Some(placement));
                continue;
            };
            let frame = Frame {
                area: Some(area),
                has_columns,
                has_rows,
                edges,
            };
            with_grid(child, |_, _, grid| {
                let info = grid.place_items(run.layout_context, width);
                grid.flatten(run, axis, &info, outermost, &frame, items);
            });
        }
    }

    fn flattened(&self, run: &Run, axis: Axis, info: &GridInfo) -> PlacedItems {
        let everything = Frame {
            area: None,
            has_columns: true,
            has_rows: true,
            edges: taffy::Line {
                start: 0.,
                end: 0.,
            },
        };
        let mut items = PlacedItems::default();
        self.flatten(run, axis, info, info, &everything, &mut items);
        items
    }

    /// The items that its columns are sized by.
    pub(super) fn items_for_columns(&self, run: &Run, style: &ComputedValues) -> PlacedItems {
        let children = (self.children.clone(), Vec::new());
        if !self.has_subgrids(Axis::Columns) {
            return children;
        }
        let info = self.run(run, style, &children);
        self.give_tracks(Axis::Columns, &info, run.containing_block);
        self.give_tracks(Axis::Rows, &info, run.containing_block);
        self.flattened(run, Axis::Columns, &info)
    }

    /// Size its tracks with what is in its subgrids, and give them theirs.
    /// The style and the places for its layout.
    pub(super) fn share_tracks(
        &self,
        run: &Run,
        mut style: Arc<ComputedValues>,
    ) -> (Arc<ComputedValues>, Vec<Option<Placement>>) {
        let (has_columns, has_rows) = (
            self.has_subgrids(Axis::Columns),
            self.has_subgrids(Axis::Rows),
        );
        if !has_columns && !has_rows {
            return (style, Vec::new());
        }

        let mut children = (self.children.clone(), Vec::new());
        let info = self.run(run, &style, &children);
        self.give_tracks(Axis::Columns, &info, run.containing_block);
        self.give_tracks(Axis::Rows, &info, run.containing_block);
        let mut areas = Area::all_of(&info);
        children.1 = self
            .children
            .iter()
            .map(|child| Some(areas.next_if_in_flow(child)?.placement(&info)))
            .collect();

        if has_columns {
            let items = self.flattened(run, Axis::Columns, &info);
            let sized = self.run(run, &style, &items);
            style = with_tracks_of(&style, Axis::Columns, &sized.columns);
            self.give_tracks_of(Axis::Columns, &info, sized, run.containing_block);
        }
        if has_rows {
            // How high an item is depends on its width.
            let placed = self.run(run, &style, &children);
            let items = self.flattened(run, Axis::Rows, &placed);
            let sized = self.run(run, &style, &items);
            style = with_tracks_of(&style, Axis::Rows, &sized.rows);
            self.give_tracks_of(Axis::Rows, &info, sized, run.containing_block);
        }
        (style, children.1)
    }

    /// Give the tracks of `sized` to the subgrids, that are where `placed` says.
    fn give_tracks_of(
        &self,
        axis: Axis,
        placed: &GridInfo,
        mut sized: GridInfo,
        containing_block: &ContainingBlock,
    ) {
        sized.items = placed.items.clone();
        // The other axis is only there to have the items somewhere.
        match axis {
            Axis::Columns => sized.rows = placed.rows.clone(),
            Axis::Rows => sized.columns = placed.columns.clone(),
        }
        self.give_tracks(axis, &sized, containing_block);
    }
}

trait NextIfInFlow {
    fn next_if_in_flow(&mut self, item: &ArcRefCell<TaffyItemBox>) -> Option<Area>;
}

impl<I: Iterator<Item = Area>> NextIfInFlow for I {
    fn next_if_in_flow(&mut self, item: &ArcRefCell<TaffyItemBox>) -> Option<Area> {
        is_in_flow(item).then(|| self.next()).flatten()
    }
}

fn with_tracks_of(
    style: &ComputedValues,
    axis: Axis,
    tracks: &TracksInfo,
) -> Arc<ComputedValues> {
    let sizes = track_sizes(tracks);
    let first = usize::from(tracks.negative_implicit_tracks).min(sizes.len());
    let last = (first + usize::from(tracks.explicit_tracks)).min(sizes.len());
    let names = (first..=last)
        .map(|line| {
            tracks
                .names_for_line(line)
                .iter()
                .cloned()
                .map(CustomIdent)
                .collect()
        })
        .collect();
    with_tracks(style, axis, &sizes[first..last], names, &sizes[last..], None)
}

/// The margin, border and padding of a subgrid at the two ends of an axis.
fn edges_of(
    context: &IndependentFormattingContext,
    axis: Axis,
    containing_block: &ContainingBlock,
) -> taffy::Line<f32> {
    let pbm = context
        .layout_style()
        .padding_border_margin(containing_block);
    let margin = pbm.margin.auto_is(Au::default);
    let (start, end) = match axis {
        Axis::Columns => (
            margin.inline_start + pbm.border.inline_start + pbm.padding.inline_start,
            margin.inline_end + pbm.border.inline_end + pbm.padding.inline_end,
        ),
        Axis::Rows => (
            margin.block_start + pbm.border.block_start + pbm.padding.block_start,
            margin.block_end + pbm.border.block_end + pbm.padding.block_end,
        ),
    };
    taffy::Line {
        start: start.to_f32_px(),
        end: end.to_f32_px(),
    }
}

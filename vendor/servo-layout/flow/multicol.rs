/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: text in several columns
//! (<https://drafts.csswg.org/css-multicol/>).
//!
//! The contents are laid out once, in one column as tall as needed, and that column is then
//! cut: between two lines, between two boxes, or anywhere in the empty part of a box, never
//! through what cannot be cut. A box that goes on in the next column gets a fragment in each.
//! The rules on where to cut and how tall the columns are were measured on Firefox:
//!  - the height is the least, in whole pixels, for which the contents take no more columns
//!    than there are; with a height of its own the box has as many columns as it takes;
//!  - the margin between two boxes disappears where the column ends, the one after the last
//!    box does not;
//!  - what scrolls or clips, tables, images and buttons are not cut.
//!
//! Only for horizontal lines: with vertical ones the contents stay in one column.

use std::sync::Arc;

use app_units::{Au, AU_PER_PX};
use style::Zero;
use style::logical_geometry::WritingMode;
use style::properties::ComputedValues;
use style::properties::longhands::column_fill::computed_value::T as ColumnFill;
use style::properties::longhands::column_span::computed_value::T as ColumnSpan;
use style::values::computed::BreakWithin;
use style::values::generics::column::ColumnCount;
use style::values::generics::length::{
    GenericLengthPercentageOrAuto, GenericLengthPercentageOrNormal,
};

use super::{BlockContainer, BlockLevelBox};
use crate::cell::ArcRefCell;
use crate::containing_block::ContainingBlock;
use crate::context::LayoutContext;
use crate::dom::LayoutBox;
use crate::flexbox::FlexLevelBox;
use crate::fragment_tree::{
    BoxFragment, Fragment, FragmentChildren, FragmentFlags, HoistedSharedFragment,
    PositioningFragment, SpecificLayoutInfo, WithLogicalRect,
};
use crate::geom::{
    LogicalRect, LogicalSides1D, LogicalVec2, PhysicalPoint, PhysicalRect, PhysicalSize,
};
use crate::layout_box_base::{IndependentFormattingContextLayoutResult, LayoutBoxBase};
use crate::positioned::{PositioningContext, PositioningContextLength};
use crate::sizing::{ContentSizes, SizeConstraint};
use crate::taffy::TaffyItemBox;

/// How many columns a box has and how wide they are.
pub(super) struct Columns {
    count: usize,
    pub inline_size: Au,
    gap: Au,
}

fn column_gap(style: &ComputedValues, available: Option<Au>) -> Au {
    match style.get_column_gap() {
        GenericLengthPercentageOrNormal::LengthPercentage(gap) => {
            gap.0.maybe_to_used_value(available).unwrap_or_default()
        },
        GenericLengthPercentageOrNormal::Normal => {
            Au::from(style.get_font().font_size.computed_size())
        },
    }
}

fn column_count(style: &ComputedValues) -> Option<usize> {
    match style.get_column().column_count {
        ColumnCount::Integer(count) => Some(count.0.max(1) as usize),
        ColumnCount::Auto => None,
    }
}

fn column_width(style: &ComputedValues) -> Option<Au> {
    match style.get_column().column_width {
        GenericLengthPercentageOrAuto::LengthPercentage(width) => Some(Au::from(width.0)),
        GenericLengthPercentageOrAuto::Auto => None,
    }
}

impl Columns {
    /// The columns of a box with this style, `None` when it has none.
    /// <https://drafts.csswg.org/css-multicol/#pseudo-algorithm>
    pub(super) fn new(style: &ComputedValues, available: Au) -> Option<Self> {
        if !style.get_column().is_multicol() || !style.writing_mode.is_horizontal() {
            return None;
        }
        let gap = column_gap(style, Some(available));
        let count = column_count(style);
        let count = match column_width(style) {
            Some(width) => {
                let room = (available + gap).0.max(0) / (width + gap).0.max(AU_PER_PX);
                count.unwrap_or(usize::MAX).min(room.max(1) as usize)
            },
            None => count.unwrap_or(1),
        };
        let gaps = gap * i32::try_from(count - 1).unwrap_or(i32::MAX);
        Some(Self {
            count,
            inline_size: (available - gaps).max(Au::zero()) / i32::try_from(count).unwrap_or(i32::MAX),
            gap,
        })
    }

    fn inline_start(&self, index: usize) -> Au {
        (self.inline_size + self.gap) * i32::try_from(index).unwrap_or(i32::MAX)
    }
}

/// The intrinsic widths of a box with columns, from those of its contents.
pub(super) fn content_sizes(style: &ComputedValues, contents: ContentSizes) -> ContentSizes {
    if !style.get_column().is_multicol() || !style.writing_mode.is_horizontal() {
        return contents;
    }
    let gap = column_gap(style, None);
    let count = i32::try_from(column_count(style).unwrap_or(1)).unwrap_or(i32::MAX);
    let side_by_side = |width: Au| width * count + gap * (count - 1);
    let (min_content, max_content) = match column_width(style) {
        Some(width) => (contents.min_content.min(width), side_by_side(width)),
        None => (
            side_by_side(contents.min_content),
            side_by_side(contents.max_content),
        ),
    };
    ContentSizes {
        min_content,
        max_content: max_content.max(min_content),
    }
}

/// What is inside a box that can go on in the next column.
pub(crate) enum BreakableContents<'a> {
    Block(&'a BlockContainer),
    Flex(&'a [ArcRefCell<FlexLevelBox>]),
    Grid(&'a [ArcRefCell<TaffyItemBox>]),
}

impl BreakableContents<'_> {
    fn child_box(&self, index: usize) -> Option<LayoutBox> {
        match self {
            Self::Block(BlockContainer::BlockLevelBoxes(boxes)) => {
                boxes.get(index).cloned().map(LayoutBox::BlockLevel)
            },
            Self::Block(BlockContainer::InlineFormattingContext(..)) => None,
            Self::Flex(boxes) => boxes.get(index).cloned().map(LayoutBox::FlexLevel),
            Self::Grid(boxes) => boxes.get(index).cloned().map(LayoutBox::TaffyItemBox),
        }
    }

    fn len(&self) -> usize {
        match self {
            Self::Block(BlockContainer::BlockLevelBoxes(boxes)) => boxes.len(),
            Self::Block(BlockContainer::InlineFormattingContext(..)) => 0,
            Self::Flex(boxes) => boxes.len(),
            Self::Grid(boxes) => boxes.len(),
        }
    }

    /// The box a fragment is of: they are in the same order, save for flex and grid items
    /// moved by `order`.
    fn box_of(&self, fragment: &BoxFragment, index: usize) -> Option<LayoutBox> {
        let is_its_box = |layout_box: &LayoutBox| {
            layout_box
                .with_base(|base| base.base_fragment_info.tag == fragment.base.tag)
                .unwrap_or_default()
        };
        self.child_box(index).filter(is_its_box).or_else(|| {
            (0..self.len())
                .filter_map(|index| self.child_box(index))
                .find(is_its_box)
        })
    }
}

/// A box, a line or anything else in the tall column. The positions are from its top.
struct Piece {
    fragment: Fragment,
    layout_box: Option<LayoutBox>,
    top: Au,
    bottom: Au,
    content_top: Au,
    content_bottom: Au,
    /// `None` when it cannot be cut.
    children: Option<Vec<Piece>>,
}

/// A box with `column-span: all`: the columns end before it and start again after it.
struct Spanner {
    layout_box: ArcRefCell<BlockLevelBox>,
    fragment: Fragment,
    /// Where the columns before it end and those after it start, in the tall column.
    before: Au,
    after: Au,
}

/// Where the tall column can be cut.
#[derive(Default)]
struct Cuts {
    /// What cannot be cut, from top to bottom without overlaps.
    solid: Vec<(Au, Au)>,
    /// The margins between boxes: they disappear where the column is cut.
    gaps: Vec<(Au, Au)>,
    spanners: Vec<Spanner>,
    contains_floats: bool,
}

/// The least a position can move.
const STEP: Au = Au(1);

impl Cuts {
    fn collect(
        &mut self,
        contents: &BreakableContents,
        fragments: &[Fragment],
        origin: Au,
        spanners_allowed: bool,
        is_root: bool,
    ) -> Vec<Piece> {
        let mut pieces: Vec<Piece> = Vec::with_capacity(fragments.len());
        // The part covered by the boxes so far.
        let mut covered: Vec<(Au, Au)> = Vec::with_capacity(fragments.len());
        let mut end = origin;
        let mut after_spanner = None;
        for (index, fragment) in fragments.iter().enumerate() {
            let is_out_of_flow = matches!(
                fragment,
                Fragment::AbsoluteOrFixedPositionedPlaceholder(..) | Fragment::LayoutRoot(..)
            );
            let piece = match fragment {
                Fragment::Box(box_fragment) => {
                    let layout_box = contents.box_of(box_fragment, index);
                    if spanners_allowed &&
                        let Some(LayoutBox::BlockLevel(block)) = &layout_box &&
                        matches!(&*block.borrow(), BlockLevelBox::Independent(..)) &&
                        box_fragment.style().get_column().column_span == ColumnSpan::All
                    {
                        let margin = match pieces.last().map(|piece| &piece.fragment) {
                            Some(Fragment::Box(previous)) if is_root => previous.margin().bottom,
                            _ => Au::zero(),
                        };
                        self.spanners.push(Spanner {
                            layout_box: block.clone(),
                            fragment: fragment.clone(),
                            before: end + margin.max(Au::zero()),
                            after: origin + box_fragment.margin_rect().max_y(),
                        });
                        after_spanner = Some(self.spanners.len() - 1);
                        continue;
                    }
                    self.box_piece(box_fragment, layout_box, origin, spanners_allowed)
                },
                Fragment::Float(float) => {
                    let rect = float.margin_rect();
                    self.whole_piece(fragment, origin + rect.min_y(), origin + rect.max_y())
                },
                Fragment::Positioning(line) => {
                    let rect = line.base.rect();
                    let mut bottom = origin + rect.max_y();
                    if self.contains_floats {
                        bottom = bottom.max(floats_end(&line.children, origin + rect.min_y()));
                    }
                    self.whole_piece(fragment, origin + rect.min_y(), bottom)
                },
                Fragment::AbsoluteOrFixedPositionedPlaceholder(..) => Piece::whole(fragment, end, end),
                Fragment::LayoutRoot(..) => {
                    let rect = fragment.base().map(|base| base.rect()).unwrap_or_default();
                    Piece::whole(fragment, origin + rect.min_y(), origin + rect.max_y())
                },
                _ => {
                    let rect = fragment.base().map(|base| base.rect()).unwrap_or_default();
                    self.whole_piece(fragment, origin + rect.min_y(), origin + rect.max_y())
                },
            };
            if !is_out_of_flow {
                if let Some(spanner) = after_spanner.take() {
                    // The margin after the spanning box is not that of the columns.
                    let margin = match &piece.fragment {
                        Fragment::Box(next) if is_root => next.margin().top.max(Au::zero()),
                        _ => Au::zero(),
                    };
                    self.spanners[spanner].after = piece.top - margin;
                }
                covered.push((piece.top, piece.bottom));
                end = end.max(piece.bottom);
            }
            pieces.push(piece);
        }

        covered.sort_unstable();
        let mut covered = covered.into_iter();
        if let Some((_, mut end)) = covered.next() {
            for (top, bottom) in covered {
                if top > end {
                    self.gaps.push((end, top));
                }
                end = end.max(bottom);
            }
        }
        pieces
    }

    fn whole_piece(&mut self, fragment: &Fragment, top: Au, bottom: Au) -> Piece {
        if bottom > top {
            self.solid.push((top, bottom));
        }
        Piece::whole(fragment, top, bottom)
    }

    fn box_piece(
        &mut self,
        fragment: &Arc<BoxFragment>,
        layout_box: Option<LayoutBox>,
        origin: Au,
        spanners_allowed: bool,
    ) -> Piece {
        let border_rect = fragment.border_rect();
        let content_rect = fragment.content_rect();
        let mut piece = Piece::whole(
            &Fragment::Box(fragment.clone()),
            origin + border_rect.min_y(),
            origin + border_rect.max_y(),
        );
        piece.content_top = origin + content_rect.min_y();
        piece.content_bottom = origin + content_rect.max_y();

        let cannot_be_cut = fragment
            .base
            .flags
            .intersects(FragmentFlags::IS_REPLACED | FragmentFlags::IS_BUTTON) ||
            matches!(
                fragment.style().get_box().break_inside,
                BreakWithin::Avoid | BreakWithin::AvoidColumn
            ) ||
            (fragment.children.is_empty() && content_rect.size.height.is_zero());
        let mut collect = |contents: Option<BreakableContents>, spanners_allowed| {
            // What `align-content` moved is all in one fragment.
            contents
                .filter(|_| {
                    !fragment.children.iter().any(|child| {
                        matches!(child, Fragment::Positioning(child) if !child.is_line_box())
                    })
                })
                .map(|contents| {
                    self.collect(
                        &contents,
                        &fragment.children,
                        piece.content_top,
                        spanners_allowed,
                        false,
                    )
                })
        };
        if !cannot_be_cut {
            piece.children = match &layout_box {
                Some(LayoutBox::BlockLevel(block)) => match &*block.borrow() {
                    BlockLevelBox::SameFormattingContextBlock(block) => collect(
                        Some(BreakableContents::Block(&block.contents)),
                        spanners_allowed,
                    ),
                    BlockLevelBox::Independent(context) => {
                        collect(context.breakable_contents(), false)
                    },
                    _ => None,
                },
                Some(LayoutBox::FlexLevel(item)) => match &*item.borrow() {
                    FlexLevelBox::FlexItem(item) => collect(
                        item.independent_formatting_context.breakable_contents(),
                        false,
                    ),
                    _ => None,
                },
                Some(LayoutBox::TaffyItemBox(item)) => {
                    collect(item.borrow().breakable_contents(), false)
                },
                _ => None,
            };
        }
        piece.layout_box = layout_box;

        let mut solid = |top: Au, bottom: Au| {
            if bottom > top {
                self.solid.push((top, bottom));
            }
        };
        if piece.children.is_none() {
            solid(piece.top, piece.bottom);
        } else {
            // The padding and the border stay with the first and the last line.
            if piece.content_top > piece.top {
                solid(piece.top, piece.content_top + STEP);
            }
            if piece.bottom > piece.content_bottom {
                solid(piece.content_bottom - STEP, piece.bottom);
            }
        }
        piece
    }

    /// Put what was collected in order.
    fn sort(&mut self) {
        fn merge(ranges: &mut Vec<(Au, Au)>, touching: bool) {
            ranges.sort_unstable();
            let mut merged: Vec<(Au, Au)> = Vec::with_capacity(ranges.len());
            for (top, bottom) in ranges.drain(..) {
                match merged.last_mut() {
                    Some(last) if top < last.1 || (touching && top == last.1) => {
                        last.1 = last.1.max(bottom)
                    },
                    _ => merged.push((top, bottom)),
                }
            }
            *ranges = merged;
        }
        merge(&mut self.solid, false);
        merge(&mut self.gaps, true);
        // Beside what is in another flex item or a float the margin cannot go.
        let solid = &self.solid;
        self.gaps.retain(|(top, bottom)| {
            let next = solid.partition_point(|solid| solid.1 <= *top);
            solid.get(next).is_none_or(|solid| solid.0 >= *bottom)
        });
    }

    /// Where a column that starts at `start` and can go as far as `limit` ends, and where the
    /// next one starts.
    fn next(&self, start: Au, limit: Au) -> (Au, Au) {
        let solid_at = |position: Au| {
            self.solid
                .get(self.solid.partition_point(|solid| solid.1 <= position))
                .filter(|solid| solid.0 < position)
        };
        let mut cut = solid_at(limit).map_or(limit, |solid| solid.0);
        if cut <= start {
            // Not even the first thing fits: it goes over the end of the column.
            cut = solid_at(start + STEP).map_or(limit, |solid| solid.1);
        }
        match self
            .gaps
            .get(self.gaps.partition_point(|gap| gap.1 < cut))
            .filter(|gap| gap.0 <= cut && gap.1 > start)
        {
            Some(gap) => (gap.0.max(start), gap.1),
            None => (cut, cut),
        }
    }

    /// The columns for the part between `start` and `end` when they are `block_size` tall, and
    /// how many it would take: the last margin can need one more, which is not made. Stops
    /// past `most`.
    fn fill(&self, start: Au, end: Au, block_size: Au, most: usize) -> (Vec<(Au, Au)>, usize) {
        let mut columns = Vec::new();
        let mut from = start;
        loop {
            if end - from <= block_size {
                columns.push((from, end));
                return (columns, 0);
            }
            let (to, next) = self.next(from, from + block_size);
            columns.push((from, to.min(end)));
            if next >= end {
                return (columns, usize::from(to < end));
            }
            if columns.len() >= most {
                return (columns, 1);
            }
            from = next;
        }
    }

    /// The least height with which `count` columns are enough.
    fn balance(&self, start: Au, end: Au, count: usize) -> Au {
        let fits = |pixels: i32| {
            let block_size = Au::from_px(pixels);
            let (columns, more) = self.fill(start, end, block_size, count);
            columns.len() + more <= count && columns.iter().all(|(from, to)| *to - *from <= block_size)
        };
        let mut too_small = 0;
        let mut enough = (end - start).ceil_to_px().max(1);
        while enough - too_small > 1 {
            let middle = too_small + (enough - too_small) / 2;
            if fits(middle) {
                enough = middle;
            } else {
                too_small = middle;
            }
        }
        Au::from_px(enough)
    }
}

impl Piece {
    fn whole(fragment: &Fragment, top: Au, bottom: Au) -> Self {
        Self {
            fragment: fragment.clone(),
            layout_box: None,
            top,
            bottom,
            content_top: top,
            content_bottom: bottom,
            children: None,
        }
    }

    fn set_fragments(&self, fragments: Vec<Fragment>) {
        if let Some(layout_box) = &self.layout_box {
            layout_box.with_base(|base| base.set_fragments(fragments));
        }
    }

    /// Everything in it is in one column: a layout before this one could have cut it.
    fn restore(&self) {
        self.set_fragments(vec![self.fragment.clone()]);
        for child in self.children.iter().flatten() {
            child.restore();
        }
    }
}

/// How far down the floats of a line go.
fn floats_end(fragments: &[Fragment], origin: Au) -> Au {
    fragments
        .iter()
        .map(|fragment| match fragment {
            Fragment::Float(float) => origin + float.margin_rect().max_y(),
            Fragment::Box(inline) if !inline.is_replaced() => {
                floats_end(&inline.children, origin + inline.content_rect().min_y())
            },
            _ => origin,
        })
        .max()
        .unwrap_or(origin)
}

/// A part of the tall column with its place in the box.
struct Column {
    start: Au,
    end: Au,
    /// How far a box that goes on in the next column covers this one.
    full: Au,
    /// Of the start of this column, in the box.
    position: LogicalVec2<Au>,
}

fn column_at(columns: &[Column], position: Au) -> usize {
    columns
        .partition_point(|column| column.start <= position)
        .saturating_sub(1)
}

fn last_column(columns: &[Column], piece: &Piece) -> usize {
    let first = column_at(columns, piece.top);
    let Some(children) = &piece.children else {
        return first;
    };
    children
        .iter()
        .map(|child| last_column(columns, child))
        .max()
        .unwrap_or_default()
        .max(column_at(columns, piece.bottom - STEP))
        .max(first)
}

/// The fragments of `piece`, each with the column it is in.
fn cut(columns: &[Column], piece: &Piece) -> Vec<(usize, Fragment)> {
    let first = column_at(columns, piece.top);
    let last = last_column(columns, piece);
    let (Fragment::Box(whole), Some(children), true) =
        (&piece.fragment, &piece.children, last > first)
    else {
        piece.restore();
        return vec![(first, piece.fragment.clone())];
    };

    let mut children_in_columns: Vec<Vec<Fragment>> = vec![Vec::new(); last - first + 1];
    for (column, child) in children.iter().flat_map(|child| cut(columns, child)) {
        children_in_columns[column.max(first) - first].push(child);
    }

    // The contents can go on after the end of a box with a height of its own.
    let own_last = column_at(columns, piece.bottom - STEP).max(first);
    let whole_rect = whole.content_rect();
    let parts = children_in_columns
        .into_iter()
        .zip(first..)
        .map(|(children, index)| {
            let column = &columns[index];
            let top = match index == first {
                true => piece.content_top,
                false => column.start,
            };
            let bottom = match index.cmp(&own_last) {
                std::cmp::Ordering::Less => column.full,
                std::cmp::Ordering::Equal => piece.content_bottom,
                std::cmp::Ordering::Greater => top,
            };
            let moved = top - piece.content_top;
            let rect = PhysicalRect::new(
                PhysicalPoint::new(whole_rect.origin.x, whole_rect.origin.y + moved),
                PhysicalSize::new(whole_rect.size.width, (bottom - top).max(Au::zero())),
            );
            let children = match moved.is_zero() {
                true => children,
                false => vec![Fragment::Positioning(PositioningFragment::new_with_children(
                    whole.style().clone(),
                    PhysicalRect::new(PhysicalPoint::new(Au::zero(), -moved), whole_rect.size),
                    children,
                ))],
            };
            (rect, children, index == first, index == own_last)
        })
        .collect();
    let fragments: Vec<Fragment> = whole
        .cut_in_columns(parts)
        .into_iter()
        .map(|part| Fragment::Box(Arc::new(part)))
        .collect();
    piece.set_fragments(fragments.clone());
    (first..).zip(fragments).collect()
}

/// The absolutely positioned boxes that were found in `fragment`.
fn collect_hoisted(fragment: &Fragment, hoisted: &mut Vec<ArcRefCell<HoistedSharedFragment>>) {
    let children = match fragment {
        Fragment::Box(fragment) | Fragment::Float(fragment) => &fragment.children,
        Fragment::Positioning(fragment) => &fragment.children,
        Fragment::AbsoluteOrFixedPositionedPlaceholder(shared) => {
            hoisted.push(shared.clone());
            return;
        },
        _ => return,
    };
    for child in children {
        collect_hoisted(child, hoisted);
    }
}

/// Cut in columns what was laid out in one of their width. `containing_block` is that of the
/// box, `column_containing_block` that of one column. Returns how tall the result is.
#[expect(clippy::too_many_arguments)]
pub(super) fn cut_in_columns(
    layout_context: &LayoutContext,
    positioning_context: &mut PositioningContext,
    contents: &BlockContainer,
    contains_floats: bool,
    base: &LayoutBoxBase,
    containing_block: &ContainingBlock,
    columns: &Columns,
    hoisted_before: PositioningContextLength,
    layout: &mut IndependentFormattingContextLayoutResult,
    content_block_size: Au,
) -> Au {
    let style = &base.style;
    let writing_mode: WritingMode = style.writing_mode;
    let fragments = std::mem::replace(&mut layout.fragments, FragmentChildren::Logical(vec![]));
    if fragments.is_empty() {
        layout.fragments = fragments;
        return content_block_size;
    }
    let tall_column = LogicalVec2 {
        inline: columns.inline_size,
        block: content_block_size,
    };
    let fragments = fragments.into_physical_fragments(writing_mode, tall_column);

    let mut cuts = Cuts {
        contains_floats,
        ..Default::default()
    };
    let pieces = cuts.collect(
        &BreakableContents::Block(contents),
        &fragments,
        Au::zero(),
        true,
        true,
    );
    let end = pieces
        .iter()
        .map(|piece| piece.bottom)
        .max()
        .unwrap_or_default();
    if cuts.spanners.last().is_none_or(|spanner| spanner.after < end) && content_block_size > end {
        cuts.gaps.push((end, content_block_size));
    }
    cuts.sort();

    // The height the box has or cannot go past.
    layout.depends_on_block_constraints = true;
    let available = match containing_block.size.maybe_quirky_block_size {
        SizeConstraint::Definite(block_size) => Some(block_size),
        SizeConstraint::MinMax(_, max) => max,
    }
    .map(|available| available.max(Au::from_px(1)));

    let mut placed: Vec<Column> = Vec::new();
    let mut rules = Vec::new();
    let mut spanner_fragments = Vec::new();
    let mut hoisted_in_spanners = PositioningContext::default();
    let mut from = Au::zero();
    // How far down the box is filled, and the margin of the spanning box before.
    let mut position = Au::zero();
    let mut margin = Au::zero();
    for index in 0..=cuts.spanners.len() {
        let spanner = cuts.spanners.get(index);
        let to = spanner.map_or(content_block_size, |spanner| spanner.before);
        if to > from {
            position += std::mem::take(&mut margin);
            let mut is_limited = false;
            let block_size = if style.get_column().column_fill == ColumnFill::Auto &&
                spanner.is_none()
            {
                available.map_or(to - from, |available| available - position)
            } else {
                let balanced = cuts.balance(from, to, columns.count);
                let limit = available.map_or(balanced, |available| available - position);
                is_limited = limit < balanced;
                balanced.min(limit)
            }
            .max(Au::from_px(1));
            let (ranges, _) = cuts.fill(from, to, block_size, usize::MAX);
            let mut tallest = ranges
                .iter()
                .map(|(from, to)| *to - *from)
                .max()
                .unwrap_or_default();
            let goes_on = |cut: Au| {
                pieces
                    .iter()
                    .any(|piece| piece.children.is_some() && piece.top < cut && piece.bottom > cut)
            };
            if is_limited || ranges.iter().skip(1).any(|(from, _)| goes_on(*from)) {
                tallest = tallest.max(block_size);
            }
            for column in 1..ranges.len() {
                let start = columns.inline_start(column) - columns.gap;
                let left = match writing_mode.is_bidi_ltr() {
                    true => start,
                    false => containing_block.inline_size() - start - columns.gap,
                };
                rules.push(PhysicalRect::new(
                    PhysicalPoint::new(left, position),
                    PhysicalSize::new(columns.gap, tallest),
                ));
            }
            placed.extend(ranges.into_iter().enumerate().map(|(column, (start, end))| {
                Column {
                    start,
                    end,
                    full: start + block_size,
                    position: LogicalVec2 {
                        inline: columns.inline_start(column),
                        block: position,
                    },
                }
            }));
            position += tallest;
        }

        let Some(spanner) = spanner else {
            break;
        };
        from = spanner.after;
        let mut hoisted = Vec::new();
        collect_hoisted(&spanner.fragment, &mut hoisted);
        positioning_context.forget(hoisted_before, &hoisted);
        let mut spanner_positioning_context = PositioningContext::default();
        let mut fragment = spanner.layout_box.borrow().layout(
            layout_context,
            &mut spanner_positioning_context,
            containing_block,
            None,
            None,
            LogicalSides1D::new(false, false),
            false, /* has_inline_parent */
        );
        if let Fragment::Box(spanner) = &fragment.fragment {
            let margins = spanner.margin();
            position += margin.max(margins.top);
            fragment.logical_rect.start_corner.block += position;
            position += spanner.border_rect().size.height;
            margin = margins.bottom;
        }
        spanner_positioning_context.adjust_static_position_of_hoisted_fragments(
            &fragment.logical_rect,
            writing_mode,
            PositioningContextLength::zero(),
        );
        hoisted_in_spanners.append(spanner_positioning_context);
        spanner_fragments.push(fragment);
    }
    position += margin;
    if placed.is_empty() {
        placed.push(Column {
            start: Au::zero(),
            end: Au::zero(),
            full: Au::zero(),
            position: LogicalVec2::zero(),
        });
    }

    let move_to_column = |block: Au| {
        let column = &placed[column_at(&placed, block)];
        LogicalVec2 {
            inline: column.position.inline,
            block: column.position.block - column.start,
        }
    };
    positioning_context.move_static_positions(
        hoisted_before,
        tall_column,
        writing_mode,
        move_to_column,
    );
    positioning_context.append(hoisted_in_spanners);
    let move_baseline = |baseline: Au| baseline + move_to_column(baseline).block;
    layout.baselines.first = layout.baselines.first.map(move_baseline);
    layout.baselines.last = layout.baselines.last.map(move_baseline);

    let mut children: Vec<Vec<Fragment>> = placed.iter().map(|_| Vec::new()).collect();
    for (column, fragment) in pieces.iter().flat_map(|piece| cut(&placed, piece)) {
        children[column].push(fragment);
    }
    let mut fragments: Vec<_> = placed
        .iter()
        .zip(children)
        .map(|(column, children)| {
            let rect = LogicalRect {
                start_corner: LogicalVec2 {
                    inline: column.position.inline,
                    block: column.position.block - column.start,
                },
                size: LogicalVec2 {
                    inline: columns.inline_size,
                    block: column.end - column.start,
                },
            };
            let fragment = PositioningFragment::new_with_children(
                style.clone(),
                rect.as_physical_deprecated(containing_block),
                children,
            );
            WithLogicalRect::new(Fragment::Positioning(fragment), rect)
        })
        .collect();
    fragments.append(&mut spanner_fragments);
    layout.fragments = FragmentChildren::Logical(fragments);
    if !rules.is_empty() {
        layout.specific_layout_info = Some(SpecificLayoutInfo::Columns(rules));
    }
    position
}

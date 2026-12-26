/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: a bar whose `width` is animated is laid out again at each
//! tick, and at most ticks it fills the same pixels as before. A layout after which
//! everything falls where it was painted needs no other stacking context tree and no
//! other display list. A [`Picture`] is what was painted, box by box, to compare the
//! next layouts with.

use std::sync::Arc;

use app_units::Au;
use rustc_hash::FxHashMap;
use servo_arc::Arc as ServoArc;
use servo_geometry::FastLayoutTransform;
use style::properties::ComputedValues;
use style::values::computed::{Image, Overflow};
use style::values::computed::basic_shape::ClipPath;

use super::StackingContextTree;
use super::moves::RestyledBoxes;
use crate::fragment_tree::{
    BackgroundMode, BoxFragment, Fragment, FragmentTree, LayoutRootFragment,
};
use crate::geom::PhysicalRect;
use crate::style_ext::ComputedValuesExt;

pub(crate) struct Part {
    /// Never a `LayoutRoot`: what it holds.
    fragment: Fragment,
    /// The border box, or the content box of what is not a box, in the page.
    place: PhysicalRect<Au>,
    /// It is in something with a transform, which may enlarge what is less than a pixel.
    transformed: bool,
    /// Not kept of what the last layout did not touch.
    children: Option<Vec<Part>>,
}

pub(crate) enum Picture {
    /// The whole page.
    Page(Vec<Part>),
    /// Only some layout roots: nothing else was laid out since the page was painted.
    LayoutRoots(Vec<(LayoutRootFragment, Part)>),
}

/// What a comparison finds on its way.
struct Comparison<'a> {
    /// The boxes that a new style had laid out again, with the style each had.
    old_styles: FxHashMap<*const BoxFragment, &'a ServoArc<ComputedValues>>,
    /// How many of those there were.
    found: usize,
    /// Each fragment that another took the place of, with that one.
    replaced: Vec<(Fragment, Fragment)>,
    pixels_per_px: f32,
    /// Whether the same fragment in the same place has the same things in it.
    whole_layout: bool,
}

impl Picture {
    pub(crate) fn of_page(fragment_tree: &FragmentTree) -> Self {
        let containing_rect = &fragment_tree.initial_containing_block;
        Self::Page(
            fragment_tree
                .root_fragments
                .iter()
                .map(|fragment| Part::new(fragment, containing_rect, false))
                .collect(),
        )
    }

    /// Adds the layout roots, about to be laid out, that this has not. What is not all of
    /// the page only knows of them.
    pub(crate) fn add_layout_roots(
        &mut self,
        roots: impl Iterator<Item = LayoutRootFragment>,
        stacking_context_tree: &StackingContextTree,
        pixels_per_px: f32,
    ) {
        let Self::LayoutRoots(known) = self else {
            return;
        };
        for root in roots {
            if known.iter().any(|(known, _)| known.fragment.ptr_eq(&root.fragment)) {
                continue;
            }
            let part = {
                let fragment = root.inner_box_fragment();
                let on_whole_pixels = fragment.spatial_tree_node.get().is_some_and(|node| {
                    let transform = stacking_context_tree
                        .paint_info
                        .scroll_tree
                        .cumulative_root_to_node_transform(node);
                    matches!(transform, Some(FastLayoutTransform::Offset(offset)) if
                        [offset.x, offset.y].iter().all(|offset| {
                            let pixels = offset * pixels_per_px;
                            (pixels - pixels.round()).abs() < 0.01
                        }))
                });
                Part::new(
                    &root.inner(),
                    &fragment.cumulative_parent_content_rect.get(),
                    !on_whole_pixels,
                )
            };
            known.push((root, part));
        }
    }

    /// Whether what a layout just made is drawn with the same pixels. If so this has the
    /// new fragments from now on, still where they were painted, and gives back each
    /// fragment that another took the place of, with that one.
    pub(crate) fn shows(
        &mut self,
        fragment_tree: &FragmentTree,
        whole_layout: bool,
        restyled: &RestyledBoxes,
        pixels_per_px: f32,
    ) -> Option<Vec<(Fragment, Fragment)>> {
        let mut comparison = Comparison {
            old_styles: restyled
                .laid_out
                .iter()
                .map(|(fragment, style)| (Arc::as_ptr(fragment), style))
                .collect(),
            found: 0,
            replaced: Vec::new(),
            pixels_per_px,
            whole_layout,
        };
        let same = match self {
            Self::Page(parts) => {
                let containing_rect = &fragment_tree.initial_containing_block;
                comparison.all_same(parts, &fragment_tree.root_fragments, containing_rect)
            },
            Self::LayoutRoots(roots) => {
                !whole_layout &&
                    roots.iter_mut().all(|(root, part)| {
                        let containing_rect = match &part.fragment {
                            Fragment::Box(old) => old.cumulative_parent_content_rect.get(),
                            _ => return false,
                        };
                        comparison.same(part, &root.inner(), &containing_rect)
                    })
            },
        };
        // Or a box was laid out anew that this did not know of.
        (same && comparison.found == comparison.old_styles.len()).then_some(comparison.replaced)
    }
}

impl Comparison<'_> {
    fn all_same(
        &mut self,
        parts: &mut [Part],
        fragments: &[Fragment],
        containing_rect: &PhysicalRect<Au>,
    ) -> bool {
        parts.len() == fragments.len() &&
            parts
                .iter_mut()
                .zip(fragments)
                .all(|(part, fragment)| self.same(part, fragment, containing_rect))
    }

    fn same(
        &mut self,
        part: &mut Part,
        fragment: &Fragment,
        containing_rect: &PhysicalRect<Au>,
    ) -> bool {
        if let Fragment::LayoutRoot(root) = fragment {
            return self.same(part, &root.inner(), containing_rect);
        }
        // Without another stacking context tree nobody else writes this in the fragments.
        fragment.set_cumulative_content_rect(containing_rect);
        let place = place_of(fragment, containing_rect);
        let same_fragment = part.is(fragment);
        let same_place = part.place == place;
        if same_fragment && same_place && self.whole_layout {
            // Its ancestors were laid out, and it was not.
            part.children = None;
            return true;
        }

        if let Fragment::Box(old) | Fragment::Float(old) = &part.fragment {
            self.found += usize::from(self.old_styles.contains_key(&Arc::as_ptr(old)));
        }
        if !part.same_but_for_place(fragment, &self.old_styles) {
            return false;
        }
        if !same_place &&
            (part.transformed ||
                !is_plain(fragment) ||
                pixels(&part.place, self.pixels_per_px) != pixels(&place, self.pixels_per_px))
        {
            return false;
        }
        if !same_fragment {
            let old = std::mem::replace(&mut part.fragment, fragment.clone());
            self.replaced.push((old, fragment.clone()));
        }
        let Some((children, containing_rect)) = children_of(fragment, containing_rect) else {
            return true;
        };
        match &mut part.children {
            Some(parts) => self.all_same(parts, children, &containing_rect),
            // It was in a part of the page that no layout touched, until now.
            None => false,
        }
    }
}

fn place_of(fragment: &Fragment, containing_rect: &PhysicalRect<Au>) -> PhysicalRect<Au> {
    let rect = match fragment {
        Fragment::Box(fragment) | Fragment::Float(fragment) => fragment.border_rect(),
        _ => match fragment.base() {
            Some(base) => base.rect(),
            None => return PhysicalRect::zero(),
        },
    };
    rect.translate(containing_rect.origin.to_vector())
}

fn children_of<'a>(
    fragment: &'a Fragment,
    containing_rect: &PhysicalRect<Au>,
) -> Option<(&'a [Fragment], PhysicalRect<Au>)> {
    let (children, rect) = match fragment {
        Fragment::Box(fragment) | Fragment::Float(fragment) => {
            (&fragment.children, fragment.content_rect())
        },
        Fragment::Positioning(fragment) => (&fragment.children, fragment.base.rect()),
        _ => return None,
    };
    Some((children, rect.translate(containing_rect.origin.to_vector())))
}

impl StackingContextTree {
    /// Gives the fragments of a new layout what this tree wrote in those they replace.
    pub(crate) fn adopt(&mut self, replaced: &[(Fragment, Fragment)]) {
        let mut boxes = FxHashMap::default();
        for pair in replaced {
            match pair {
                (Fragment::Box(old), Fragment::Box(new)) |
                (Fragment::Float(old), Fragment::Float(new)) => {
                    new.spatial_tree_node.set(old.spatial_tree_node.get());
                    if let Some(old) = old.rare_data.get() {
                        let old = old.borrow();
                        let mut new = new.ensure_rare_data();
                        new.resolved_sticky_insets = old.resolved_sticky_insets.clone();
                        new.generated_clip_id = old.generated_clip_id;
                        new.generated_scroll_tree_node_id = old.generated_scroll_tree_node_id;
                        new.moving_frame = old.moving_frame;
                    }
                    boxes.insert(Arc::as_ptr(old), new);
                },
                (Fragment::Positioning(old), Fragment::Positioning(new)) => {
                    new.spatial_tree_node.set(old.spatial_tree_node.get());
                },
                _ => {},
            }
        }
        let moving = &mut self.moving;
        for fragment in moving
            .frames
            .values_mut()
            .chain(moving.scroll_frames.values_mut().map(|(fragment, _)| fragment))
        {
            if let Some(new) = boxes.get(&Arc::as_ptr(fragment)) {
                *fragment = (*new).clone();
            }
        }
    }
}

/// What the boxes know of their own movement goes to those that replace them.
pub(crate) fn adopt_movement(replaced: &[(Fragment, Fragment)]) {
    for pair in replaced {
        if let (Fragment::Box(old), Fragment::Box(new)) | (Fragment::Float(old), Fragment::Float(new)) =
            pair &&
            let Some(old) = old.rare_data.get()
        {
            let old = old.borrow();
            let mut new = new.ensure_rare_data();
            new.last_move = old.last_move;
            new.moves = old.moves;
            new.moving_opacity = old.moving_opacity;
        }
    }
}

impl Part {
    fn new(fragment: &Fragment, containing_rect: &PhysicalRect<Au>, transformed: bool) -> Self {
        if let Fragment::LayoutRoot(root) = fragment {
            return Self::new(&root.inner(), containing_rect, transformed);
        }
        let transformed = transformed ||
            matches!(fragment, Fragment::Box(fragment) | Fragment::Float(fragment) if
                fragment.style().has_effective_transform_or_perspective(fragment.base.flags));
        Self {
            fragment: fragment.clone(),
            place: place_of(fragment, containing_rect),
            transformed,
            children: children_of(fragment, containing_rect).map(|(children, containing_rect)| {
                children
                    .iter()
                    .map(|child| Self::new(child, &containing_rect, transformed))
                    .collect()
            }),
        }
    }

    fn is(&self, fragment: &Fragment) -> bool {
        match (&self.fragment, fragment) {
            (Fragment::Box(old), Fragment::Box(new)) |
            (Fragment::Float(old), Fragment::Float(new)) => Arc::ptr_eq(old, new),
            (Fragment::Positioning(old), Fragment::Positioning(new)) => Arc::ptr_eq(old, new),
            (Fragment::Text(old), Fragment::Text(new)) => Arc::ptr_eq(old, new),
            (Fragment::Image(old), Fragment::Image(new)) => Arc::ptr_eq(old, new),
            (Fragment::IFrame(old), Fragment::IFrame(new)) => Arc::ptr_eq(old, new),
            _ => false,
        }
    }

    fn same_but_for_place(
        &self,
        new: &Fragment,
        old_styles: &FxHashMap<*const BoxFragment, &ServoArc<ComputedValues>>,
    ) -> bool {
        match (&self.fragment, new) {
            (Fragment::Box(old), Fragment::Box(new)) |
            (Fragment::Float(old), Fragment::Float(new)) => {
                let new_style = new.style();
                let same_style = match old_styles.get(&Arc::as_ptr(old)) {
                    Some(old_style) => new_style.same_but_for_size(old_style),
                    None if Arc::ptr_eq(old, new) => return true,
                    None => new_style.same_but_for_size(&old.style()),
                };
                same_style &&
                    (Arc::ptr_eq(old, new) ||
                        (old.base.tag == new.base.tag &&
                            old.base.flags.bits() == new.base.flags.bits() &&
                            old.has_same_border_and_padding(new) &&
                            matches!(
                                (&old.background_mode, &new.background_mode),
                                (BackgroundMode::Normal, BackgroundMode::Normal) |
                                    (BackgroundMode::None, BackgroundMode::None)
                            ) &&
                            old.is_painted_from_its_style() &&
                            new.is_painted_from_its_style()))
            },
            (Fragment::Positioning(old), Fragment::Positioning(new)) => {
                Arc::ptr_eq(old, new) ||
                    (old.base.tag == new.base.tag &&
                        old.base.flags.bits() == new.base.flags.bits() &&
                        old.ellipsis.is_none() &&
                        new.ellipsis.is_none())
            },
            (Fragment::Text(old), Fragment::Text(new)) => {
                Arc::ptr_eq(old, new) ||
                    (Arc::ptr_eq(&old.run_data, &new.run_data) &&
                        old.character_range_in_dom_node == new.character_range_in_dom_node &&
                        old.font_key == new.font_key &&
                        old.justification_adjustment == new.justification_adjustment &&
                        old.is_empty_for_text_cursor == new.is_empty_for_text_cursor &&
                        old.glyphs.len() == new.glyphs.len() &&
                        old.glyphs
                            .iter()
                            .zip(&new.glyphs)
                            .all(|(old, new)| Arc::ptr_eq(old, new)))
            },
            (Fragment::Image(old), Fragment::Image(new)) => {
                Arc::ptr_eq(old, new) ||
                    (old.image_key == new.image_key &&
                        old.clip == new.clip &&
                        old.is_canvas == new.is_canvas &&
                        old.showing_broken_image_icon == new.showing_broken_image_icon &&
                        old.url == new.url &&
                        Arc::ptr_eq(&old.selected, &new.selected) &&
                        new.style.borrow().same_but_for_size(&old.style.borrow()))
            },
            (Fragment::IFrame(old), Fragment::IFrame(new)) => {
                Arc::ptr_eq(old, new) ||
                    (old.pipeline_id == new.pipeline_id &&
                        new.style.borrow().same_but_for_size(&old.style.borrow()))
            },
            (
                Fragment::AbsoluteOrFixedPositionedPlaceholder(..),
                Fragment::AbsoluteOrFixedPositionedPlaceholder(..),
            ) => true,
            _ => false,
        }
    }
}

/// Whether it is drawn as a rectangle of one color, whose edges WebRender puts on
/// the pixels, or not at all.
fn is_plain(fragment: &Fragment) -> bool {
    let fragment = match fragment {
        Fragment::Box(fragment) | Fragment::Float(fragment) => fragment,
        Fragment::Positioning(fragment) => return fragment.ellipsis.is_none(),
        _ => return false,
    };
    let style = fragment.style();
    let (background, border, svg) =
        (style.get_background(), style.get_border(), style.get_svg());
    let overflow = style.effective_overflow(fragment.base.flags);
    // A corner in % of the box is another when the box is a little larger.
    let fixed_corners = [
        &border.border_top_left_radius,
        &border.border_top_right_radius,
        &border.border_bottom_right_radius,
        &border.border_bottom_left_radius,
    ]
    .iter()
    .all(|corner| {
        corner.0.width.0.to_length().is_some() && corner.0.height.0.to_length().is_some()
    });
    overflow.x == Overflow::Visible &&
        overflow.y == Overflow::Visible &&
        fixed_corners &&
        background
            .background_image
            .0
            .iter()
            .all(|image| matches!(image, Image::None)) &&
        matches!(border.border_image_source, Image::None) &&
        style.get_effects().box_shadow.0.is_empty() &&
        style.get_effects().filter.0.is_empty() &&
        style.get_effects().backdrop_filter.0.is_empty() &&
        matches!(svg.clip_path, ClipPath::None) &&
        svg.mask_image
            .0
            .iter()
            .all(|image| matches!(image, Image::None))
}

fn pixels(place: &PhysicalRect<Au>, pixels_per_px: f32) -> [i32; 4] {
    [
        place.min_x(),
        place.min_y(),
        place.max_x(),
        place.max_y(),
    ]
    .map(|edge| (edge.to_f32_px() * pixels_per_px).round() as i32)
}

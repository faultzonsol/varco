/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: an element that only gets another `transform` or another
//! `opacity`, as in most animations, is drawn there from the display list that is
//! already in WebRender, which gets only the new values. The first times it changes
//! the page is painted anew, the second with a key in place of its value; the next
//! ones cost no stacking context tree and no display list. WebRender lines borders
//! and edges up with the pixels for the place where they were painted, so what comes
//! to rest elsewhere is painted there once more ([`StackingContextTree::settle`]).

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use app_units::Au;
use layout_api::{LayoutDamage, LayoutElement, LayoutNode};
use log::{Level, debug, log_enabled};
use malloc_size_of_derive::MallocSizeOf;
use paint_api::display_list::{Moves, SpatialTreeNodeInfo};
use rustc_hash::{FxHashMap, FxHashSet};
use script::layout_dom::ServoLayoutNode;
use servo_arc::Arc as ServoArc;
use style::dom::TElement;
use style::properties::ComputedValues;
use webrender_api::ReferenceFrameKind;
use webrender_api::units::LayoutTransform;

use super::StackingContextTree;
use super::conversions::ToWebRender;
use super::stacking_context::root_scroll_area;
use crate::dom::NodeExt;
use crate::fragment_tree::{BoxFragment, FragmentTree};
use crate::geom::PhysicalVec;
use crate::style_ext::ComputedValuesExt;

/// What moves twice within this time is moving, and what did not for as long is at
/// rest.
const REST: Duration = Duration::from_millis(250);

/// What a [`StackingContextTree`] knows of what can move in it.
#[derive(MallocSizeOf)]
pub(crate) struct MovingParts {
    /// The reference frames that have a key, and their boxes.
    #[ignore_malloc_size_of = "the fragments are measured in their tree"]
    pub frames: FxHashMap<usize, Arc<BoxFragment>>,
    /// The boxes of the scroll frames, and where their containing blocks are: what
    /// moves in them changes how far they scroll.
    #[ignore_malloc_size_of = "the fragments are measured in their tree"]
    pub scroll_frames: FxHashMap<usize, (Arc<BoxFragment>, PhysicalVec<Au>)>,
    /// What moved and was not sent to be drawn yet.
    pub pending: Moves,
}

impl Default for MovingParts {
    fn default() -> Self {
        static TREES: AtomicU64 = AtomicU64::new(0);
        Self {
            frames: Default::default(),
            scroll_frames: Default::default(),
            pending: Moves {
                tree: TREES.fetch_add(1, Ordering::Relaxed),
                ..Default::default()
            },
        }
    }
}

impl MovingParts {
    pub(crate) fn take_pending(&mut self) -> Moves {
        let tree = self.pending.tree;
        std::mem::replace(
            &mut self.pending,
            Moves {
                tree,
                ..Default::default()
            },
        )
    }
}

/// The boxes that a restyle gave another style without laying them out, with the
/// style each had.
#[derive(Default)]
pub(crate) struct RestyledBoxes {
    pub(super) boxes: Vec<(Arc<BoxFragment>, ServoArc<ComputedValues>)>,
    /// local patch: the boxes with a style that has them laid out again.
    pub(super) laid_out: Vec<(Arc<BoxFragment>, ServoArc<ComputedValues>)>,
    /// Something else changed too.
    others: bool,
}

impl RestyledBoxes {
    /// To be called before the boxes of the node get their new style.
    pub(crate) fn add(&mut self, node: &ServoLayoutNode, damage: LayoutDamage) {
        let boxes = if damage.contains(LayoutDamage::Relayout) {
            &mut self.laid_out
        } else {
            &mut self.boxes
        };
        let before = boxes.len();
        node.with_layout_box_base_including_pseudos(|base| {
            for fragment in base.fragments().iter() {
                match fragment.retrieve_box_fragment() {
                    Some(fragment) => {
                        let style = fragment.style().clone();
                        boxes.push((fragment.clone(), style));
                    },
                    None => self.others = true,
                }
            }
        });
        if boxes.len() == before {
            self.others = true;
            debug!("Not only moved: a restyled node without boxes");
        }
    }

    /// Whether nothing changed that is not in a box this has.
    pub(crate) fn has_everything(&self) -> bool {
        !self.others
    }

    /// Whether every box is where it was, but for the layout.
    pub(crate) fn nothing_moved(&self) -> bool {
        self.boxes.is_empty()
    }

    #[expect(unsafe_code)]
    pub(crate) fn add_other(&mut self, node: &ServoLayoutNode, damage: LayoutDamage) {
        self.others = true;
        if log_enabled!(Level::Debug) &&
            let Some(element) = node.as_element()
        {
            let element = unsafe { element.dangerous_style_element() };
            let mut name = element.local_name().to_string();
            element.each_class(|class| name = format!("{name}.{}", &**class));
            debug!("Not only moved: {damage:?} of {name}");
        }
    }
}

pub(super) fn is_2d_scale_translation(transform: &LayoutTransform) -> bool {
    let t = transform;
    [t.m12, t.m13, t.m14, t.m21, t.m23, t.m24, t.m31, t.m32, t.m34, t.m43] == [0.; 10] &&
        t.m33 == 1. &&
        t.m44 == 1.
}

impl StackingContextTree {
    /// Takes the key from what came to rest. Returns whether there was any, for which
    /// the page has to be painted.
    pub(crate) fn settle(&self) -> bool {
        let mut settled = false;
        for fragment in self.moving.frames.values() {
            let mut rare_data = fragment.ensure_rare_data();
            if rare_data.last_move.is_none_or(|last| last.elapsed() >= REST) {
                rare_data.moves = false;
                settled = true;
            }
        }
        settled
    }

    /// Puts the boxes where their new styles say, if that is all that changed and
    /// this tree has keys for it. If not, it gives them their keys for the next
    /// time, and the tree has to be built again.
    pub(crate) fn move_boxes(
        &mut self,
        restyled: &RestyledBoxes,
        fragment_tree: &FragmentTree,
        up_to_date: bool,
    ) -> bool {
        static OPACITIES: AtomicU64 = AtomicU64::new(0);

        let mut possible = up_to_date && !restyled.others;
        let mut changed = false;
        let mut moves = Moves::default();
        let scroll_tree = &self.paint_info.scroll_tree;
        for (fragment, old) in &restyled.boxes {
            let new = fragment.style().clone();
            if !new.same_but_for_place_and_opacity(old) {
                debug!("Not only moved: the style of {:?}", fragment.base.tag);
                possible = false;
            }

            let (old_box, new_box) = (old.get_box(), new.get_box());
            if (old_box.transform != new_box.transform ||
                old_box.translate != new_box.translate ||
                old_box.rotate != new_box.rotate ||
                old_box.scale != new_box.scale) &&
                new.has_effective_transform(fragment.base.flags)
            {
                changed = true;
                let frame = fragment.moving_frame();
                {
                    let mut rare_data = fragment.ensure_rare_data();
                    let last = rare_data.last_move.replace(Instant::now());
                    rare_data.moves |= last.is_some_and(|last| last.elapsed() < REST);
                }
                // A box with a transform that can't be inverted is not drawn.
                match (
                    frame,
                    fragment.calculate_transform_matrix(&fragment.border_rect()),
                ) {
                    (Some(frame), Some(transform))
                        if transform.is_invertible() &&
                            (is_2d_scale_translation(&transform) ||
                                !matches!(
                                    scroll_tree.get_node(frame).info,
                                    SpatialTreeNodeInfo::ReferenceFrame(ref info)
                                        if matches!(info.kind, ReferenceFrameKind::Transform {
                                            is_2d_scale_translation: true, ..
                                        })
                                )) =>
                    {
                        moves.transforms.push((frame, transform))
                    },
                    (frame, _) => {
                        debug!("Not moved in place: the frame is {frame:?}");
                        possible = false
                    },
                }
            }

            let opacity = new.get_effects().opacity;
            if old.get_effects().opacity != opacity {
                changed = true;
                match fragment.moving_opacity() {
                    // Without opacity there is no stacking context to change it to.
                    Some(number) if opacity != 1.0 && old.get_effects().opacity != 1.0 => {
                        moves.opacities.push((number, opacity))
                    },
                    Some(_) => possible = false,
                    None => {
                        possible = false;
                        fragment.ensure_rare_data().moving_opacity =
                            Some(OPACITIES.fetch_add(1, Ordering::Relaxed));
                    },
                }
            }
        }
        // Damage with nothing to show for it is damage this does not know.
        if !possible || !changed {
            return false;
        }

        // What moved may reach farther in the scroll frames it is in, or less far.
        let mut seen = FxHashSet::default();
        for (frame, _) in &moves.transforms {
            let mut ancestor = scroll_tree.get_node(*frame).parent;
            while let Some(id) = ancestor {
                if !seen.insert(id.index) {
                    break;
                }
                let node = scroll_tree.get_node(id);
                ancestor = node.parent;
                let SpatialTreeNodeInfo::Scroll(info) = &node.info else {
                    continue;
                };
                let content_rect = if id == self.paint_info.root_scroll_node_id {
                    root_scroll_area(fragment_tree)
                } else if let Some((fragment, origin)) = self.moving.scroll_frames.get(&id.index) {
                    fragment
                        .with_style()
                        .scrollable_overflow()
                        .translate(*origin)
                        .to_webrender()
                } else {
                    return false;
                };
                if content_rect != info.content_rect {
                    if !info.offset_fits(&content_rect) {
                        debug!("Not moved in place: what holds it has scrolled too far");
                        return false;
                    }
                    moves.content_rects.push((id, content_rect));
                }
            }
        }

        self.paint_info.scroll_tree.apply_moves(&moves);
        let pending = &mut self.moving.pending;
        pending.transforms.extend(moves.transforms);
        pending.opacities.extend(moves.opacities);
        pending.content_rects.extend(moves.content_rects);
        true
    }
}

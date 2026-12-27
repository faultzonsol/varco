/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The set of animations for a document.

#![cfg_attr(crown, allow(crown::jscontext_first_arg))]

use std::cell::Cell;
use std::sync::Arc;
use std::time::Duration;

use cssparser::ToCss;
use embedder_traits::{AnimationState as AnimationsPresentState, UntrustedNodeAddress};
use js::context::{JSContext, NoGC};
use layout_api::AnimatingImages;
use libc::c_void;
use paint_api::ImageUpdate;
use parking_lot::RwLock;
use rustc_hash::{FxHashMap, FxHashSet};
use script_bindings::cell::DomRefCell;
use script_bindings::codegen::GenericBindings::WindowBinding::WindowMethods;
use script_bindings::domstring::TracedDOMString;
use script_bindings::refcounted::Trusted;
use serde::{Deserialize, Serialize};
use servo_base::id::PipelineId;
use servo_constellation_traits::ScriptToConstellationMessage;
use style::animation::{
    Animation, AnimationReach, AnimationSetKey, AnimationState, DocumentAnimationSet,
    ElementAnimationSet, KeyframesIterationState, Transition,
};
use style::dom::OpaqueNode;
use style::selector_parser::PseudoElement;
use stylo_atoms::Atom;
use timers::TimerId;

use crate::dom::NodeFlags;
use crate::dom::animation::Animation as ScriptedAnimation;
use crate::dom::animationevent::AnimationEvent;
use crate::dom::bindings::codegen::Bindings::AnimationEventBinding::AnimationEventInit;
use crate::dom::bindings::codegen::Bindings::EventBinding::EventInit;
use crate::dom::bindings::codegen::Bindings::TransitionEventBinding::TransitionEventInit;
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::num::Finite;
use crate::dom::bindings::root::{Dom, DomRoot};
use crate::dom::bindings::str::DOMString;
use crate::dom::bindings::trace::NoTrace;
use crate::dom::document::RenderingUpdateReason;
use crate::dom::element::Element;
use crate::dom::event::Event;
use crate::dom::eventtarget::EventTarget;
use crate::dom::node::{Node, NodeDamage, NodeTraits, from_untrusted_node_address};
use crate::dom::svg::svgsvgelement::SVGSVGElement;
use crate::dom::transitionevent::TransitionEvent;
use crate::dom::window::Window;
use crate::event_loop::script_thread::with_script_thread;

/// local patch: how often what moves where nobody sees it is looked at, in seconds: it may come
/// into view by itself.
const LOOK_AGAIN: f64 = 0.2;

/// local patch: an element whose animations nobody sees. They keep their time and have their
/// events, but the element gets another style only when a script asks for it.
#[derive(Clone, Copy)]
struct Asleep {
    /// Whether they move the element.
    moves: bool,
    /// The time of the style it has.
    styled_at: f64,
}

/// The set of animations for a document.
#[derive(Default, JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
pub(crate) struct AnimationManager {
    /// The map of nodes to their animation states.
    #[no_trace]
    sets: DocumentAnimationSet,

    /// The set of [`AnimatingImages`] which is used to communicate the addition
    /// and removal of animating images from layout.
    #[no_trace]
    #[conditional_malloc_size_of]
    animating_images: Arc<RwLock<AnimatingImages>>,

    /// Whether or not we have animations that are running.
    has_running_animations: Cell<bool>,

    /// A map of nodes with in-progress CSS transitions or pending events.
    rooted_animation_nodes: DomRefCell<FxHashMap<NoTrace<OpaqueNode>, Dom<Node>>>,

    /// A map of nodes with in-progress image animations. This is kept outside
    /// of [`Self::animating_images`] as that data structure is shared with layout.
    rooted_image_nodes: DomRefCell<FxHashMap<NoTrace<OpaqueNode>, Dom<Node>>>,

    /// A list of pending animation-related events.
    pending_events: DomRefCell<Vec<TransitionOrAnimationEvent>>,

    /// local patch: the animations scripts started that are moving or have an effect.
    script_animations: DomRefCell<Vec<Dom<ScriptedAnimation>>>,

    /// local patch: the events to send to these.
    #[no_trace]
    script_animation_events: DomRefCell<Vec<(Trusted<ScriptedAnimation>, Atom)>>,

    /// The timeline value at the last time all animations were marked dirty.
    /// This is used to prevent marking animations dirty when the timeline
    /// has not changed.
    timeline_value_at_last_dirty: Cell<f64>,

    /// The [`TimerId`] of the currently scheduled animated image update callback.
    #[no_trace]
    image_callback_timer_id: Cell<Option<TimerId>>,

    /// local patch: whether a timer will ask to look for what stopped moving,
    /// and whether it did.
    has_rest_timer: Cell<bool>,
    is_rest_due: Cell<bool>,

    /// local patch: the elements whose animations nobody sees.
    #[no_trace]
    #[ignore_malloc_size_of = "small, and seldom"]
    asleep: DomRefCell<FxHashMap<OpaqueNode, Asleep>>,

    /// local patch: those with a moving picture that nobody sees.
    #[no_trace]
    #[ignore_malloc_size_of = "small, and seldom"]
    unseen_images: DomRefCell<FxHashSet<OpaqueNode>>,

    /// local patch: the drawings with parts that move, by `<animate>` and the like.
    drawings: DomRefCell<Vec<Dom<SVGSVGElement>>>,

    /// local patch: whether a smooth scroll is on its way.
    has_moving_scrolls: Cell<bool>,

    /// local patch: the timer for the next event of what sleeps.
    #[no_trace]
    wake_timer_id: Cell<Option<TimerId>>,
}

impl AnimationManager {
    pub(crate) fn new() -> Self {
        AnimationManager {
            sets: Default::default(),
            animating_images: Default::default(),
            has_running_animations: Cell::new(false),
            rooted_animation_nodes: Default::default(),
            rooted_image_nodes: Default::default(),
            pending_events: Default::default(),
            script_animations: Default::default(),
            script_animation_events: Default::default(),
            timeline_value_at_last_dirty: Cell::new(0.0),
            image_callback_timer_id: Default::default(),
            has_rest_timer: Default::default(),
            is_rest_due: Default::default(),
            asleep: Default::default(),
            unseen_images: Default::default(),
            drawings: Default::default(),
            has_moving_scrolls: Default::default(),
            wake_timer_id: Default::default(),
        }
    }

    pub(crate) fn animating_images(&self) -> Arc<RwLock<AnimatingImages>> {
        self.animating_images.clone()
    }

    pub(crate) fn sets(&self) -> DocumentAnimationSet {
        self.sets.clone()
    }

    pub(crate) fn clear(&self) {
        self.sets.sets.write().clear();
        self.animating_images.write().node_to_state_map.clear();
        self.rooted_animation_nodes.borrow_mut().clear();
        self.rooted_image_nodes.borrow_mut().clear();
        self.pending_events.borrow_mut().clear();
        self.script_animations.borrow_mut().clear();
        self.script_animation_events.borrow_mut().clear();
        self.asleep.borrow_mut().clear();
        self.unseen_images.borrow_mut().clear();
        self.drawings.borrow_mut().clear();
    }

    /// local patch: something moves in this one, by `<animate>` and the like.
    pub(crate) fn add_drawing(&self, drawing: &SVGSVGElement) {
        let mut drawings = self.drawings.borrow_mut();
        if !drawings.iter().any(|known| &**known == drawing) {
            drawings.push(Dom::from_ref(drawing));
        }
    }

    fn rooted_drawings(&self) -> Vec<DomRoot<SVGSVGElement>> {
        let drawings = self.drawings.borrow();
        drawings.iter().map(|drawing| DomRoot::from_ref(&**drawing)).collect()
    }

    /// local patch: brings them to the time of the page.
    pub(crate) fn move_drawings(&self, cx: &mut JSContext) {
        for drawing in self.rooted_drawings() {
            drawing.move_on(cx, false);
        }
    }

    /// local patch: those that scripts started on the elements asked for.
    pub(crate) fn script_animations(
        &self,
        is_wanted: impl Fn(&Element) -> bool,
    ) -> Vec<DomRoot<ScriptedAnimation>> {
        self.script_animations
            .borrow()
            .iter()
            .filter(|animation| {
                animation
                    .keyframe_effect()
                    .and_then(|effect| effect.target())
                    .is_some_and(|target| is_wanted(&target))
            })
            .map(|animation| DomRoot::from_ref(&**animation))
            .collect()
    }

    /// local patch: the document's time moved on.
    pub(crate) fn update_script_animations(&self, window: &Window, cx: &mut JSContext) {
        let animations = self.script_animations(|_| true);
        if animations.is_empty() {
            return;
        }
        for animation in animations {
            if animation.is_playing() {
                animation.tick(cx);
            }
        }
        let needs_ticks = self.needs_ticks(&self.sets.sets.read());
        self.update_running_animations_presence(window, needs_ticks);
    }

    /// local patch: whether something moves that is not asleep.
    fn needs_ticks(&self, sets: &style::FxHashMap<AnimationSetKey, ElementAnimationSet>) -> bool {
        let asleep = self.asleep.borrow();
        self.has_moving_scrolls.get() || sets.iter()
            .any(|(key, set)| set.needs_animation_ticks() && !asleep.contains_key(&key.node)) ||
            self.script_animations.borrow().iter().any(|animation| {
                animation.is_playing() &&
                    script_animation_node(animation)
                        .is_none_or(|node| !asleep.contains_key(&node))
            }) ||
            self.drawings.borrow().iter().any(|drawing| {
                let soon = self.timeline_value_at_last_dirty.get() + 0.05;
                drawing.next_move().is_some_and(|next| next <= soon)
            })
    }

    /// local patch: a smooth scroll began, or is over.
    pub(crate) fn scrolls_changed(&self, window: &Window) {
        self.has_moving_scrolls.set(window.scrolling().is_moving());
        let needs_ticks = self.needs_ticks(&self.sets.sets.read());
        self.update_running_animations_presence(window, needs_ticks);
    }

    fn is_asleep(&self, node: OpaqueNode) -> bool {
        self.asleep.borrow().contains_key(&node)
    }

    /// local patch: a script changed the animations of this element.
    pub(crate) fn wake(&self, node: OpaqueNode) {
        self.asleep.borrow_mut().remove(&node);
    }

    /// local patch: puts to sleep what moves where nobody sees it, and wakes what is seen, or
    /// nearly. Returns whether something has to be brought up to date for that.
    pub(crate) fn look_who_is_seen(&self, window: &Window, now: f64) -> bool {
        if self.sets.sets.read().is_empty() &&
            self.asleep.borrow().is_empty() &&
            self.animating_images.read().is_empty() &&
            self.drawings.borrow().is_empty()
        {
            return false;
        }

        let mut reaches: FxHashMap<OpaqueNode, AnimationReach> = FxHashMap::default();
        for (key, set) in self.sets.sets.read().iter() {
            if let Some(reach) = set.reach() {
                let known = reaches.entry(key.node).or_insert(reach);
                *known = reach.max(*known);
            }
        }
        let is_near = |nodes: &DomRefCell<FxHashMap<NoTrace<OpaqueNode>, Dom<Node>>>, node| {
            window
                .layout()
                .query_is_near_view(nodes.borrow().get(&NoTrace(node))?.to_trusted_node_address())
        };

        let mut has_changed = false;
        {
            let mut asleep = self.asleep.borrow_mut();
            asleep.retain(|node, _| reaches.contains_key(node));
            for (node, reach) in reaches {
                let slept = asleep.contains_key(&node);
                let sleeps = reach != AnimationReach::Everything &&
                    is_near(&self.rooted_animation_nodes, node).map_or(slept, |is_near| !is_near);
                if sleeps {
                    asleep
                        .entry(node)
                        .or_insert(Asleep {
                            moves: false,
                            styled_at: self.timeline_value_at_last_dirty.get(),
                        })
                        .moves = reach == AnimationReach::Place;
                } else if slept {
                    asleep.remove(&node);
                    has_changed = true;
                }
            }
        }
        {
            let mut unseen_images = self.unseen_images.borrow_mut();
            let images = self.animating_images.read();
            unseen_images.retain(|node| images.node_to_state_map.contains_key(node));
            for node in images.node_to_state_map.keys() {
                match is_near(&self.rooted_image_nodes, *node) {
                    Some(false) => {
                        unseen_images.insert(*node);
                    },
                    Some(true) if unseen_images.remove(node) => {
                        window.Document().set_has_pending_animated_image_update();
                    },
                    _ => {},
                }
            }
        }

        self.drawings
            .borrow_mut()
            .retain(|drawing| drawing.has_moving_parts());
        for drawing in self.rooted_drawings() {
            let node = drawing.upcast::<Node>().to_trusted_node_address();
            has_changed |=
                drawing.set_seen(window.layout().query_is_near_view(node) == Some(true));
        }

        let needs_ticks = self.needs_ticks(&self.sets.sets.read());
        self.update_running_animations_presence(window, needs_ticks);
        self.schedule_wake(window, now);
        has_changed
    }

    /// local patch: what sleeps is looked at for its next event, and what may move into view a
    /// few times a second.
    fn schedule_wake(&self, window: &Window, now: f64) {
        with_script_thread(|script_thread| {
            if let Some(timer_id) = self.wake_timer_id.take() {
                script_thread.cancel_timer(timer_id);
            }
            // Ticks come anyway, or are not wanted.
            if self.has_running_animations.get() || window.throttled() || window.unseen() {
                return;
            }
            let Some(next) = self.next_event_of_sleepers() else {
                return;
            };
            let trusted_window = Trusted::new(window);
            let timer_id = script_thread.schedule_timer(timers::TimerEventRequest {
                callback: Box::new(move || {
                    let window = trusted_window.root();
                    let document = window.Document();
                    document.animation_manager().wake_timer_id.set(None);
                    document.add_rendering_update_reason(RenderingUpdateReason::SleepersAreDue);
                }),
                duration: Duration::from_secs_f64((next - now).clamp(1. / 60., 3600.)),
            });
            self.wake_timer_id.set(Some(timer_id));
        })
    }

    fn next_event_of_sleepers(&self) -> Option<f64> {
        let asleep = self.asleep.borrow();
        let looks = asleep
            .values()
            .filter(|asleep| asleep.moves)
            .map(|asleep| asleep.styled_at + LOOK_AGAIN);
        let script_animations = self.script_animations.borrow();
        let script_events = script_animations.iter().filter_map(|animation| {
            asleep.get(&script_animation_node(animation)?)?;
            animation.next_event()
        });
        let sets = self.sets.sets.read();
        let events = sets.iter().filter_map(|(key, set)| {
            asleep.get(&key.node)?;
            set.next_event()
        });
        let drawings = self.drawings.borrow();
        looks
            .chain(script_events)
            .chain(events)
            .chain(drawings.iter().filter_map(|drawing| drawing.next_move()))
            .filter(|time| time.is_finite())
            .reduce(f64::min)
    }

    /// Whether something moves that is not asleep.
    pub(crate) fn has_running_animations(&self) -> bool {
        self.has_running_animations.get()
    }

    /// local patch: whether something sleeps, for which no tick brings the time on.
    pub(crate) fn has_sleepers(&self) -> bool {
        !self.asleep.borrow().is_empty()
    }

    /// local patch: whether there are events that no tick would send.
    pub(crate) fn has_events_without_ticks(&self) -> bool {
        !self.has_running_animations.get() &&
            (!self.pending_events.borrow().is_empty() ||
                !self.script_animation_events.borrow().is_empty())
    }

    /// local patch: a script asks for a style, or where something is: what sleeps gets the
    /// style of now. `only_moving` leaves out what stays where it is.
    pub(crate) fn style_sleepers(
        &self,
        no_gc: &NoGC,
        window: &Window,
        now: f64,
        only_moving: bool,
    ) {
        let mut nodes = Vec::new();
        for (node, asleep) in self.asleep.safe_borrow_mut(no_gc).iter_mut() {
            if asleep.styled_at < now && (asleep.moves || !only_moving) {
                asleep.styled_at = now;
                nodes.push(*node);
            }
        }
        if nodes.is_empty() {
            return;
        }
        for animation in self.script_animations(|target| {
            nodes.contains(&target.upcast::<Node>().to_opaque())
        }) {
            self.update_script_animation(no_gc, window, &animation);
        }
        let rooted_nodes = self.rooted_animation_nodes.borrow();
        for node in nodes {
            if let Some(node) = rooted_nodes.get(&NoTrace(node)) {
                node.dirty(no_gc, NodeDamage::Style);
            }
        }
    }

    /// local patch: how a script's animation stands now, for the style system.
    pub(crate) fn update_script_animation(
        &self,
        no_gc: &NoGC,
        window: &Window,
        animation: &ScriptedAnimation,
    ) {
        let playing = animation.is_playing();
        let progress = animation.progress();
        if !playing && progress.is_none() {
            self.forget_script_animation(no_gc, animation);
            return;
        }

        let is_known = self
            .script_animations
            .borrow()
            .iter()
            .any(|known| **known == *animation);
        if !is_known {
            self.script_animations
                .safe_borrow_mut(no_gc)
                .push(Dom::from_ref(animation));
        }
        // local patch
        let is_asleep =
            script_animation_node(animation).is_some_and(|node| self.is_asleep(node));
        if playing && !is_asleep {
            self.update_running_animations_presence(window, true);
        }

        let Some(effect) = animation.keyframe_effect() else {
            return;
        };
        let (Some(target), Some(key)) = (effect.target(), effect.animation_set_key()) else {
            return;
        };
        let node = target.upcast::<Node>();
        node.set_flag(NodeFlags::HAS_EVER_ANIMATED, true);
        self.rooted_animation_nodes
            .safe_borrow_mut(no_gc)
            .entry(NoTrace(key.node))
            .or_insert_with(|| Dom::from_ref(node));

        let id = animation.key();
        {
            let mut sets = self.sets.sets.write();
            let list = &mut sets.entry(key).or_default().script_animations;
            let index = match list.iter().position(|known| known.id == id) {
                Some(index) => index,
                None => {
                    list.push(effect.to_script_animation(id));
                    list.len() - 1
                },
            };
            let known = &mut list[index];
            known.playing = playing;
            if known.progress == progress {
                return;
            }
            known.progress = progress;
        }
        if !is_asleep {
            node.dirty(no_gc, NodeDamage::Style);
        }
    }

    /// local patch: a script's animation that neither moves nor has an effect any more.
    pub(crate) fn forget_script_animation(&self, no_gc: &NoGC, animation: &ScriptedAnimation) {
        self.script_animations
            .safe_borrow_mut(no_gc)
            .retain(|known| **known != *animation);
        let Some(effect) = animation.keyframe_effect() else {
            return;
        };
        let (Some(target), Some(key)) = (effect.target(), effect.animation_set_key()) else {
            return;
        };
        let mut sets = self.sets.sets.write();
        let Some(set) = sets.get_mut(&key) else {
            return;
        };
        let count = set.script_animations.len();
        set.script_animations
            .retain(|known| known.id != animation.key());
        if set.script_animations.len() == count {
            return;
        }
        if set.is_empty() {
            sets.remove(&key);
        }
        drop(sets);
        target.upcast::<Node>().dirty(no_gc, NodeDamage::Style);
    }

    /// local patch
    pub(crate) fn queue_script_animation_event(&self, animation: &ScriptedAnimation, name: Atom) {
        self.script_animation_events
            .borrow_mut()
            .push((Trusted::new(animation), name));
    }

    // Mark all animations dirty, if they haven't been marked dirty since the
    // specified `current_timeline_value`. Returns true if animations were marked
    // dirty or false otherwise.
    pub(crate) fn mark_animating_nodes_as_dirty(
        &self,
        no_gc: &NoGC,
        current_timeline_value: f64,
    ) -> bool {
        if current_timeline_value <= self.timeline_value_at_last_dirty.get() {
            return false;
        }
        self.timeline_value_at_last_dirty
            .set(current_timeline_value);

        let sets = self.sets.sets.read();
        let rooted_nodes = self.rooted_animation_nodes.borrow();
        let mut asleep = self.asleep.borrow_mut();
        for (key, node) in sets
            .keys()
            .filter_map(|key| Some((key, rooted_nodes.get(&NoTrace(key.node))?)))
        {
            // local patch
            if let Some(asleep) = asleep.get_mut(&key.node) {
                if !asleep.moves || current_timeline_value - asleep.styled_at < LOOK_AGAIN {
                    continue;
                }
                asleep.styled_at = current_timeline_value;
            }
            node.dirty(no_gc, NodeDamage::Style);
        }

        true
    }

    pub(crate) fn update_for_new_timeline_value(&self, window: &Window, now: f64) {
        let pipeline_id = window.pipeline_id();
        let mut sets = self.sets.sets.write();

        for (key, set) in sets.iter_mut() {
            self.start_pending_animations(key, set, now, pipeline_id);

            // When necessary, iterate our running animations to the next iteration.
            if now > self.timeline_value_at_last_dirty.get() {
                for animation in set.animations.iter_mut() {
                    if animation.iterate_if_necessary(now) {
                        self.add_animation_event(
                            key,
                            animation,
                            TransitionOrAnimationEventType::AnimationIteration,
                            now,
                            pipeline_id,
                        );
                    }
                }
            }

            self.finish_running_animations(key, set, now, pipeline_id);
        }

        self.unroot_unused_nodes(&sets);
    }

    /// Cancel animations for the given node, if any exist.
    pub(crate) fn cancel_animations_for_node(&self, node: &Node) {
        if !node.get_flag(NodeFlags::HAS_EVER_ANIMATED) {
            return;
        }

        let opaque_node = node.to_opaque();
        let animation_keys = [
            AnimationSetKey::new_for_non_pseudo(opaque_node),
            AnimationSetKey::new_for_pseudo(opaque_node, PseudoElement::Before),
            AnimationSetKey::new_for_pseudo(opaque_node, PseudoElement::After),
        ];

        let mut animations = self.sets.sets.write();
        for key in animation_keys {
            if let Some(set) = animations.get_mut(&key) {
                set.cancel_all_animations();
            }
        }

        self.animating_images().write().remove(opaque_node);
        self.rooted_image_nodes
            .borrow_mut()
            .remove(&NoTrace(opaque_node));
    }

    /// This does five things:
    ///  - Cancel animations for any nodes that are no longer being rendered or delegating rendering.
    ///  - Process any new animations that were discovered after reflow.
    ///  - Collect pending events for any animations that changed state.
    ///  - Root any nodes with newly animating images
    ///  - Schedule an image update for newly animating images
    pub(crate) fn do_post_reflow_update(&self, window: &Window, now: f64) {
        let mut sets = self.sets.sets.write();
        {
            let rooted_nodes = self.rooted_animation_nodes.borrow();
            for (key, set) in sets.iter_mut() {
                if rooted_nodes.get(&NoTrace(key.node)).is_some_and(|node| {
                    !node.is_being_rendered_or_delegates_rendering(key.pseudo_element)
                }) {
                    set.cancel_all_animations();
                }
            }
        }

        let pipeline_id = window.pipeline_id();
        self.root_newly_animating_dom_nodes(&sets);

        for (key, set) in sets.iter_mut() {
            self.handle_canceled_animations(key, set, now, pipeline_id);
            self.handle_new_animations(key, set, now, pipeline_id);
        }

        // Remove empty states from our collection of states in order to free
        // up space as soon as we are no longer tracking any animations for
        // a node.
        sets.retain(|_, state| !state.is_empty());
        let have_running_animations = self.needs_ticks(&sets);

        self.update_running_animations_presence(window, have_running_animations);

        // Cancel animations for any images that are no longer rendering.
        self.rooted_image_nodes
            .borrow_mut()
            .retain(|opaque_node, node| {
                if node.is_being_rendered(None) {
                    return true;
                }
                self.animating_images.write().remove(opaque_node.0);
                false
            });

        if self.animating_images().write().clear_dirty() {
            self.root_nodes_with_newly_animating_images();
            self.maybe_schedule_image_animation_update(window, now);
        }
    }

    pub(crate) fn update_active_image_animation_frames(&self, window: &Window, now: f64) {
        if self.animating_images.read().is_empty() {
            return;
        }

        // local patch: those that nobody sees wait.
        let nothing_is_seen = window.throttled() || window.unseen();
        let unseen_images = self.unseen_images.borrow();
        let updates = self
            .animating_images
            .write()
            .node_to_state_map
            .iter_mut()
            .filter(|(node, _)| !nothing_is_seen && !unseen_images.contains(*node))
            .filter_map(|(_, state)| {
                if !state.update_frame_for_animation_timeline_value(now) {
                    return None;
                }

                let image = &state.image;
                let frame = image
                    .frame_data(state.active_frame)
                    .expect("No frame found")
                    .clone();
                if let Some(mut descriptor) =
                    image.webrender_image_descriptor_and_offset_for_frame()
                {
                    descriptor.offset = frame.byte_range.start as i32;
                    Some(ImageUpdate::UpdateImageForAnimation(
                        image.id.unwrap(),
                        descriptor,
                    ))
                } else {
                    error!("Doing normal image update which will be slow!");
                    None
                }
            })
            .collect();
        drop(unseen_images);
        window
            .paint_api()
            .update_images(window.webview_id().into(), updates);

        self.maybe_schedule_image_animation_update(window, now);
    }

    fn root_nodes_with_newly_animating_images(&self) {
        let mut rooted_nodes = self.rooted_image_nodes.borrow_mut();
        for opaque_node in self.animating_images.read().node_to_state_map.keys() {
            root_node_and_mark_as_having_animated(&mut rooted_nodes, *opaque_node);
        }
    }

    fn maybe_schedule_image_animation_update(&self, window: &Window, now: f64) {
        with_script_thread(|script_thread| {
            if let Some(current_timer_id) = self.image_callback_timer_id.take() {
                self.image_callback_timer_id.set(None);
                script_thread.cancel_timer(current_timer_id);
            }

            // local patch
            if window.throttled() || window.unseen() {
                return;
            }

            if let Some(duration) = self.duration_to_next_image_animation_frame(now) {
                let trusted_window = Trusted::new(window);
                let timer_id = script_thread.schedule_timer(timers::TimerEventRequest {
                    callback: Box::new(move || {
                        let window = trusted_window.root();
                        window.Document().set_has_pending_animated_image_update();
                    }),
                    duration,
                });
                self.image_callback_timer_id.set(Some(timer_id));
            }
        })
    }

    /// local patch: something moves without the page being painted anew: once
    /// it stops it is painted where it is.
    pub(crate) fn schedule_rest(&self, window: &Window) {
        if self.has_rest_timer.replace(true) {
            return;
        }
        let trusted_window = Trusted::new(window);
        with_script_thread(|script_thread| {
            script_thread.schedule_timer(timers::TimerEventRequest {
                callback: Box::new(move || {
                    let window = trusted_window.root();
                    let document = window.Document();
                    document.animation_manager().has_rest_timer.set(false);
                    document.animation_manager().is_rest_due.set(true);
                }),
                duration: Duration::from_millis(300),
            });
        })
    }

    pub(crate) fn is_rest_due(&self) -> bool {
        self.is_rest_due.get()
    }

    pub(crate) fn settle_if_due(&self, window: &Window) {
        if self.is_rest_due.take() {
            window.layout().settle_moving_parts();
        }
    }

    fn duration_to_next_image_animation_frame(&self, now: f64) -> Option<Duration> {
        self.animating_images
            .read()
            .node_to_state_map
            .iter()
            .filter(|(node, _)| !self.unseen_images.borrow().contains(*node))
            .filter_map(|(_, state)| state.duration_to_next_frame(now))
            .min()
    }

    fn update_running_animations_presence(&self, window: &Window, new_value: bool) {
        let had_running_animations = self.has_running_animations.get();
        if new_value == had_running_animations {
            return;
        }

        self.has_running_animations.set(new_value);
        self.handle_animation_presence_or_pending_events_change(window);
    }

    fn handle_animation_presence_or_pending_events_change(&self, window: &Window) {
        let has_running_animations = self.has_running_animations.get();
        let has_pending_events = !self.pending_events.borrow().is_empty() ||
            !self.script_animation_events.borrow().is_empty();

        // Do not send the AnimationCallbacksAbsent state until all pending
        // animation events are delivered.
        let state = match has_running_animations || has_pending_events {
            true => AnimationsPresentState::AnimationsPresent,
            false => AnimationsPresentState::NoAnimationsPresent,
        };
        window.send_to_constellation(ScriptToConstellationMessage::ChangeRunningAnimationsState(
            state,
        ));
    }

    pub(crate) fn running_animation_count(&self) -> usize {
        self.sets
            .sets
            .read()
            .values()
            .map(|state| state.running_animation_and_transition_count())
            .sum()
    }

    /// Walk through the list of pending animations and start all of the ones that
    /// have left the delay phase.
    fn start_pending_animations(
        &self,
        key: &AnimationSetKey,
        set: &mut ElementAnimationSet,
        now: f64,
        pipeline_id: PipelineId,
    ) {
        for animation in set.animations.iter_mut() {
            if animation.state == AnimationState::Pending && animation.started_at <= now {
                animation.state = AnimationState::Running;
                self.add_animation_event(
                    key,
                    animation,
                    TransitionOrAnimationEventType::AnimationStart,
                    now,
                    pipeline_id,
                );
            }
        }

        for transition in set.transitions.iter_mut() {
            if transition.state == AnimationState::Pending && transition.start_time <= now {
                transition.state = AnimationState::Running;
                self.add_transition_event(
                    key,
                    transition,
                    TransitionOrAnimationEventType::TransitionStart,
                    now,
                    pipeline_id,
                );
            }
        }
    }

    /// Walk through the list of running animations and remove all of the ones that
    /// have ended.
    fn finish_running_animations(
        &self,
        key: &AnimationSetKey,
        set: &mut ElementAnimationSet,
        now: f64,
        pipeline_id: PipelineId,
    ) {
        for animation in set.animations.iter_mut() {
            if animation.state == AnimationState::Running && animation.has_ended(now) {
                animation.state = AnimationState::Finished;
                self.add_animation_event(
                    key,
                    animation,
                    TransitionOrAnimationEventType::AnimationEnd,
                    now,
                    pipeline_id,
                );
            }
        }

        for transition in set.transitions.iter_mut() {
            if transition.state == AnimationState::Running && transition.has_ended(now) {
                transition.state = AnimationState::Finished;
                self.add_transition_event(
                    key,
                    transition,
                    TransitionOrAnimationEventType::TransitionEnd,
                    now,
                    pipeline_id,
                );
            }
        }
    }

    /// Send events for canceled animations. Currently this only handles canceled
    /// transitions, but eventually this should handle canceled CSS animations as
    /// well.
    fn handle_canceled_animations(
        &self,
        key: &AnimationSetKey,
        set: &mut ElementAnimationSet,
        now: f64,
        pipeline_id: PipelineId,
    ) {
        for transition in &set.transitions {
            if transition.state == AnimationState::Canceled {
                self.add_transition_event(
                    key,
                    transition,
                    TransitionOrAnimationEventType::TransitionCancel,
                    now,
                    pipeline_id,
                );
            }
        }

        for animation in &set.animations {
            if animation.state == AnimationState::Canceled {
                self.add_animation_event(
                    key,
                    animation,
                    TransitionOrAnimationEventType::AnimationCancel,
                    now,
                    pipeline_id,
                );
            }
        }

        set.clear_canceled_animations();
    }

    fn handle_new_animations(
        &self,
        key: &AnimationSetKey,
        set: &mut ElementAnimationSet,
        now: f64,
        pipeline_id: PipelineId,
    ) {
        for animation in set.animations.iter_mut() {
            animation.is_new = false;
        }

        for transition in set.transitions.iter_mut() {
            if transition.is_new {
                self.add_transition_event(
                    key,
                    transition,
                    TransitionOrAnimationEventType::TransitionRun,
                    now,
                    pipeline_id,
                );
                transition.is_new = false;
            }
        }
    }

    /// Ensure that all nodes with new animations are rooted. This should be called
    /// immediately after a restyle, to ensure that these addresses are still valid.
    fn root_newly_animating_dom_nodes(
        &self,
        sets: &style::FxHashMap<AnimationSetKey, ElementAnimationSet>,
    ) {
        let mut rooted_nodes = self.rooted_animation_nodes.borrow_mut();
        for (key, set) in sets.iter() {
            let opaque_node = key.node;
            if rooted_nodes.contains_key(&NoTrace(opaque_node)) {
                continue;
            }

            if set.animations.iter().any(|animation| animation.is_new) ||
                set.transitions.iter().any(|transition| transition.is_new)
            {
                root_node_and_mark_as_having_animated(&mut rooted_nodes, opaque_node);
            }
        }
    }

    // Unroot any nodes that we have rooted but are no longer tracking animations for.
    fn unroot_unused_nodes(&self, sets: &style::FxHashMap<AnimationSetKey, ElementAnimationSet>) {
        let pending_events = self.pending_events.borrow();
        let nodes: style::FxHashSet<OpaqueNode> = sets.keys().map(|key| key.node).collect();
        let pending_nodes: style::FxHashSet<OpaqueNode> =
            pending_events.iter().map(|event| event.node).collect();
        self.rooted_animation_nodes
            .borrow_mut()
            .retain(|node, _| nodes.contains(&node.0) || pending_nodes.contains(&node.0));
    }

    fn add_transition_event(
        &self,
        key: &AnimationSetKey,
        transition: &Transition,
        event_type: TransitionOrAnimationEventType,
        now: f64,
        pipeline_id: PipelineId,
    ) {
        // Calculate the `elapsed-time` property of the event and take the absolute
        // value to prevent -0 values.
        let elapsed_time = match event_type {
            TransitionOrAnimationEventType::TransitionRun |
            TransitionOrAnimationEventType::TransitionStart => transition
                .property_animation
                .duration
                .min((-transition.delay).max(0.)),
            TransitionOrAnimationEventType::TransitionEnd => transition.property_animation.duration,
            TransitionOrAnimationEventType::TransitionCancel => {
                (now - transition.start_time).max(0.)
            },
            _ => unreachable!(),
        }
        .abs();

        self.pending_events
            .borrow_mut()
            .push(TransitionOrAnimationEvent {
                pipeline_id,
                event_type,
                node: key.node,
                pseudo_element: key.pseudo_element,
                property_or_animation_name: transition
                    .property_animation
                    .property_id()
                    .name()
                    .into(),
                elapsed_time,
            });
    }

    fn add_animation_event(
        &self,
        key: &AnimationSetKey,
        animation: &Animation,
        event_type: TransitionOrAnimationEventType,
        now: f64,
        pipeline_id: PipelineId,
    ) {
        let iteration_index = match animation.iteration_state {
            KeyframesIterationState::Finite(current, _) |
            KeyframesIterationState::Infinite(current) => current,
        };

        let active_duration = match animation.iteration_state {
            KeyframesIterationState::Finite(_, max) => max * animation.duration,
            KeyframesIterationState::Infinite(_) => f64::MAX,
        };

        // Calculate the `elapsed-time` property of the event and take the absolute
        // value to prevent -0 values.
        let elapsed_time = match event_type {
            TransitionOrAnimationEventType::AnimationStart => {
                (-animation.delay).max(0.).min(active_duration)
            },
            TransitionOrAnimationEventType::AnimationIteration => {
                iteration_index * animation.duration
            },
            TransitionOrAnimationEventType::AnimationEnd => {
                (iteration_index * animation.duration) + animation.current_iteration_duration()
            },
            TransitionOrAnimationEventType::AnimationCancel => {
                (iteration_index * animation.duration) + (now - animation.started_at).max(0.)
            },
            _ => unreachable!(),
        }
        .abs();

        self.pending_events
            .borrow_mut()
            .push(TransitionOrAnimationEvent {
                pipeline_id,
                event_type,
                node: key.node,
                pseudo_element: key.pseudo_element,
                property_or_animation_name: animation.name.clone(),
                elapsed_time,
            });
    }

    /// An implementation of the final steps of
    /// <https://drafts.csswg.org/web-animations-1/#update-animations-and-send-events>.
    pub(crate) fn send_pending_events(&self, window: &Window, cx: &mut js::context::JSContext) {
        // > 4. Let events to dispatch be a copy of doc’s pending animation event queue.
        // > 5. Clear doc’s pending animation event queue.
        //
        // Take all of the events here, in case sending one of these events
        // triggers adding new events by forcing a layout.
        let script_events =
            std::mem::take(&mut *self.script_animation_events.safe_borrow_mut(cx.no_gc()));
        for (animation, name) in script_events {
            animation
                .root()
                .upcast::<EventTarget>()
                .fire_event(cx, name);
        }

        let events = std::mem::take(&mut *self.pending_events.safe_borrow_mut(cx.no_gc()));
        if events.is_empty() {
            return;
        }

        // > 6. Perform a stable sort of the animation events in events to dispatch as follows:
        // >    1. Sort the events by their scheduled event time such that events that were
        // >       scheduled to occur earlier sort before events scheduled to occur later, and
        // >       events whose scheduled event time is unresolved sort before events with a
        // >       resolved scheduled event time.
        // >    2. Within events with equal scheduled event times, sort by their composite
        // >       order.
        //
        // TODO: Sorting of animation events isn't done yet.

        // 7. Dispatch each of the events in events to dispatch at their corresponding
        // target using the order established in the previous step.
        for event in events.into_iter() {
            // We root the node here to ensure that sending this event doesn't
            // unroot it as a side-effect.
            let node = match self
                .rooted_animation_nodes
                .borrow()
                .get(&NoTrace(event.node))
            {
                Some(node) => DomRoot::from_ref(&**node),
                None => {
                    warn!("Tried to send an event for an unrooted node");
                    continue;
                },
            };

            let event_atom = match event.event_type {
                TransitionOrAnimationEventType::AnimationEnd => atom!("animationend"),
                TransitionOrAnimationEventType::AnimationStart => atom!("animationstart"),
                TransitionOrAnimationEventType::AnimationCancel => atom!("animationcancel"),
                TransitionOrAnimationEventType::AnimationIteration => atom!("animationiteration"),
                TransitionOrAnimationEventType::TransitionCancel => atom!("transitioncancel"),
                TransitionOrAnimationEventType::TransitionEnd => atom!("transitionend"),
                TransitionOrAnimationEventType::TransitionRun => atom!("transitionrun"),
                TransitionOrAnimationEventType::TransitionStart => atom!("transitionstart"),
            };
            let parent = EventInit {
                bubbles: true,
                cancelable: false,
                composed: false,
            };

            let property_or_animation_name =
                TracedDOMString::from(event.property_or_animation_name).root();
            let pseudo_element = event
                .pseudo_element
                .map_or_else(DOMString::new, |pseudo_element| {
                    DOMString::from(pseudo_element.to_css_string())
                });
            let elapsed_time = Finite::new(event.elapsed_time as f32).unwrap();
            let window = node.owner_window();

            if event.event_type.is_transition_event() {
                let event_init = TransitionEventInit {
                    parent,
                    propertyName: property_or_animation_name,
                    elapsedTime: elapsed_time,
                    pseudoElement: pseudo_element,
                };
                TransitionEvent::new(cx, &window, event_atom, &event_init)
                    .upcast::<Event>()
                    .fire(cx, node.upcast());
            } else {
                let event_init = AnimationEventInit {
                    parent,
                    animationName: property_or_animation_name,
                    elapsedTime: elapsed_time,
                    pseudoElement: pseudo_element,
                };
                AnimationEvent::new(cx, &window, event_atom, &event_init)
                    .upcast::<Event>()
                    .fire(cx, node.upcast());
            }
        }

        if self.pending_events.borrow().is_empty() {
            self.handle_animation_presence_or_pending_events_change(window);
        }
    }
}

/// The type of transition event to trigger. These are defined by
/// CSS Transitions § 6.1 and CSS Animations § 4.2
#[derive(Clone, Debug, Deserialize, JSTraceable, MallocSizeOf, Serialize)]
pub(crate) enum TransitionOrAnimationEventType {
    /// "The transitionrun event occurs when a transition is created (i.e., when it
    /// is added to the set of running transitions)."
    TransitionRun,
    /// "The transitionstart event occurs when a transition’s delay phase ends."
    TransitionStart,
    /// "The transitionend event occurs at the completion of the transition. In the
    /// case where a transition is removed before completion, such as if the
    /// transition-property is removed, then the event will not fire."
    TransitionEnd,
    /// "The transitioncancel event occurs when a transition is canceled."
    TransitionCancel,
    /// "The animationstart event occurs at the start of the animation. If there is
    /// an animation-delay then this event will fire once the delay period has expired."
    AnimationStart,
    /// "The animationiteration event occurs at the end of each iteration of an
    /// animation, except when an animationend event would fire at the same time."
    AnimationIteration,
    /// "The animationend event occurs when the animation finishes"
    AnimationEnd,
    /// "The animationcancel event occurs when the animation stops running in a way
    /// that does not fire an animationend event..."
    AnimationCancel,
}

impl TransitionOrAnimationEventType {
    /// Whether or not this event is a transition-related event.
    pub(crate) fn is_transition_event(&self) -> bool {
        match *self {
            Self::TransitionRun |
            Self::TransitionEnd |
            Self::TransitionCancel |
            Self::TransitionStart => true,
            Self::AnimationEnd |
            Self::AnimationIteration |
            Self::AnimationStart |
            Self::AnimationCancel => false,
        }
    }
}

#[derive(Deserialize, JSTraceable, MallocSizeOf, Serialize)]
/// A transition or animation event.
pub(crate) struct TransitionOrAnimationEvent {
    /// The pipeline id of the layout task that sent this message.
    #[no_trace]
    pub(crate) pipeline_id: PipelineId,
    /// The type of transition event this should trigger.
    pub(crate) event_type: TransitionOrAnimationEventType,
    /// The address of the node which owns this transition.
    #[no_trace]
    pub(crate) node: OpaqueNode,
    /// The pseudo element for this transition or animation, if applicable.
    #[no_trace]
    pub(crate) pseudo_element: Option<PseudoElement>,
    /// The name of the property that is transitioning (in the case of a transition)
    /// or the name of the animation (in the case of an animation).
    #[no_trace]
    pub(crate) property_or_animation_name: Atom,
    /// The elapsed time property to send with this transition event.
    pub(crate) elapsed_time: f64,
}

/// local patch: the element that an animation of a script moves.
fn script_animation_node(animation: &ScriptedAnimation) -> Option<OpaqueNode> {
    let target = animation.keyframe_effect()?.target()?;
    Some(target.upcast::<Node>().to_opaque())
}

/// Inserts [opaque_node] into [rooted_nodes], if it isn't already present. This should be
/// called immediately after a restyle, to ensure that these addresses are still valid.
fn root_node_and_mark_as_having_animated(
    rooted_nodes: &mut FxHashMap<NoTrace<OpaqueNode>, Dom<Node>>,
    opaque_node: OpaqueNode,
) {
    #[expect(unsafe_code)]
    rooted_nodes.entry(NoTrace(opaque_node)).or_insert_with(|| {
        // SAFETY: This should be safe as this method is run directly after layout,
        // which should not remove any nodes.
        let address = UntrustedNodeAddress(opaque_node.0 as *const c_void);
        let node = unsafe { DomRoot::from_ref(&*from_untrusted_node_address(address)) };
        node.set_flag(NodeFlags::HAS_EVER_ANIMATED, true);
        node.as_traced()
    });
}

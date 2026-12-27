/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: the scrolls of a page that take their time.
//!
//! - `scroll-behavior: smooth`, and the `behavior` that scripts give.
//! - `scroll-snap-type`: where a scroll comes to rest, one of a script or one of the person.
//! - `scrollend`: a scroll of the person is over when nothing moves for [`REST`].

use std::cell::Cell;
use std::time::{Duration, Instant};

use euclid::{Point2D, SideOffsets2D, Vector2D};
use js::context::JSContext;
use layout_api::{ScrollContainerQueryFlags, WritingModeExt};
use script_bindings::cell::DomRefCell;
use script_bindings::codegen::GenericBindings::WindowBinding::{ScrollBehavior, WindowMethods};
use style::properties::ComputedValues;
use style::values::computed::ScrollBehavior as ComputedScrollBehavior;
use style::values::specified::box_::{
    ScrollSnapAlignKeyword, ScrollSnapAxis, ScrollSnapStop, ScrollSnapStrictness,
};
use style_traits::CSSPixel;
use webrender_api::ExternalScrollId;
use webrender_api::units::LayoutVector2D;

use crate::dom::bindings::codegen::Bindings::DocumentBinding::DocumentMethods;
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::refcounted::Trusted;
use crate::dom::bindings::root::{Dom, DomRoot};
use crate::dom::document::{Document, RenderingUpdateReason};
use crate::dom::element::Element;
use crate::dom::iterators::ShadowIncluding;
use crate::dom::node::Node;
use crate::dom::window::Window;
use crate::dom::window::scrolling_box::ScrollingBoxSource;
use crate::event_loop::script_thread::with_script_thread;

/// How long nothing moves before a scroll of the person is over.
const REST: Duration = Duration::from_millis(150);

/// How far, in parts of the box, a place to rest at draws a scroll that does not have to stop at
/// one: as in Firefox.
const NEAR: f32 = 0.3;

/// A scroll on its way.
#[derive(JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
struct Moving {
    #[no_trace]
    id: ExternalScrollId,
    /// `None` for the viewport.
    element: Option<Dom<Element>>,
    #[no_trace]
    from: LayoutVector2D,
    #[no_trace]
    to: LayoutVector2D,
    #[ignore_malloc_size_of = "a time"]
    began: Instant,
    takes: Duration,
}

/// A box that the person is scrolling.
#[derive(JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
struct ByPerson {
    #[no_trace]
    id: ExternalScrollId,
    element: Option<Dom<Element>>,
    /// Where it was before.
    #[no_trace]
    from: LayoutVector2D,
    #[ignore_malloc_size_of = "a time"]
    last: Instant,
}

#[derive(Default, JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
pub(crate) struct Scrolling {
    moving: DomRefCell<Vec<Moving>>,
    by_person: DomRefCell<Vec<ByPerson>>,
    /// Whether a timer will ask to look if these are over.
    has_timer: Cell<bool>,
}

impl Scrolling {
    pub(crate) fn is_moving(&self) -> bool {
        !self.moving.borrow().is_empty()
    }

    /// Whether the scroll of this box, or of the viewport, is not over yet.
    pub(crate) fn is_under_way(&self, element: Option<&Element>) -> bool {
        self.moving
            .borrow()
            .iter()
            .any(|moving| moving.element.as_deref() == element) ||
            self.by_person
                .borrow()
                .iter()
                .any(|scroll| scroll.element.as_deref() == element)
    }
}

/// How far on a smooth scroll is, from 0 to 1, when this much of its time is over.
fn eased(part: f32) -> f32 {
    let left = 1. - part.clamp(0., 1.);
    1. - left * left * left
}

/// A place where one axis may rest.
struct Place {
    at: f32,
    /// The area it is of, along the axis.
    start: f32,
    end: f32,
    /// `scroll-snap-stop: always`.
    always: bool,
}

/// Where one axis comes to rest, that a scroll takes from `from` to `to`.
fn rest(places: &[Place], from: f32, to: f32, room: f32, must: bool, by_person: bool) -> f32 {
    // An area bigger than the box is read at will.
    if places.iter().any(|place| {
        place.end - place.start > room && place.start <= to && to + room <= place.end
    }) {
        return to;
    }
    let nearest = |among: &dyn Fn(&&Place) -> bool| {
        places
            .iter()
            .filter(|place| among(place))
            .map(|place| place.at)
            .min_by(|a, b| (a - to).abs().total_cmp(&(b - to).abs()))
    };
    let Some(mut at) = nearest(&|_| true) else {
        return to;
    };
    let way = (to - from).signum();
    // A notch of the wheel is less than half a picture, and goes to the next one all the same.
    if by_person && (to - from).abs() >= 1. && (at - from) * way < 1. {
        at = nearest(&|place| (place.at - from) * way >= 1.).unwrap_or(at);
    }
    if let Some(stop) = places
        .iter()
        .filter(|place| place.always && (place.at - from) * way >= 1. && (at - place.at) * way > 0.)
        .map(|place| place.at)
        .min_by(|a, b| (a - from).abs().total_cmp(&(b - from).abs()))
    {
        at = stop;
    }
    if must || (at - to).abs() <= NEAR * room { at } else { to }
}

impl Window {
    fn scroller_style(&self, element: Option<&Element>) -> Option<servo_arc::Arc<ComputedValues>> {
        match element {
            Some(element) => element.style_without_reflow(),
            None => self.Document().GetDocumentElement()?.style_without_reflow(),
        }
    }

    pub(crate) fn scrolls_smoothly(&self, element: Option<&Element>, asked: ScrollBehavior) -> bool {
        match asked {
            ScrollBehavior::Smooth => true,
            ScrollBehavior::Instant => false,
            ScrollBehavior::Auto => self.scroller_style(element).is_some_and(|style| {
                style.slow_clone_scroll_behavior() == ComputedScrollBehavior::Smooth
            }),
        }
    }

    /// Whether the box has places where a scroll comes to rest.
    pub(crate) fn snaps(&self, element: Option<&Element>) -> bool {
        self.scroller_style(element).is_some_and(|style| {
            style.slow_clone_scroll_snap_type().strictness != ScrollSnapStrictness::None
        })
    }

    /// The person scrolls the box there with a key.
    pub(crate) fn scroll_by_key(&self, cx: &mut JSContext, element: &Element, to: LayoutVector2D) {
        let mut to = to;
        if self.snaps(Some(element)) {
            let from = self.scroll_offset_query(cx, element.upcast());
            to = self.resting_place(cx, Some(element), from, to, true);
        }
        self.scroll_an_element(cx, element, to.x, to.y, ScrollBehavior::Auto);
    }

    /// Where a scroll of the box from `from` to `to` comes to rest: within what there is to
    /// scroll, and at one of the places that `scroll-snap-type` asks for.
    pub(crate) fn resting_place(
        &self,
        cx: &mut JSContext,
        element: Option<&Element>,
        from: LayoutVector2D,
        to: LayoutVector2D,
        by_person: bool,
    ) -> LayoutVector2D {
        let area = self
            .scrolling_area_query(cx, element.map(|element| element.upcast()))
            .to_f32();
        let room = match element {
            Some(element) => element.client_rect(cx).size.to_f32(),
            None => self.viewport_details().size,
        };
        let least = LayoutVector2D::new(area.min_x().min(0.), area.min_y().min(0.));
        let most = LayoutVector2D::new(
            (area.max_x() - room.width).max(0.),
            (area.max_y() - room.height).max(0.),
        );
        let within = |to: LayoutVector2D| {
            LayoutVector2D::new(to.x.clamp(least.x, most.x), to.y.clamp(least.y, most.y))
        };
        let to = within(to);

        let Some(style) = self.scroller_style(element) else {
            return to;
        };
        let snap = style.slow_clone_scroll_snap_type();
        if snap.strictness == ScrollSnapStrictness::None {
            return to;
        }
        let writing_mode = style.writing_mode;
        let is_horizontal = writing_mode.is_horizontal();
        let (snaps_x, snaps_y) = match snap.axis {
            ScrollSnapAxis::X => (true, false),
            ScrollSnapAxis::Y => (false, true),
            ScrollSnapAxis::Both => (true, true),
            ScrollSnapAxis::Block => (!is_horizontal, is_horizontal),
            ScrollSnapAxis::Inline => (is_horizontal, !is_horizontal),
        };

        let document = self.Document();
        let root = match element {
            Some(element) => DomRoot::from_ref(element.upcast::<Node>()),
            None => DomRoot::from_ref(document.upcast::<Node>()),
        };
        let wanted: Vec<_> = root
            .traverse_preorder(ShadowIncluding::Yes)
            .skip(1)
            .filter_map(DomRoot::downcast::<Element>)
            .filter_map(|wanted| {
                let style = wanted.style_without_reflow()?;
                let align = style.slow_clone_scroll_snap_align();
                let is_any = align.block != ScrollSnapAlignKeyword::None ||
                    align.inline != ScrollSnapAlignKeyword::None;
                is_any.then_some((wanted, style, align))
            })
            .collect();
        if wanted.is_empty() {
            return to;
        }

        // The places are where the content is when nothing is scrolled.
        let now = match element {
            Some(element) => self.scroll_offset_query(cx, element.upcast()),
            None => self.scroll_offset(cx),
        };
        let corner = match element {
            Some(element) => element
                .upcast::<Node>()
                .padding_box(cx)
                .unwrap_or_default()
                .origin
                .map(|value| value.to_f32_px()),
            None => Point2D::zero(),
        };
        let padding = super::scrolling_box::scroll_padding(&style, room.cast_unit());
        let room = euclid::Size2D::<f32, CSSPixel>::new(
            (room.width - padding.horizontal()).max(0.),
            (room.height - padding.vertical()).max(0.),
        );

        let (mut places_x, mut places_y) = (Vec::new(), Vec::new());
        for (wanted, style, align) in wanted {
            let is_of_this_box = wanted
                .scrolling_box(cx, ScrollContainerQueryFlags::empty())
                .is_some_and(|scroller| match scroller.target() {
                    ScrollingBoxSource::Element(scroller) => element == Some(scroller),
                    ScrollingBoxSource::Viewport(_) => element.is_none(),
                });
            if !is_of_this_box {
                continue;
            }
            let Some(rect) = wanted.upcast::<Node>().border_box(cx) else {
                continue;
            };
            let rect = rect.outer_rect(SideOffsets2D::new(
                style.slow_clone_scroll_margin_top().into(),
                style.slow_clone_scroll_margin_right().into(),
                style.slow_clone_scroll_margin_bottom().into(),
                style.slow_clone_scroll_margin_left().into(),
            ));
            let corner_of_it = rect.origin.map(|value| value.to_f32_px());
            let size = euclid::Size2D::<f32, CSSPixel>::new(
                rect.size.width.to_f32_px(),
                rect.size.height.to_f32_px(),
            );
            let always = style.slow_clone_scroll_snap_stop() == ScrollSnapStop::Always;
            let start = corner_of_it - corner + now.cast_unit() -
                Vector2D::new(padding.left, padding.top);
            let (align_x, align_y) = if is_horizontal {
                (align.inline, align.block)
            } else {
                (align.block, align.inline)
            };
            let (flipped_x, flipped_y) = if is_horizontal {
                (writing_mode.is_inline_flipped(), writing_mode.is_block_flipped())
            } else {
                (writing_mode.is_block_flipped(), writing_mode.is_inline_flipped())
            };
            let place = |align, is_flipped, start: f32, size: f32, room: f32, least: f32, most: f32| {
                let to_the_end = start + size - room;
                let at = match (align, is_flipped) {
                    (ScrollSnapAlignKeyword::None, _) => return None,
                    (ScrollSnapAlignKeyword::Start, false) | (ScrollSnapAlignKeyword::End, true) => start,
                    (ScrollSnapAlignKeyword::End, false) | (ScrollSnapAlignKeyword::Start, true) => to_the_end,
                    (ScrollSnapAlignKeyword::Center, _) => (start + to_the_end) / 2.,
                };
                Some(Place { at: at.clamp(least, most), start, end: start + size, always })
            };
            if snaps_x {
                places_x.extend(place(
                    align_x, flipped_x, start.x, size.width, room.width, least.x, most.x,
                ));
            }
            if snaps_y {
                places_y.extend(place(
                    align_y, flipped_y, start.y, size.height, room.height, least.y, most.y,
                ));
            }
        }
        let must = snap.strictness == ScrollSnapStrictness::Mandatory;
        LayoutVector2D::new(
            rest(&places_x, from.x, to.x, room.width, must, by_person),
            rest(&places_y, from.y, to.y, room.height, must, by_person),
        )
    }

    /// Whatever was moving this box moves it no more.
    pub(crate) fn stop_moving(&self, id: ExternalScrollId) {
        self.scrolling().moving.borrow_mut().retain(|moving| moving.id != id);
    }

    /// Brings the box there in a moment.
    pub(crate) fn begin_moving(
        &self,
        id: ExternalScrollId,
        element: Option<&Element>,
        from: LayoutVector2D,
        to: LayoutVector2D,
    ) {
        self.stop_moving(id);
        let takes = Duration::from_secs_f32((0.2 + (to - from).length() / 5000.).min(0.6));
        self.scrolling().moving.borrow_mut().push(Moving {
            id,
            element: element.map(Dom::from_ref),
            from,
            to,
            began: Instant::now(),
            takes,
        });
        let document = self.Document();
        document.animation_manager().scrolls_changed(self);
        document.add_rendering_update_reason(RenderingUpdateReason::SleepersAreDue);
    }

    /// Takes on what is moving, at each rendering of the page.
    pub(crate) fn move_scrolls(&self, cx: &mut JSContext) {
        if !self.scrolling().is_moving() {
            return;
        }
        let now = Instant::now();
        let steps: Vec<_> = self
            .scrolling()
            .moving
            .borrow()
            .iter()
            .map(|moving| {
                let part = now.duration_since(moving.began).as_secs_f32() / moving.takes.as_secs_f32();
                let at = if part >= 1. {
                    moving.to
                } else {
                    moving.from + (moving.to - moving.from) * eased(part)
                };
                let element = moving.element.as_ref().map(|element| element.as_rooted());
                (moving.id, element, at, part >= 1.)
            })
            .collect();
        for (id, element, at, is_there) in steps {
            if is_there {
                self.stop_moving(id);
            }
            if !self.put_scroll(cx, id, element.as_deref(), at) && is_there {
                self.Document().scroll_is_over(element.as_deref());
            }
        }
        self.Document().animation_manager().scrolls_changed(self);
    }

    /// The person scrolled this box, that was at `from`.
    pub(crate) fn scrolled_by_person(
        &self,
        id: ExternalScrollId,
        element: Option<&Element>,
        from: LayoutVector2D,
    ) {
        self.stop_moving(id);
        let now = Instant::now();
        let mut scrolls = self.scrolling().by_person.borrow_mut();
        match scrolls.iter_mut().find(|scroll| scroll.id == id) {
            Some(scroll) => scroll.last = now,
            None => {
                scrolls.push(ByPerson { id, element: element.map(Dom::from_ref), from, last: now });
            },
        }
        self.look_for_rest(REST);
    }

    fn look_for_rest(&self, after: Duration) {
        if self.scrolling().has_timer.replace(true) {
            return;
        }
        let window = Trusted::new(self);
        with_script_thread(|script_thread| {
            script_thread.schedule_timer(timers::TimerEventRequest {
                callback: Box::new(move || {
                    let window = window.root();
                    window.scrolling().has_timer.set(false);
                    window
                        .Document()
                        .add_rendering_update_reason(RenderingUpdateReason::SleepersAreDue);
                }),
                duration: after,
            });
        });
    }

    /// Ends the scrolls of the person that nothing moves any more.
    pub(crate) fn end_scrolls_of_person(&self, cx: &mut JSContext) {
        let now = Instant::now();
        let over: Vec<_> = {
            let scrolls = self.scrolling().by_person.borrow();
            let Some(first) = scrolls.iter().map(|scroll| scroll.last + REST).min() else {
                return;
            };
            if first > now {
                drop(scrolls);
                return self.look_for_rest(first - now);
            }
            scrolls
                .iter()
                .filter(|scroll| scroll.last + REST <= now)
                .map(|scroll| {
                    (scroll.id, scroll.element.as_ref().map(|element| element.as_rooted()), scroll.from)
                })
                .collect()
        };
        self.scrolling()
            .by_person
            .borrow_mut()
            .retain(|scroll| scroll.last + REST > now);
        for (id, element, from) in over {
            let element = element.as_deref();
            let at = self.scroll_offset_of(cx, id);
            let to = self.resting_place(cx, element, from, at, true);
            if (to - at).length() >= 1. {
                self.begin_moving(id, element, at, to);
            } else {
                self.Document().scroll_is_over(element);
            }
        }
        if !self.scrolling().by_person.borrow().is_empty() {
            self.look_for_rest(REST);
        }
    }
}

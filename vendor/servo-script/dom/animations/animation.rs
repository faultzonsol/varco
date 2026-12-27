/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: upstream only had the object, with nothing that played it.
//!
//! An animation keeps its own time here. At every tick of the document's timeline it tells
//! the style system how far into its keyframes it is (`style::animation::ScriptAnimation`),
//! which paints it as it does a CSS animation.

use std::cell::Cell;

use dom_struct::dom_struct;
use js::context::{JSContext, NoGC};
use js::rust::HandleObject;
use script_bindings::cell::DomRefCell;
use script_bindings::codegen::GenericBindings::AnimationBinding::{
    AnimationPlayState, AnimationReplaceState,
};
use script_bindings::codegen::GenericBindings::DocumentBinding::DocumentMethods;
use script_bindings::codegen::GenericBindings::WindowBinding::WindowMethods;
use script_bindings::error::{Error, ErrorResult, Fallible};
use script_bindings::inheritance::Castable;
use script_bindings::num::Finite;
use script_bindings::reflector::reflect_dom_object_with_proto;
use script_bindings::root::{Dom, DomRoot};
use script_bindings::str::DOMString;
use stylo_atoms::Atom;

use crate::dom::animationeffect::AnimationEffect;
use crate::dom::animations::keyframeeffect::KeyframeEffect;
use crate::dom::bindings::codegen::Bindings::AnimationBinding::AnimationMethods;
use crate::dom::bindings::codegen::Bindings::CSSStyleDeclarationBinding::CSSStyleDeclarationMethods;
use crate::dom::bindings::codegen::Bindings::HTMLElementBinding::HTMLElementMethods;
use crate::dom::bindings::codegen::Bindings::SVGElementBinding::SVGElementMethods;
use crate::dom::bindings::root::MutNullableDom;
use crate::dom::eventtarget::EventTarget;
use crate::dom::globalscope::GlobalScope;
use crate::dom::html::htmlelement::HTMLElement;
use crate::dom::node::Node;
use crate::dom::promise::{Promise, RootedPromise, TracedPromise};
use crate::dom::svg::svgelement::SVGElement;
use crate::dom::types::AnimationTimeline;
use crate::dom::window::Window;

/// <https://drafts.csswg.org/web-animations-1/#animation>
#[dom_struct]
pub(crate) struct Animation {
    event_target: EventTarget,

    /// The window that this `Animation` was constructed in.
    window: Dom<Window>,

    /// <https://drafts.csswg.org/web-animations-1/#timeline>
    timeline: MutNullableDom<AnimationTimeline>,

    /// <https://drafts.csswg.org/web-animations-1/#animation-associated-effect>
    associated_effect: MutNullableDom<AnimationEffect>,

    /// <https://drafts.csswg.org/web-animations-1/#dom-animation-id>
    id: DomRefCell<DOMString>,

    /// <https://drafts.csswg.org/web-animations-1/#animation-hold-time>, in milliseconds.
    hold_time: Cell<Option<f64>>,

    /// <https://drafts.csswg.org/web-animations-1/#animation-start-time>, in milliseconds.
    start_time: Cell<Option<f64>>,

    /// <https://drafts.csswg.org/web-animations-1/#playback-rate>
    playback_rate: Cell<f64>,

    /// <https://drafts.csswg.org/web-animations-1/#pending-animation>: whether it starts to
    /// move at the next tick. A pause has effect at once.
    pending: Cell<bool>,

    /// Whether the script was told that it finished.
    finish_notified: Cell<bool>,

    /// <https://drafts.csswg.org/web-animations-1/#current-ready-promise>, once asked for
    /// while pending.
    ready: DomRefCell<Option<TracedPromise>>,

    /// <https://drafts.csswg.org/web-animations-1/#current-finished-promise>, once asked for.
    finished: DomRefCell<Option<TracedPromise>>,
}

impl Animation {
    fn new_inherited(window: &Window) -> Self {
        Self {
            event_target: EventTarget::new_inherited(),
            window: Dom::from_ref(window),
            timeline: Default::default(),
            associated_effect: Default::default(),
            id: Default::default(),
            hold_time: Default::default(),
            start_time: Default::default(),
            playback_rate: Cell::new(1.),
            pending: Default::default(),
            finish_notified: Default::default(),
            ready: Default::default(),
            finished: Default::default(),
        }
    }

    fn new_with_proto(
        cx: &mut JSContext,
        window: &Window,
        proto: Option<HandleObject>,
    ) -> DomRoot<Self> {
        reflect_dom_object_with_proto(cx, Box::new(Self::new_inherited(window)), window, proto)
    }

    /// What tells it from the others, for the style system.
    pub(crate) fn key(&self) -> usize {
        self as *const Self as usize
    }

    pub(crate) fn keyframe_effect(&self) -> Option<DomRoot<KeyframeEffect>> {
        DomRoot::downcast(self.associated_effect.get()?)
    }

    /// The time of its timeline, in milliseconds.
    fn timeline_time(&self) -> Option<f64> {
        Some(self.timeline.get()?.current_time_in_seconds() * 1000.)
    }

    /// <https://drafts.csswg.org/web-animations-1/#animation-current-time>
    pub(crate) fn current_time(&self) -> Option<f64> {
        self.hold_time.get().or_else(|| {
            Some((self.timeline_time()? - self.start_time.get()?) * self.playback_rate.get())
        })
    }

    /// <https://drafts.csswg.org/web-animations-1/#animation-associated-effect-end>
    fn effect_end(&self) -> f64 {
        self.associated_effect
            .get()
            .map_or(0., |effect| effect.end_time())
    }

    /// <https://drafts.csswg.org/web-animations-1/#animation-play-state>
    pub(crate) fn play_state(&self) -> AnimationPlayState {
        let Some(current_time) = self.current_time() else {
            return if self.pending.get() {
                AnimationPlayState::Running
            } else {
                AnimationPlayState::Idle
            };
        };
        if self.pending.get() {
            return AnimationPlayState::Running;
        }
        if self.start_time.get().is_none() {
            return AnimationPlayState::Paused;
        }
        let rate = self.playback_rate.get();
        if (rate > 0. && current_time >= self.effect_end()) || (rate < 0. && current_time <= 0.) {
            return AnimationPlayState::Finished;
        }
        AnimationPlayState::Running
    }

    /// How far into its keyframes it is, if it has an effect.
    pub(crate) fn progress(&self) -> Option<f64> {
        self.associated_effect
            .get()?
            .progress_at(self.current_time()?, self.playback_rate.get())
            .map(|(progress, _)| progress)
    }

    /// It needs the next tick: also to say that it finished, which its time already does.
    pub(crate) fn is_playing(&self) -> bool {
        match self.play_state() {
            AnimationPlayState::Running => true,
            AnimationPlayState::Finished => !self.finish_notified.get(),
            _ => false,
        }
    }

    /// When it next needs a tick, wherever it is, in seconds of its timeline: to start, or to say
    /// that it finished.
    pub(crate) fn next_event(&self) -> Option<f64> {
        if self.pending.get() {
            return Some(0.);
        }
        if !self.is_playing() {
            return None;
        }
        let rate = self.playback_rate.get();
        let last = if rate > 0. { self.effect_end() } else { 0. };
        Some((self.start_time.get()? + last / rate) / 1000.)
    }

    /// Tells the document's animations how it stands now, after a script changed it.
    pub(crate) fn sync(&self, no_gc: &NoGC) {
        let document = self.window.Document();
        if let Some(target) = self.keyframe_effect().and_then(|effect| effect.target()) {
            document
                .animation_manager()
                .wake(target.upcast::<Node>().to_opaque());
        }
        document
            .animation_manager()
            .update_script_animation(no_gc, &self.window, self);
    }

    /// <https://drafts.csswg.org/web-animations-1/#update-an-animations-finished-state>
    fn update_finished_state(&self, cx: &mut JSContext, did_seek: bool) {
        let rate = self.playback_rate.get();
        if let (Some(start_time), false, Some(now)) = (
            self.start_time.get(),
            self.pending.get(),
            self.timeline_time(),
        ) {
            let unconstrained = if did_seek {
                self.current_time().unwrap_or_default()
            } else {
                (now - start_time) * rate
            };
            let end = self.effect_end();
            if rate > 0. && unconstrained >= end {
                self.hold_time
                    .set(Some(if did_seek { unconstrained } else { end }));
            } else if rate < 0. && unconstrained <= 0. {
                self.hold_time
                    .set(Some(if did_seek { unconstrained } else { 0. }));
            } else if rate != 0. {
                if let (true, Some(hold_time)) = (did_seek, self.hold_time.get()) {
                    self.start_time.set(Some(now - hold_time / rate));
                }
                self.hold_time.set(None);
            }
        }

        let finished = self.play_state() == AnimationPlayState::Finished;
        if finished == self.finish_notified.get() {
            return;
        }
        self.finish_notified.set(finished);
        if !finished {
            self.finished.safe_borrow_mut(cx.no_gc()).take();
            return;
        }
        let promise = self.finished.borrow().as_ref().map(|p| p.root(cx));
        if let Some(promise) = promise {
            promise.resolve_native(cx, &DomRoot::from_ref(self));
        }
        self.queue_event("finish");
    }

    /// They are plain events, not the `AnimationPlaybackEvent`s of the specification.
    fn queue_event(&self, name: &str) {
        self.window
            .Document()
            .animation_manager()
            .queue_script_animation_event(self, Atom::from(name));
    }

    /// It starts to move, if it was waiting to.
    fn become_ready(&self, cx: &mut JSContext, now: f64) {
        if !self.pending.replace(false) {
            return;
        }
        let hold_time = self.hold_time.get().unwrap_or_default();
        let rate = self.playback_rate.get();
        if rate == 0. {
            self.start_time.set(Some(now));
        } else {
            self.start_time.set(Some(now - hold_time / rate));
            self.hold_time.set(None);
        }
        self.resolve_ready(cx);
    }

    fn resolve_ready(&self, cx: &mut JSContext) {
        let promise = self
            .ready
            .safe_borrow_mut(cx.no_gc())
            .take()
            .map(|p| p.root(cx));
        if let Some(promise) = promise {
            promise.resolve_native(cx, &DomRoot::from_ref(self));
        }
    }

    /// The document's time moved on.
    pub(crate) fn tick(&self, cx: &mut JSContext) {
        let Some(now) = self.timeline_time() else {
            return;
        };
        self.become_ready(cx, now);
        self.update_finished_state(cx, false);
        self.window
            .Document()
            .animation_manager()
            .update_script_animation(cx.no_gc(), &self.window, self);
    }

    /// <https://drafts.csswg.org/web-animations-1/#play-an-animation>
    fn play(&self, cx: &mut JSContext) -> ErrorResult {
        let rate = self.playback_rate.get();
        let end = self.effect_end();
        let current_time = self.current_time();
        let rewound = if rate >= 0. {
            current_time
                .is_none_or(|time| time < 0. || time >= end)
                .then_some(0.)
        } else if current_time.is_none_or(|time| time <= 0. || time > end) {
            if end.is_infinite() {
                return Err(Error::InvalidState(None));
            }
            Some(end)
        } else {
            None
        };
        if self.pending.get() && rewound.is_none() {
            return Ok(());
        }
        match rewound {
            Some(time) => self.hold_time.set(Some(time)),
            // It is moving already.
            None if self.hold_time.get().is_none() => return Ok(()),
            None => {},
        }
        self.start_time.set(None);
        self.pending.set(true);
        self.update_finished_state(cx, false);
        self.sync(cx.no_gc());
        Ok(())
    }

    /// <https://drafts.csswg.org/web-animations-1/#set-the-current-time>
    fn set_current_time(&self, cx: &mut JSContext, time: f64) {
        let rate = self.playback_rate.get();
        match self.timeline_time() {
            Some(now)
                if self.hold_time.get().is_none() &&
                    self.start_time.get().is_some() &&
                    rate != 0. =>
            {
                self.start_time.set(Some(now - time / rate));
            },
            _ => self.hold_time.set(Some(time)),
        }
        self.update_finished_state(cx, true);
        self.sync(cx.no_gc());
    }

    /// <https://drafts.csswg.org/web-animations-1/#animation-set-the-timeline-of-an-animation>
    fn set_the_timeline(&self, timeline: Option<&AnimationTimeline>) {
        self.timeline.set(timeline);
    }

    /// <https://drafts.csswg.org/web-animations-1/#animation-set-the-associated-effect-of-an-animation>
    fn set_the_associated_effect(&self, effect: Option<&AnimationEffect>) {
        if let Some(old) = self.associated_effect.get() {
            old.set_animation(None);
        }
        self.associated_effect.set(effect);
        if let Some(effect) = effect {
            effect.set_animation(Some(self));
        }
    }
}

impl AnimationMethods<crate::DomTypeHolder> for Animation {
    /// <https://drafts.csswg.org/web-animations-1/#dom-animation-animation>
    fn Constructor(
        cx: &mut JSContext,
        window: &Window,
        proto: Option<HandleObject>,
        effect: Option<&AnimationEffect>,
        timeline: Option<Option<&AnimationTimeline>>,
    ) -> DomRoot<Self> {
        // Step 1. Let animation be a new Animation object.
        let animation = Animation::new_with_proto(cx, window, proto);

        // Step 2. Run the procedure to set the timeline of an animation on animation passing timeline
        // as the new timeline; or, if the timeline argument is missing, passing the default document
        // timeline of the Document associated with the Window that is the current global object.
        match timeline {
            Some(timeline) => animation.set_the_timeline(timeline),
            None => {
                let document = window.document_unrooted(cx.no_gc());
                let timeline = document.Timeline();
                animation.set_the_timeline(Some(timeline.upcast()));
            },
        }

        // Step 3. Run the procedure to set the associated effect of an animation on animation passing
        // source as the new effect.
        animation.set_the_associated_effect(effect);

        animation
    }

    /// <https://drafts.csswg.org/web-animations-1/#dom-animation-id>
    fn Id(&self) -> DOMString {
        self.id.borrow().clone()
    }

    /// <https://drafts.csswg.org/web-animations-1/#dom-animation-id>
    fn SetId(&self, id: DOMString) {
        *self.id.borrow_mut() = id;
    }

    /// <https://drafts.csswg.org/web-animations-1/#dom-animation-effect>
    fn GetEffect(&self) -> Option<DomRoot<AnimationEffect>> {
        self.associated_effect.get()
    }

    /// <https://drafts.csswg.org/web-animations-1/#dom-animation-effect>
    fn SetEffect(&self, cx: &mut JSContext, effect: Option<&AnimationEffect>) {
        // > Setting this attribute updates the object’s associated effect using
        // > the procedure to set the associated effect of an animation.
        self.window
            .Document()
            .animation_manager()
            .forget_script_animation(cx.no_gc(), self);
        self.set_the_associated_effect(effect);
        self.update_finished_state(cx, false);
        self.sync(cx.no_gc());
    }

    /// <https://drafts.csswg.org/web-animations-1/#dom-animation-animation-effect-timeline-timeline>
    fn GetTimeline(&self) -> Option<DomRoot<AnimationTimeline>> {
        self.timeline.get()
    }

    /// <https://drafts.csswg.org/web-animations-1/#dom-animation-animation-effect-timeline-timeline>
    fn SetTimeline(&self, timeline: Option<&AnimationTimeline>) {
        // > Setting this attribute updates the object’s timeline using the procedure
        // > to set the timeline of an animation.
        self.set_the_timeline(timeline);
    }

    /// <https://drafts.csswg.org/web-animations-1/#dom-animation-starttime>
    fn GetStartTime(&self) -> Option<Finite<f64>> {
        self.start_time.get().and_then(Finite::new)
    }

    /// <https://drafts.csswg.org/web-animations-1/#dom-animation-starttime>
    fn SetStartTime(&self, cx: &mut JSContext, start_time: Option<Finite<f64>>) {
        let current_time = self.current_time();
        self.start_time.set(start_time.map(|time| *time));
        match start_time {
            Some(_) if self.playback_rate.get() != 0. => self.hold_time.set(None),
            Some(_) => {},
            None => self.hold_time.set(current_time),
        }
        self.pending.set(false);
        self.resolve_ready(cx);
        self.update_finished_state(cx, true);
        self.sync(cx.no_gc());
    }

    /// <https://drafts.csswg.org/web-animations-1/#dom-animation-currenttime>
    fn GetCurrentTime(&self) -> Option<Finite<f64>> {
        self.current_time().and_then(Finite::new)
    }

    /// <https://drafts.csswg.org/web-animations-1/#dom-animation-currenttime>
    fn SetCurrentTime(&self, cx: &mut JSContext, time: Option<Finite<f64>>) -> ErrorResult {
        match time {
            Some(time) => self.set_current_time(cx, *time),
            None if self.current_time().is_some() => {
                return Err(Error::Type(c"currentTime cannot become null".to_owned()));
            },
            None => {},
        }
        Ok(())
    }

    /// <https://drafts.csswg.org/web-animations-1/#dom-animation-playbackrate>
    fn PlaybackRate(&self) -> Finite<f64> {
        Finite::wrap(self.playback_rate.get())
    }

    /// <https://drafts.csswg.org/web-animations-1/#dom-animation-playbackrate>
    fn SetPlaybackRate(&self, cx: &mut JSContext, rate: Finite<f64>) {
        let current_time = self.current_time();
        self.playback_rate.set(*rate);
        if let Some(time) = current_time {
            self.set_current_time(cx, time);
        }
    }

    /// <https://drafts.csswg.org/web-animations-1/#dom-animation-playstate>
    fn PlayState(&self) -> AnimationPlayState {
        self.play_state()
    }

    /// <https://drafts.csswg.org/web-animations-1/#dom-animation-replacestate>
    fn ReplaceState(&self) -> AnimationReplaceState {
        AnimationReplaceState::Active
    }

    /// <https://drafts.csswg.org/web-animations-1/#dom-animation-pending>
    fn Pending(&self) -> bool {
        self.pending.get()
    }

    /// <https://drafts.csswg.org/web-animations-1/#dom-animation-ready>
    fn Ready(&self, cx: &mut JSContext) -> RootedPromise {
        if let Some(promise) = &*self.ready.borrow() {
            return promise.root(cx);
        }
        let promise = Promise::new(cx, self.window.upcast::<GlobalScope>());
        if self.pending.get() {
            *self.ready.safe_borrow_mut(cx.no_gc()) = Some(promise.to_traced());
        } else {
            promise.resolve_native(cx, &DomRoot::from_ref(self));
        }
        promise
    }

    /// <https://drafts.csswg.org/web-animations-1/#dom-animation-finished>
    fn Finished(&self, cx: &mut JSContext) -> RootedPromise {
        if let Some(promise) = &*self.finished.borrow() {
            return promise.root(cx);
        }
        let promise = Promise::new(cx, self.window.upcast::<GlobalScope>());
        *self.finished.safe_borrow_mut(cx.no_gc()) = Some(promise.to_traced());
        if self.finish_notified.get() {
            promise.resolve_native(cx, &DomRoot::from_ref(self));
        }
        promise
    }

    // https://drafts.csswg.org/web-animations-1/#dom-animation-onfinish
    event_handler!(finish, GetOnfinish, SetOnfinish);

    // https://drafts.csswg.org/web-animations-1/#dom-animation-oncancel
    event_handler!(cancel, GetOncancel, SetOncancel);

    // https://drafts.csswg.org/web-animations-1/#dom-animation-onremove
    event_handler!(remove, GetOnremove, SetOnremove);

    /// <https://drafts.csswg.org/web-animations-1/#dom-animation-cancel>
    fn Cancel(&self, cx: &mut JSContext) {
        if self.play_state() != AnimationPlayState::Idle {
            self.pending.set(false);
            self.resolve_ready(cx);
            self.finish_notified.set(false);
            let promise = self
                .finished
                .safe_borrow_mut(cx.no_gc())
                .take()
                .map(|p| p.root(cx));
            if let Some(promise) = promise {
                promise.set_promise_is_handled(cx);
                promise.reject_error(cx, Error::Abort(None));
            }
            self.queue_event("cancel");
        }
        self.hold_time.set(None);
        self.start_time.set(None);
        self.sync(cx.no_gc());
    }

    /// <https://drafts.csswg.org/web-animations-1/#dom-animation-finish>
    fn Finish(&self, cx: &mut JSContext) -> ErrorResult {
        let rate = self.playback_rate.get();
        let end = self.effect_end();
        if rate == 0. || (rate > 0. && end.is_infinite()) {
            return Err(Error::InvalidState(None));
        }
        let limit = if rate > 0. { end } else { 0. };
        if let Some(now) = self.timeline_time() {
            self.start_time.set(Some(now - limit / rate));
        }
        self.hold_time.set(Some(limit));
        if self.pending.replace(false) {
            self.resolve_ready(cx);
        }
        self.update_finished_state(cx, true);
        self.sync(cx.no_gc());
        Ok(())
    }

    /// <https://drafts.csswg.org/web-animations-1/#dom-animation-play>
    fn Play(&self, cx: &mut JSContext) -> ErrorResult {
        self.play(cx)
    }

    /// <https://drafts.csswg.org/web-animations-1/#dom-animation-pause>
    fn Pause(&self, cx: &mut JSContext) -> ErrorResult {
        if self.play_state() == AnimationPlayState::Paused {
            return Ok(());
        }
        let time = match self.current_time() {
            Some(time) => time,
            None if self.playback_rate.get() >= 0. => 0.,
            None if self.effect_end().is_infinite() => return Err(Error::InvalidState(None)),
            None => self.effect_end(),
        };
        self.hold_time.set(Some(time));
        self.start_time.set(None);
        if self.pending.replace(false) {
            self.resolve_ready(cx);
        }
        self.update_finished_state(cx, false);
        self.sync(cx.no_gc());
        Ok(())
    }

    /// <https://drafts.csswg.org/web-animations-1/#dom-animation-updateplaybackrate>
    fn UpdatePlaybackRate(&self, cx: &mut JSContext, rate: Finite<f64>) {
        self.SetPlaybackRate(cx, rate);
    }

    /// <https://drafts.csswg.org/web-animations-1/#dom-animation-reverse>
    fn Reverse(&self, cx: &mut JSContext) -> ErrorResult {
        let rate = self.playback_rate.get();
        self.SetPlaybackRate(cx, Finite::wrap(-rate));
        self.play(cx).inspect_err(|_| self.playback_rate.set(rate))
    }

    /// <https://drafts.csswg.org/web-animations-1/#dom-animation-persist>
    fn Persist(&self) {
        // Nothing takes a finished animation away.
    }

    /// <https://drafts.csswg.org/web-animations-1/#dom-animation-commitstyles>
    fn CommitStyles(&self, cx: &mut JSContext) -> ErrorResult {
        let Some(effect) = self.keyframe_effect() else {
            return Ok(());
        };
        let Some(target) = effect.target() else {
            return Ok(());
        };
        let style = if let Some(element) = target.downcast::<HTMLElement>() {
            element.Style(cx)
        } else if let Some(element) = target.downcast::<SVGElement>() {
            element.Style(cx)
        } else {
            return Err(Error::NoModificationAllowed(None));
        };
        let computed = self.window.GetComputedStyle(cx, &target, None);
        for property in effect.property_names() {
            let property = DOMString::from(property);
            let value = computed.GetPropertyValue(cx.no_gc(), property.clone());
            style.SetProperty(cx, property, value, DOMString::new())?;
        }
        Ok(())
    }
}

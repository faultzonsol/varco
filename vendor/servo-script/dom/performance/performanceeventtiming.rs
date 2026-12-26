/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::cell::Cell;

use dom_struct::dom_struct;
use html5ever::local_name;
use js::context::{JSContext, NoGC};
use script_bindings::cell::DomRefCell;
use script_bindings::reflector::reflect_dom_object;
use servo_base::cross_process_instant::CrossProcessInstant;
use time::Duration;

use super::performanceentry::{EntryType, PerformanceEntry};
use crate::dom::bindings::codegen::Bindings::EventBinding::EventMethods;
use crate::dom::bindings::codegen::Bindings::KeyboardEventBinding::KeyboardEventMethods;
use crate::dom::bindings::codegen::Bindings::NodeBinding::NodeMethods;
use crate::dom::bindings::codegen::Bindings::PerformanceBinding::DOMHighResTimeStamp;
use crate::dom::bindings::codegen::Bindings::PerformanceEventTimingBinding::PerformanceEventTimingMethods;
use crate::dom::bindings::codegen::Bindings::PointerEventBinding::PointerEventMethods;
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::reflector::DomGlobal;
use crate::dom::bindings::root::{Dom, DomRoot, MutNullableDom};
use crate::dom::bindings::str::DOMString;
use crate::dom::element::Element;
use crate::dom::event::Event;
use crate::dom::globalscope::GlobalScope;
use crate::dom::inputevent::InputEvent;
use crate::dom::keyboardevent::KeyboardEvent;
use crate::dom::node::Node;
use crate::dom::pointerevent::PointerEvent;

/// The events a page can time: <https://w3c.github.io/event-timing/#sec-events-exposed>.
/// local patch.
pub(crate) const TIMED_EVENTS: [&str; 36] = [
    "auxclick",
    "click",
    "contextmenu",
    "dblclick",
    "mousedown",
    "mouseenter",
    "mouseleave",
    "mouseout",
    "mouseover",
    "mouseup",
    "pointerover",
    "pointerenter",
    "pointerdown",
    "pointerup",
    "pointercancel",
    "pointerout",
    "pointerleave",
    "gotpointercapture",
    "lostpointercapture",
    "touchstart",
    "touchend",
    "touchcancel",
    "keydown",
    "keypress",
    "keyup",
    "beforeinput",
    "input",
    "compositionstart",
    "compositionupdate",
    "compositionend",
    "dragstart",
    "dragend",
    "dragenter",
    "dragleave",
    "dragover",
    "drop",
];

/// <https://w3c.github.io/event-timing/#sec-performance-event-timing>
/// local patch.
#[dom_struct]
pub(crate) struct PerformanceEventTiming {
    entry: PerformanceEntry,
    #[no_trace]
    processing_start: CrossProcessInstant,
    #[no_trace]
    processing_end: Cell<Option<CrossProcessInstant>>,
    /// When what the event changed was drawn, or when nothing was to draw.
    #[no_trace]
    render_time: Cell<Option<CrossProcessInstant>>,
    /// Whether the page was drawn then: its paint timing info is not null.
    drawn: Cell<bool>,
    cancelable: bool,
    target: MutNullableDom<Node>,
    target_selector: DomRefCell<String>,
    /// `None` until it is known: a press of the pointer waits for its release.
    interaction_id: Cell<Option<u64>>,
}

impl PerformanceEventTiming {
    fn new(
        cx: &mut JSContext,
        global: &GlobalScope,
        event: &Event,
        processing_start: CrossProcessInstant,
    ) -> DomRoot<PerformanceEventTiming> {
        reflect_dom_object(
            cx,
            Box::new(PerformanceEventTiming {
                entry: PerformanceEntry::new_inherited(
                    event.Type().into(),
                    EntryType::Event,
                    Some(event.time_stamp()),
                    Duration::ZERO, // see Self::duration
                ),
                processing_start,
                processing_end: Cell::new(None),
                render_time: Cell::new(None),
                drawn: Cell::new(false),
                cancelable: event.Cancelable(),
                target: MutNullableDom::new(None),
                target_selector: Default::default(),
                interaction_id: Cell::new(None),
            }),
            global,
        )
    }

    /// Step 4 to 9 of <https://w3c.github.io/event-timing/#maybe-queue-a-first-input-entry>
    fn as_first_input(
        &self,
        cx: &mut JSContext,
        global: &GlobalScope,
    ) -> DomRoot<PerformanceEventTiming> {
        let target = self.target.get();
        reflect_dom_object(
            cx,
            Box::new(PerformanceEventTiming {
                entry: PerformanceEntry::new_inherited(
                    self.entry.name_as_dom_string().into(),
                    EntryType::FirstInput,
                    self.entry.start_time(),
                    Duration::ZERO,
                ),
                processing_start: self.processing_start,
                processing_end: self.processing_end.clone(),
                render_time: self.render_time.clone(),
                drawn: self.drawn.clone(),
                cancelable: self.cancelable,
                target: MutNullableDom::new(target.as_deref()),
                target_selector: self.target_selector.clone(),
                interaction_id: self.interaction_id.clone(),
            }),
            global,
        )
    }

    /// <https://w3c.github.io/event-timing/#dom-performanceentry-duration>, in milliseconds.
    pub(crate) fn duration(&self) -> f64 {
        let (Some(end), Some(start)) = (self.render_time.get(), self.entry.start_time()) else {
            return 0.;
        };
        let duration = (end - start).as_seconds_f64() * 1000.;
        (duration / 8.).round().max(0.) * 8.
    }
}

impl PerformanceEventTimingMethods<crate::DomTypeHolder> for PerformanceEventTiming {
    /// <https://w3c.github.io/event-timing/#dom-performanceeventtiming-processingstart>
    fn ProcessingStart(&self, cx: &mut JSContext) -> DOMHighResTimeStamp {
        self.global()
            .performance(cx)
            .to_dom_high_res_time_stamp(self.processing_start)
    }

    /// <https://w3c.github.io/event-timing/#dom-performanceeventtiming-processingend>
    fn ProcessingEnd(&self, cx: &mut JSContext) -> DOMHighResTimeStamp {
        self.global()
            .performance(cx)
            .maybe_to_dom_high_res_time_stamp(self.processing_end.get())
    }

    /// <https://w3c.github.io/event-timing/#dom-performanceeventtiming-cancelable>
    fn Cancelable(&self) -> bool {
        self.cancelable
    }

    /// <https://w3c.github.io/event-timing/#dom-performanceeventtiming-target>
    fn GetTarget(&self, no_gc: &NoGC) -> Option<DomRoot<Node>> {
        // https://w3c.github.io/paint-timing/#exposed-for-paint-timing
        self.target.get().filter(|target| {
            target.is_connected_with_browsing_context(no_gc) && !target.is_in_a_shadow_tree()
        })
    }

    /// <https://w3c.github.io/event-timing/#dom-performanceeventtiming-targetselector>
    /// local patch, as the next three.
    fn TargetSelector(&self) -> DOMString {
        self.target_selector.borrow().clone().into()
    }

    /// <https://w3c.github.io/paint-timing/#dom-painttimingmixin-painttime>
    fn PaintTime(&self, cx: &mut JSContext) -> DOMHighResTimeStamp {
        let drawn = self.render_time.get().filter(|_| self.drawn.get());
        self.global()
            .performance(cx)
            .maybe_to_dom_high_res_time_stamp(drawn)
    }

    /// <https://w3c.github.io/paint-timing/#dom-painttimingmixin-presentationtime>
    fn GetPresentationTime(&self) -> Option<DOMHighResTimeStamp> {
        // When the frame came to the screen is not known here.
        None
    }

    /// <https://w3c.github.io/paint-timing/#dom-painttimingmixin-rendertime>
    fn RenderTime(&self, cx: &mut JSContext) -> DOMHighResTimeStamp {
        self.PaintTime(cx)
    }

    /// <https://w3c.github.io/event-timing/#dom-performanceeventtiming-interactionid>
    fn InteractionId(&self) -> u64 {
        self.interaction_id.get().unwrap_or(0)
    }
}

/// What a window keeps of its input: <https://w3c.github.io/event-timing/#sec-modifications-HTML>.
/// local patch.
#[derive(JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
pub(crate) struct EventTimingState {
    /// The events being dispatched, the outer ones first.
    active: Vec<Dom<PerformanceEventTiming>>,
    /// Those not yet in the timeline, the active ones too, in the order they came.
    pending: Vec<Dom<PerformanceEventTiming>>,
    has_queued_first_input: bool,
    first_interaction_id: u64,
    interaction_count: u64,
    /// By the pointer's id: the press that waits for its release.
    pending_pointerdowns: Vec<(i32, Dom<PerformanceEventTiming>)>,
    /// By the pointer's id: the interaction its click still belongs to.
    pointer_interactions: Vec<(i32, u64)>,
    /// By the key's code: the interaction its release belongs to.
    key_interactions: Vec<(u32, u64)>,
    /// 0 for none.
    last_keydown_interaction: u64,
}

/// <https://w3c.github.io/event-timing/#generate-a-css-selector>
/// local patch.
fn selector(target: &Node) -> String {
    if target.is_in_a_shadow_tree() {
        return String::new();
    }
    let name = target.NodeName().to_string();
    let Some(element) = target.downcast::<Element>() else {
        return name;
    };
    let id = element.get_string_attribute(&local_name!("id"));
    if !id.is_empty() {
        return format!("{name}#{id}");
    }
    let src = element.get_string_attribute(&local_name!("src"));
    if !src.is_empty() {
        return format!("{name}[src={src}]");
    }
    name
}

/// Takes what a small map has for a key.
fn take<K: PartialEq, V>(map: &mut Vec<(K, V)>, key: K) -> Option<V> {
    let index = map.iter().position(|(other, _)| *other == key)?;
    Some(map.remove(index).1)
}

impl EventTimingState {
    pub(crate) fn new() -> Self {
        Self {
            active: Vec::new(),
            pending: Vec::new(),
            has_queued_first_input: false,
            first_interaction_id: 100 + u64::from(rand::random::<u16>() % 9901),
            interaction_count: 0,
            pending_pointerdowns: Vec::new(),
            pointer_interactions: Vec::new(),
            key_interactions: Vec::new(),
            last_keydown_interaction: 0,
        }
    }

    pub(crate) fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    pub(crate) fn interaction_count(&self) -> u64 {
        self.interaction_count
    }

    /// <https://w3c.github.io/event-timing/#get-the-next-interactionid>
    fn next_interaction_id(&mut self) -> u64 {
        self.interaction_count += 1;
        self.first_interaction_id + self.interaction_count * 7
    }

    /// The last of the events being dispatched that satisfies `is`.
    fn active_interaction(&self, is: impl Fn(&str) -> bool) -> Option<u64> {
        self.active
            .iter()
            .rev()
            .filter(|entry| is(&entry.entry.name_as_dom_string().str()))
            .find_map(|entry| entry.interaction_id.get().filter(|id| *id != 0))
    }

    /// <https://w3c.github.io/event-timing/#compute-interactionid>
    fn compute_interaction_id(
        &mut self,
        event: &Event,
        entry: &PerformanceEventTiming,
    ) -> Option<u64> {
        let name = event.Type();
        let name = &*name.str();
        if !matches!(
            name,
            "keydown" |
                "keypress" |
                "keyup" |
                "input" |
                "pointerdown" |
                "pointercancel" |
                "pointerup" |
                "click" |
                "contextmenu"
        ) {
            return Some(0);
        }
        // <https://w3c.github.io/event-timing/#is-a-nested-click-interaction>
        if name == "click" && self.active_interaction(|name| name == "click").is_some() {
            return Some(0);
        }
        if let Some(pointer) = event
            .downcast::<PointerEvent>()
            .map(|event| event.PointerId())
            .filter(|pointer| *pointer >= 0)
        {
            return self.compute_pointer_interaction_id(name, pointer, entry);
        }
        match name {
            "click" | "contextmenu" => {
                if let Some(id) = self
                    .active_interaction(|name| matches!(name, "keydown" | "keypress" | "keyup"))
                {
                    return Some(id);
                }
                self.last_keydown_interaction = 0;
                Some(self.next_interaction_id())
            },
            "pointerdown" | "pointerup" | "pointercancel" => Some(0),
            _ => Some(self.compute_keyboard_interaction_id(name, event)),
        }
    }

    /// <https://w3c.github.io/event-timing/#compute-pointer-interactionid>
    fn compute_pointer_interaction_id(
        &mut self,
        name: &str,
        pointer: i32,
        entry: &PerformanceEventTiming,
    ) -> Option<u64> {
        self.last_keydown_interaction = 0;
        match name {
            "pointerdown" => {
                if let Some(before) = take(&mut self.pending_pointerdowns, pointer) {
                    before.interaction_id.set(Some(0));
                }
                self.pending_pointerdowns
                    .push((pointer, Dom::from_ref(entry)));
                take(&mut self.pointer_interactions, pointer);
                None
            },
            "pointercancel" => {
                if let Some(before) = take(&mut self.pending_pointerdowns, pointer) {
                    before.interaction_id.set(Some(0));
                }
                take(&mut self.pointer_interactions, pointer);
                Some(0)
            },
            _ => {
                // <https://w3c.github.io/event-timing/#resolve-pending-pointerdown>
                let mut id = None;
                if let Some(down) = take(&mut self.pending_pointerdowns, pointer) {
                    let new = self.next_interaction_id();
                    down.interaction_id.set(Some(new));
                    take(&mut self.pointer_interactions, pointer);
                    self.pointer_interactions.push((pointer, new));
                    id = Some(new);
                } else if let Some(active) = take(&mut self.pointer_interactions, pointer) {
                    if name == "pointerup" {
                        self.pointer_interactions.push((pointer, active));
                    }
                    id = Some(active);
                }
                if name == "click" {
                    take(&mut self.pointer_interactions, pointer);
                    return id.or_else(|| Some(self.next_interaction_id()));
                }
                id.or(Some(0))
            },
        }
    }

    /// <https://w3c.github.io/event-timing/#compute-keyboard-interactionid>
    fn compute_keyboard_interaction_id(&mut self, name: &str, event: &Event) -> u64 {
        let key = event
            .downcast::<KeyboardEvent>()
            .map_or(0, |event| event.KeyCode());
        match name {
            "keydown" => {
                let id = self.next_interaction_id();
                take(&mut self.key_interactions, key);
                self.key_interactions.push((key, id));
                self.last_keydown_interaction = id;
                id
            },
            "keypress" => self
                .key_interactions
                .iter()
                .find(|(other, _)| *other == key && key != 229)
                .map_or(self.last_keydown_interaction, |(_, id)| *id),
            "keyup" => {
                let id = take(&mut self.key_interactions, key).unwrap_or(0);
                if self.last_keydown_interaction == id {
                    self.last_keydown_interaction = 0;
                }
                id
            },
            _ => {
                if !event.is::<InputEvent>() {
                    return 0;
                }
                if let Some(id) = self.active_interaction(|_| true) {
                    if self.last_keydown_interaction == id {
                        self.last_keydown_interaction = 0;
                    }
                    return id;
                }
                match std::mem::take(&mut self.last_keydown_interaction) {
                    0 => self.next_interaction_id(),
                    id => id,
                }
            },
        }
    }

    /// <https://w3c.github.io/event-timing/#initialize-and-record-event-timing-processing-start>
    pub(crate) fn begin(&mut self, event: &Event, entry: &PerformanceEventTiming) {
        let id = self.compute_interaction_id(event, entry);
        entry.interaction_id.set(id);
        self.active.push(Dom::from_ref(entry));
        self.pending.push(Dom::from_ref(entry));
    }

    /// <https://w3c.github.io/event-timing/#record-event-timing-processing-end>
    pub(crate) fn end(&mut self, entry: &PerformanceEventTiming, target: Option<&Node>) {
        self.active.retain(|other| **other != *entry);
        entry.processing_end.set(Some(CrossProcessInstant::now()));
        entry.target.set(target);
        *entry.target_selector.borrow_mut() = target.map(selector).unwrap_or_default();
    }

    /// <https://w3c.github.io/event-timing/#flush-event-timing-entries>: the entries that are
    /// complete now that the page was drawn, or had nothing to draw, at `time`.
    pub(crate) fn take_ready(
        &mut self,
        time: CrossProcessInstant,
        drawn: bool,
    ) -> Vec<DomRoot<PerformanceEventTiming>> {
        for entry in &self.pending {
            if self.active.iter().any(|active| **active == **entry) {
                break;
            }
            if entry.render_time.get().is_none() {
                entry.render_time.set(Some(time));
                entry.drawn.set(drawn);
            }
        }
        let ready = self
            .pending
            .iter()
            .take_while(|entry| {
                entry.render_time.get().is_some() && entry.interaction_id.get().is_some()
            })
            .count();
        self.pending
            .drain(..ready)
            .map(|entry| entry.as_rooted())
            .collect()
    }

    /// <https://w3c.github.io/event-timing/#reset-event-timing-interaction-state>
    pub(crate) fn reset(&mut self) {
        self.key_interactions.clear();
        self.last_keydown_interaction = 0;
        for (_, entry) in std::mem::take(&mut self.pending_pointerdowns) {
            let id = self.next_interaction_id();
            entry.interaction_id.set(Some(id));
        }
        self.pointer_interactions.clear();
    }

    /// Whether this is the first of the window's interactions.
    /// <https://w3c.github.io/event-timing/#maybe-queue-a-first-input-entry>
    pub(crate) fn is_first_input(&mut self, entry: &PerformanceEventTiming) -> bool {
        if self.has_queued_first_input || entry.InteractionId() == 0 {
            return false;
        }
        self.has_queued_first_input = true;
        true
    }
}

/// The entry of an event about to be dispatched.
pub(crate) fn event_timing_entry(
    cx: &mut JSContext,
    global: &GlobalScope,
    event: &Event,
) -> DomRoot<PerformanceEventTiming> {
    PerformanceEventTiming::new(cx, global, event, CrossProcessInstant::now())
}

/// The first interaction's own entry.
pub(crate) fn first_input_entry(
    cx: &mut JSContext,
    global: &GlobalScope,
    entry: &PerformanceEventTiming,
) -> DomRoot<PerformanceEventTiming> {
    entry.as_first_input(cx, global)
}

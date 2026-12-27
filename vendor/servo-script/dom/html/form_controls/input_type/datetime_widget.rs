/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: the inside of a date, time or datetime-local field, as in Firefox:
//! its day, month, year, hours and minutes, each typed or moved by itself, in the order of the
//! person's language, and a button that opens the calendar. Upstream has a text field, empty
//! until one guesses that it wants "2026-12-25". Where the language counts the hours up to 12,
//! morning or afternoon is a part too.

use std::cell::{Cell, Ref};

use app_units::Au;
use embedder_traits::{EmbedderControlRequest, InputMethodRequest, InputMethodType};
use html5ever::local_name;
use js::context::JSContext;
use keyboard_types::{Key, Modifiers, NamedKey};
use script_bindings::cell::DomRefCell;
use script_bindings::codegen::GenericBindings::CharacterDataBinding::CharacterDataMethods;
use script_bindings::codegen::GenericBindings::HTMLInputElementBinding::HTMLInputElementMethods;
use script_bindings::codegen::GenericBindings::NodeBinding::NodeMethods;
use script_bindings::inheritance::Castable;
use script_bindings::root::{Dom, DomRoot};
use script_bindings::str::DOMString;
use time::OffsetDateTime;

use crate::dom::bindings::codegen::Bindings::EventBinding::EventMethods;
use crate::dom::bindings::refcounted::Trusted;
use crate::dom::bindings::reflector::DomGlobal;
use crate::dom::characterdata::CharacterData;
use crate::dom::document_embedder_controls::ControlElement;
use crate::dom::element::Element;
use crate::dom::event::Event;
use crate::dom::html::form_controls::htmlinputelement::HTMLInputElement;
use crate::dom::html::form_controls::input_type::ValueChangeEvents;
use crate::dom::node::{Node, NodeTraits};
use crate::dom::shadowroot::shadowroot::ShadowRoot;
use crate::dom::shadowroot::ua_shadowroot::{SpecificShadowTree, UAShadowRoot};
use crate::dom::text::Text;
use crate::dom::types::{FocusEvent, KeyboardEvent, MouseEvent};

const YEAR: usize = 0;
const MONTH: usize = 1;
const DAY: usize = 2;
const HOUR: usize = 3;
const MINUTE: usize = 4;
const SECOND: usize = 5;
/// Morning (0) or afternoon (1), where hours are counted up to 12.
const PERIOD: usize = 6;

/// Of each part: the least and the most it can be, its digits, and what it shows when empty.
const PARTS: [(u32, u32, usize, &str); 7] = [
    (1, 9999, 4, "yyyy"),
    (1, 12, 2, "mm"),
    (1, 31, 2, "dd"),
    (0, 23, 2, "--"),
    (0, 59, 2, "--"),
    (0, 59, 2, "--"),
    (0, 1, 1, "--"),
];

const BOX_STYLE: &str = "display: flex; align-items: center; height: stretch; \
    position: relative; white-space: nowrap; user-select: none;";
/// The lines are as high as the page says, but no less than normal ones, as in any text field:
/// an empty box beside the parts keeps that room.
const LEAST_HEIGHT_STYLE: &str = "line-height: normal; height: 1lh;";
const EDIT_STYLE: &str = "flex-grow: 1; overflow-x: clip;";
/// With room for the button.
const EDIT_BESIDE_BUTTON_STYLE: &str = "flex-grow: 1; overflow-x: clip; \
    padding-inline-end: calc(min(1em, 16px) + 0.525em);";
const PART_STYLE: &str = "padding: 1px 3px;";
const ACTIVE_PART_STYLE: &str = "padding: 1px 3px; background: rgb(0, 97, 224); color: white;";
const HIDDEN_STYLE: &str = "display: none;";
/// The icons are Firefox's.
const BUTTON_STYLE: &str = "position: absolute; inset-inline-end: 0.3em; inset-block: 0; \
    margin-block: auto; width: min(1em, 16px); height: min(1em, 16px); background: currentcolor; opacity: 0.65; mask: ";
const CALENDAR: &str = "url('data:image/svg+xml,<svg xmlns=\"http://www.w3.org/2000/svg\" \
    viewBox=\"0 0 16 16\" width=\"16\" height=\"16\"><path d=\"M13.5 2H13V1c0-.6-.4-1-1-1s-1 .4-1 \
    1v1H5V1c0-.6-.4-1-1-1S3 .4 3 1v1h-.5C1.1 2 0 3.1 0 4.5v9C0 14.9 1.1 16 2.5 16h11c1.4 0 \
    2.5-1.1 2.5-2.5v-9C16 3.1 14.9 2 13.5 2zm0 12.5h-11c-.6 0-1-.4-1-1V6h13v7.5c0 .6-.4 1-1 \
    1z\"/></svg>') center / contain no-repeat;";
const CLOCK: &str = "url('data:image/svg+xml,<svg xmlns=\"http://www.w3.org/2000/svg\" \
    viewBox=\"0 0 16 16\" width=\"16\" height=\"16\"><path d=\"M7.625 1.75c3.446 0 6.25 2.804 6.25 \
    6.25s-2.804 6.25-6.25 6.25-6.25-2.804-6.25-6.25 2.804-6.25 6.25-6.25m0-1.25a7.5 7.5 0 1 0 \
    0 15 7.5 7.5 0 0 0 0-15z\"/><path d=\"M10.624 10.424a.625.625 0 0 1-.312-.084l-3-1.732L7 \
    8.066l0-3.441a.625.625 0 0 1 1.25 0l0 3.081 2.688 1.552a.626.626 0 0 1-.314 \
    1.166z\"/></svg>') center / contain no-repeat;";

#[derive(JSTraceable, MallocSizeOf, PartialEq)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
pub(crate) struct DateTimeWidget {
    has_date: bool,
    has_time: bool,
    shadow_tree: DomRefCell<Option<DateTimeShadowTree>>,
    #[ignore_malloc_size_of = "plain numbers"]
    /// What each part says, also when they do not make a date yet, and the field has no value.
    /// The hour is the one shown: from 1 to 12 where they are counted so.
    values: Cell<[Option<u32>; 7]>,
    /// The part that keys go to, by its place in the field, while the field has the focus.
    active: Cell<Option<usize>>,
    /// How many digits were typed in it, while more can follow.
    typed: Cell<usize>,
    /// The value being set comes from here.
    is_own_change: Cell<bool>,
}

impl DateTimeWidget {
    pub(crate) fn new(has_date: bool, has_time: bool) -> Self {
        Self {
            has_date,
            has_time,
            shadow_tree: Default::default(),
            values: Default::default(),
            active: Default::default(),
            typed: Default::default(),
            is_own_change: Default::default(),
        }
    }

    pub(crate) fn update_shadow_tree(&self, cx: &mut JSContext, input: &HTMLInputElement) {
        // Any attribute the page changes brings here: what is typed in part stays.
        let value = input.Value();
        if !value.is_empty() && self.typed.get() == 0 && *value.str() != *self.value(input).unwrap_or_default() {
            self.typed.set(0);
            self.values.set([None; 7]);
            self.read(&value.str());
        }
        self.ensure_shadow_tree(cx, input.upcast())
            .update(cx, self, input)
    }

    /// The page, or a form's reset, gave the field a value: what was typed in part goes.
    pub(crate) fn value_was_set(&self) {
        if !self.is_own_change.get() {
            self.typed.set(0);
            self.values.set([None; 7]);
        }
    }

    /// Something is typed, and it is not a date or a time.
    pub(crate) fn is_incomplete(&self) -> bool {
        self.values.get().iter().any(Option::is_some)
    }

    /// Takes the parts that `value` has: a date, a time, or both with a "T" between.
    fn read(&self, value: &str) {
        let mut values = self.values.get();
        let (date, time) = match value.split_once('T') {
            Some((date, time)) => (date, time),
            None if value.contains(':') => ("", value),
            None => (value, ""),
        };
        for (part, text) in date.split('-').enumerate().take(3) {
            values[YEAR + part] = text.parse().ok().or(values[YEAR + part]);
        }
        for (part, text) in time.split(':').enumerate().take(3) {
            let whole = text.split('.').next().unwrap_or_default();
            let Ok(number) = whole.parse::<u32>() else {
                continue;
            };
            if part == 0 && day_periods().is_some() {
                values[HOUR] = Some(if number % 12 == 0 { 12 } else { number % 12 });
                values[PERIOD] = Some(u32::from(number >= 12));
            } else {
                values[HOUR + part] = Some(number);
            }
        }
        self.values.set(values);
    }

    /// What the parts make, if they are all there.
    fn value(&self, input: &HTMLInputElement) -> Option<String> {
        let values = self.values.get();
        let mut value = String::new();
        if self.has_date {
            value = format!("{:04}-{:02}-{:02}", values[YEAR]?, values[MONTH]?, values[DAY]?);
        }
        if self.has_time {
            if self.has_date {
                value.push('T');
            }
            let mut hour = values[HOUR]?;
            if day_periods().is_some() {
                hour = hour % 12 + 12 * values[PERIOD]?;
            }
            value += &format!("{hour:02}:{:02}", values[MINUTE]?);
            if self.shows_seconds(input) {
                value += &format!(":{:02}", values[SECOND]?);
            }
        }
        Some(value)
    }

    fn shows_seconds(&self, input: &HTMLInputElement) -> bool {
        self.has_time &&
            (self.values.get()[SECOND].is_some_and(|seconds| seconds > 0) ||
                input.allowed_value_step().is_some_and(|step| step % 60_000.0 != 0.0))
    }

    /// The parts in the order they have in the field, and what is between them.
    fn layout(&self) -> (Vec<usize>, &'static str) {
        let (date, separator) = date_order();
        let mut parts = Vec::new();
        if self.has_date {
            parts.extend(date);
        }
        if self.has_time {
            let periods = day_periods();
            parts.extend(periods.filter(|(_, is_first)| *is_first).map(|_| PERIOD));
            parts.extend([HOUR, MINUTE, SECOND]);
            parts.extend(periods.filter(|(_, is_first)| !*is_first).map(|_| PERIOD));
        }
        (parts, separator)
    }

    fn shown_parts(&self, input: &HTMLInputElement) -> Vec<usize> {
        let mut parts = self.layout().0;
        if !self.shows_seconds(input) {
            parts.retain(|part| *part != SECOND);
        }
        parts
    }

    /// The parts changed: the field has the value they make, or none.
    fn commit(&self, cx: &mut JSContext, input: &HTMLInputElement) -> ValueChangeEvents {
        let value = self.value(input).unwrap_or_default();
        self.is_own_change.set(true);
        let events = input.set_value_by_user(cx, value.into());
        self.is_own_change.set(false);
        events
    }

    /// What the person chose in the calendar, or in the list of times.
    pub(crate) fn picked(
        &self,
        cx: &mut JSContext,
        input: &HTMLInputElement,
        value: &str,
    ) -> ValueChangeEvents {
        if value.is_empty() {
            self.values.set([None; 7]);
        }
        self.typed.set(0);
        self.read(value);
        self.commit(cx, input)
    }

    /// The app draws the calendar (crate::date_picker): it hears of it as of a keyboard for
    /// dates, whose text is the value, the least and the most it can be, a line each, and how the
    /// field writes a time of the morning and one of the afternoon: "{} AM", or "" where hours
    /// are counted up to 24.
    pub(crate) fn show_picker(&self, cx: &mut JSContext, input: &HTMLInputElement) {
        let window = input.owner_window();
        crate::date_picker::ask(
            window.webview_id(),
            Trusted::new(input),
            input.owner_global().task_manager().user_interaction_task_source().to_sendable(),
        );
        let input_method_type = match (self.has_date, self.has_time) {
            (true, true) => InputMethodType::DatetimeLocal,
            (true, false) => InputMethodType::Date,
            _ => InputMethodType::Time,
        };
        let [morning, afternoon] = day_periods().map_or_else(Default::default, |(names, is_first)| {
            names.map(|name| if is_first { format!("{name} {{}}") } else { format!("{{}} {name}") })
        });
        input.owner_document().embedder_controls().show_embedder_control(
            cx,
            ControlElement::Ime(Dom::from_ref(input.upcast())),
            EmbedderControlRequest::InputMethod(InputMethodRequest {
                input_method_type,
                text: format!(
                    "{}\n{}\n{}\n{morning}\n{afternoon}",
                    input.Value(),
                    input.Min(),
                    input.Max()
                ),
                insertion_point: None,
                multiline: false,
                allow_virtual_keyboard: true,
            }),
            None,
        );
    }

    pub(crate) fn handle_event(
        &self,
        cx: &mut JSContext,
        input: &HTMLInputElement,
        event: &Event,
    ) -> ValueChangeEvents {
        let event_type = event.type_();
        if !event.IsTrusted() {
            return ValueChangeEvents::empty();
        }
        if event.is::<FocusEvent>() {
            match &*event_type {
                "focus" if self.active.get().is_none() => self.active.set(Some(0)),
                "blur" => self.active.set(None),
                _ => return ValueChangeEvents::empty(),
            }
            if self.typed.replace(0) > 0 {
                return self.commit(cx, input);
            }
            self.redraw(cx, input);
            return ValueChangeEvents::empty();
        }
        if !input.is_mutable() {
            return ValueChangeEvents::empty();
        }
        if let Some(event) = event.downcast::<KeyboardEvent>() {
            if &*event_type == "keydown" {
                return self.handle_key(cx, input, event);
            }
        } else if let Some(event) = event.downcast::<MouseEvent>() {
            match (&*event_type, self.is_on_button(event)) {
                ("mousedown", false) => {
                    if let Some(part) = self.part_near(event) {
                        self.active.set(Some(part));
                        if self.typed.replace(0) > 0 {
                            return self.commit(cx, input);
                        }
                        self.redraw(cx, input);
                    }
                },
                ("click", true) => self.show_picker(cx, input),
                _ => {},
            }
        }
        ValueChangeEvents::empty()
    }

    fn redraw(&self, cx: &mut JSContext, input: &HTMLInputElement) {
        self.ensure_shadow_tree(cx, input.upcast())
            .update(cx, self, input)
    }

    fn is_on_button(&self, event: &MouseEvent) -> bool {
        self.shadow_tree
            .borrow()
            .as_ref()
            .and_then(|tree| tree.button.upcast::<Node>().border_box_without_reflow())
            .is_some_and(|area| area.contains(event.client_point().map(Au::from_px)))
    }

    /// The place in the field of the part nearest to the pointer.
    fn part_near(&self, event: &MouseEvent) -> Option<usize> {
        let x = event.client_point().map(Au::from_px).x;
        let tree = self.shadow_tree.borrow();
        let shown = tree.as_ref()?.parts.iter().filter(|part| part.is_shown.get());
        let distances = shown.enumerate().filter_map(|(at, part)| {
            let area = part.element.upcast::<Node>().border_box_without_reflow()?;
            Some((at, (area.min_x() - x).max(x - area.max_x())))
        });
        distances.min_by_key(|(_, distance)| *distance).map(|(at, _)| at)
    }

    fn handle_key(
        &self,
        cx: &mut JSContext,
        input: &HTMLInputElement,
        event: &KeyboardEvent,
    ) -> ValueChangeEvents {
        let shown = self.shown_parts(input);
        let Some(at) = self.active.get().map(|at| at.min(shown.len() - 1)) else {
            return ValueChangeEvents::empty();
        };
        let (part, modifiers) = (shown[at], event.modifiers());
        let (least, most, digits, _) = PARTS[part];
        let is_hour_of_12 = part == HOUR && day_periods().is_some();
        let (least, most) = if is_hour_of_12 { (1, 12) } else { (least, most) };
        let key = event.key();
        let opens_picker = match &key {
            Key::Named(NamedKey::F4) => true,
            Key::Named(NamedKey::ArrowDown | NamedKey::ArrowUp) => modifiers == Modifiers::ALT,
            Key::Character(text) => text == " " && modifiers.is_empty(),
            _ => false,
        };
        if !opens_picker && !modifiers.difference(Modifiers::SHIFT).is_empty() {
            return ValueChangeEvents::empty();
        }

        let mut values = self.values.get();
        let mut next = at;
        let mut is_change = false;
        match &key {
            _ if opens_picker => self.show_picker(cx, input),
            Key::Named(NamedKey::ArrowLeft) => next = at.saturating_sub(1),
            Key::Named(NamedKey::ArrowRight) => next = (at + 1).min(shown.len() - 1),
            // From one part to the next, and then out of the field as usual.
            Key::Named(NamedKey::Tab) => {
                let to = if modifiers.contains(Modifiers::SHIFT) {
                    at.checked_sub(1)
                } else {
                    Some(at + 1).filter(|to| *to < shown.len())
                };
                match to {
                    Some(to) => next = to,
                    None => return ValueChangeEvents::empty(),
                }
            },
            Key::Named(step @ (NamedKey::ArrowUp | NamedKey::ArrowDown)) => {
                let up = *step == NamedKey::ArrowUp;
                // An empty part starts from now, as it does in Firefox.
                let value = values[part].unwrap_or_else(|| now(part));
                let value = if up {
                    if value >= most { least } else { value + 1 }
                } else {
                    if value <= least { most } else { value - 1 }
                };
                values[part] = Some(value);
                if is_hour_of_12 {
                    set_hour_of_12(&mut values, value, false);
                }
                self.typed.set(0);
                is_change = true;
            },
            Key::Named(NamedKey::Backspace | NamedKey::Delete) => {
                values[part] = None;
                self.typed.set(0);
                is_change = true;
            },
            Key::Character(text) if part == PERIOD => {
                match &**text {
                    "a" | "A" => values[PERIOD] = Some(0),
                    "p" | "P" => values[PERIOD] = Some(1),
                    _ => return ValueChangeEvents::empty(),
                }
                is_change = true;
            },
            Key::Character(text) => match text.parse::<u32>() {
                Ok(digit) if text.len() == 1 => {
                    // Where hours are counted up to 12, "15" is three in the afternoon.
                    let most = if part == HOUR { PARTS[HOUR].1 } else { most };
                    let typed = self.typed.get() + 1;
                    let so_far = values[part].filter(|_| typed > 1).unwrap_or(0) * 10 + digit;
                    // Whether nothing more can follow: "34" is then the 31st, and "00" the 1st.
                    // Until then the field keeps the value it has, as it does in Firefox.
                    is_change = typed == digits || so_far * 10 > most;
                    if is_hour_of_12 {
                        set_hour_of_12(&mut values, so_far, typed == digits);
                    } else {
                        values[part] =
                            Some(if is_change { so_far.clamp(least, most) } else { so_far });
                    }
                    self.typed.set(if is_change { 0 } else { typed });
                    if is_change {
                        next = (at + 1).min(shown.len() - 1);
                    }
                },
                _ if matches!(&**text, "/" | "." | "-" | ":" | ",") && self.typed.get() > 0 => {
                    next = (at + 1).min(shown.len() - 1);
                },
                _ => return ValueChangeEvents::empty(),
            },
            _ => return ValueChangeEvents::empty(),
        }
        event.upcast::<Event>().mark_as_handled();
        if next != at {
            is_change |= self.typed.replace(0) > 0;
        }
        self.active.set(Some(next));
        self.values.set(values);
        if is_change {
            self.commit(cx, input)
        } else {
            self.redraw(cx, input);
            ValueChangeEvents::empty()
        }
    }
}

/// Puts `hour`, typed or stepped, in a field that counts up to 12, with the morning or the
/// afternoon it makes, as Firefox does.
fn set_hour_of_12(values: &mut [Option<u32>; 7], hour: u32, has_two_digits: bool) {
    let (hour, period) = match hour {
        0 if has_two_digits => (12, Some(0)),
        12 => (12, Some(1)),
        0..12 => (hour, values[PERIOD].or(Some(0))),
        13..24 => (hour % 12, Some(1)),
        _ => (hour / 10, values[PERIOD]),
    };
    values[HOUR] = Some(hour);
    values[PERIOD] = period;
}

/// What a part says at this moment.
fn now(part: usize) -> u32 {
    let now = OffsetDateTime::now_local().unwrap_or_else(|_| OffsetDateTime::now_utc());
    match part {
        YEAR => now.year() as u32,
        MONTH => u8::from(now.month()).into(),
        DAY => now.day().into(),
        HOUR if day_periods().is_some() => (u32::from(now.hour()) + 11) % 12 + 1,
        HOUR => now.hour().into(),
        MINUTE => now.minute().into(),
        SECOND => now.second().into(),
        // An empty morning or afternoon becomes a morning, whichever arrow is pressed.
        _ => 1,
    }
}

/// The person's language and its region, or "", in lower case.
fn language() -> (String, String) {
    let language = crate::dom::navigatorinfo::Language();
    let language = language.str().to_ascii_lowercase();
    let (base, region) = language.split_once(['-', '_']).unwrap_or((&language, ""));
    (base.to_owned(), region.to_owned())
}

/// Where the person's language counts the hours up to 12, what it calls morning and afternoon,
/// and whether that comes before the hour. The languages and the names are the ones
/// Firefox has from Unicode's data.
fn day_periods() -> Option<([&'static str; 2], bool)> {
    let (base, region) = language();
    let names = match (&*base, &*region) {
        ("en", "" | "us" | "ph" | "bd" | "ae" | "sa") => ["AM", "PM"],
        ("en", "au" | "in" | "nz" | "sg" | "hk" | "my" | "pk" | "gh" | "jm" | "tt") => ["am", "pm"],
        ("en", "ca") | ("es", "mx" | "us" | "419") => ["a.m.", "p.m."],
        (
            "es",
            "co" | "ar" | "cl" | "pe" | "ve" | "do" | "pr" | "pa" | "ec" | "uy" | "cr" | "gt",
        ) => ["a.\u{a0}m.", "p.\u{a0}m."],
        ("ar", region) if region != "ma" => ["ص", "م"],
        ("hi", _) => ["am", "pm"],
        ("bn" | "ta" | "te" | "mr" | "gu" | "kn" | "ml" | "pa" | "ur" | "fil" | "tl" | "km", _) => {
            ["AM", "PM"]
        },
        ("ko", _) => return Some((["오전", "오후"], true)),
        ("zh", region) if ["tw", "hk", "mo", "sg", "hant"].iter().any(|r| region.starts_with(r)) => {
            return Some((["上午", "下午"], true));
        },
        ("ms", _) => ["PG", "PTG"],
        ("sq", _) => ["p.d.", "m.d."],
        ("el", _) => ["π.μ.", "μ.μ."],
        _ => return None,
    };
    Some((names, false))
}

/// The order of a date in the person's language, and what is between its parts.
fn date_order() -> ([usize; 3], &'static str) {
    let (base, region) = language();
    match (&*base, &*region) {
        ("en", "" | "us" | "ph") => ([MONTH, DAY, YEAR], "/"),
        ("zh" | "ja", _) => ([YEAR, MONTH, DAY], "/"),
        ("en" | "fr", "ca") | ("sv" | "lt", _) => ([YEAR, MONTH, DAY], "-"),
        ("ko" | "hu", _) => ([YEAR, MONTH, DAY], "."),
        ("nl", _) => ([DAY, MONTH, YEAR], "-"),
        (
            "de" | "ru" | "uk" | "be" | "pl" | "cs" | "sk" | "sl" | "hr" | "sr" | "bg" | "ro" |
            "tr" | "fi" | "et" | "lv" | "da" | "nb" | "nn" | "no" | "is",
            _,
        ) => ([DAY, MONTH, YEAR], "."),
        _ => ([DAY, MONTH, YEAR], "/"),
    }
}

/// One part of the field: which it is (as in [`PARTS`]), and where it is.
#[derive(JSTraceable, MallocSizeOf, PartialEq)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
struct DateTimePart {
    part: usize,
    element: Dom<Element>,
    text: Dom<Text>,
    is_shown: Cell<bool>,
}

#[derive(JSTraceable, MallocSizeOf, PartialEq)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
pub(crate) struct DateTimeShadowTree {
    edit: Dom<Element>,
    parts: Vec<DateTimePart>,
    before_seconds: Option<Dom<Element>>,
    button: Dom<Element>,
}

impl DateTimeShadowTree {
    fn new(cx: &mut JSContext, shadow_root: &Node, widget: &DateTimeWidget) -> Self {
        Node::replace_all(cx, None, shadow_root);
        let document = shadow_root.owner_document();
        let mut element = |cx: &mut JSContext, parent: &Node, name, style: &str| {
            let element = Self::create_element_in_ua_shadowroot(cx, &document, name);
            element.set_string_attribute(cx, &local_name!("style"), style.into());
            parent.AppendChild(cx, element.upcast::<Node>()).unwrap();
            element
        };
        let field = element(cx, shadow_root, local_name!("div"), BOX_STYLE);
        let edit = element(cx, field.upcast(), local_name!("div"), EDIT_STYLE);

        let (order, separator) = widget.layout();
        let mut parts = Vec::new();
        let mut before_seconds = None;
        for (at, part) in order.iter().copied().enumerate() {
            if at > 0 {
                let before = order[at - 1];
                let between = match part {
                    HOUR if before == PERIOD => " ",
                    HOUR => ", ",
                    PERIOD if before != DAY && before != YEAR => " ",
                    PERIOD => ", ",
                    MINUTE | SECOND => ":",
                    _ => separator,
                };
                let holder = element(cx, edit.upcast(), local_name!("span"), "white-space: pre;");
                let text = Text::new(cx, between.into(), &document);
                holder.upcast::<Node>().AppendChild(cx, text.upcast()).unwrap();
                if part == SECOND {
                    before_seconds = Some(holder.as_traced());
                }
            }
            let holder = element(cx, edit.upcast(), local_name!("span"), PART_STYLE);
            let text = Text::new(cx, PARTS[part].3.into(), &document);
            holder.upcast::<Node>().AppendChild(cx, text.upcast()).unwrap();
            parts.push(DateTimePart {
                part,
                element: holder.as_traced(),
                text: text.as_traced(),
                is_shown: Cell::new(true),
            });
        }
        element(cx, field.upcast(), local_name!("div"), LEAST_HEIGHT_STYLE);
        let button = element(cx, field.upcast(), local_name!("div"), HIDDEN_STYLE);
        Self {
            edit: edit.as_traced(),
            parts,
            before_seconds,
            button: button.as_traced(),
        }
    }
}

impl SpecificShadowTree<HTMLInputElement, DateTimeWidget> for DateTimeShadowTree {
    fn update(&self, cx: &mut JSContext, widget: &DateTimeWidget, input: &HTMLInputElement) {
        let is_mutable = input.is_mutable();
        let active = widget.active.get().filter(|_| is_mutable);
        let hides_seconds = widget.has_time && !widget.shows_seconds(input);
        let mut set_style = |cx: &mut JSContext, element: &Element, style: &str| {
            let name = local_name!("style");
            if *element.get_string_attribute(&name).str() != *style {
                element.set_string_attribute(cx, &name, style.into());
            }
        };
        for part in &self.parts {
            part.is_shown.set(!hides_seconds || part.part != SECOND);
        }
        let hidden = self.parts.iter().position(|part| !part.is_shown.get());
        for (at, shown) in self.parts.iter().enumerate() {
            // Its place among the parts one sees.
            let at = at - usize::from(hidden.is_some_and(|hidden| hidden < at));
            let (_, _, digits, empty) = PARTS[shown.part];
            let text = match widget.values.get()[shown.part] {
                Some(value) if shown.part == PERIOD => {
                    day_periods().map(|(names, _)| names[value.min(1) as usize]).unwrap_or(empty).to_owned()
                },
                Some(value) => format!("{value:0digits$}"),
                None => empty.to_owned(),
            };
            let data = shown.text.upcast::<CharacterData>();
            if *data.Data().str() != *text {
                data.SetData(cx, text.into());
            }
            let style = if !shown.is_shown.get() {
                HIDDEN_STYLE
            } else if active == Some(at) {
                ACTIVE_PART_STYLE
            } else {
                PART_STYLE
            };
            set_style(cx, &shown.element, style);
        }
        if let Some(separator) = &self.before_seconds {
            set_style(cx, separator, if hides_seconds { HIDDEN_STYLE } else { "white-space: pre;" });
        }
        // As in Firefox, no button where nothing can be chosen.
        let icon = if widget.has_date { CALENDAR } else { CLOCK };
        let button = if is_mutable { &format!("{BUTTON_STYLE}{icon}") } else { HIDDEN_STYLE };
        set_style(cx, &self.button, button);
        let edit = if is_mutable { EDIT_BESIDE_BUTTON_STYLE } else { EDIT_STYLE };
        set_style(cx, &self.edit, edit);
    }
}

impl UAShadowRoot<DateTimeShadowTree> for DateTimeWidget {
    fn store_for_shadow_tree(&self, cx: &mut JSContext, shadow_root: DomRoot<ShadowRoot>) {
        let tree = DateTimeShadowTree::new(cx, shadow_root.upcast(), self);
        *self.shadow_tree.safe_borrow_mut(cx.no_gc()) = Some(tree);
    }

    fn borrow_for_shadow_tree(&self) -> Ref<'_, Option<DateTimeShadowTree>> {
        self.shadow_tree.borrow()
    }
}

/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */
use std::cell::Cell;
use std::time::{Duration, Instant};

use app_units::Au;
use embedder_traits::MouseButton;
use html5ever::{QualName, local_name, ns};
use js::context::JSContext;
use keyboard_types::{Key, NamedKey};
use script_bindings::cell::DomRefCell;
use script_bindings::codegen::GenericBindings::HTMLInputElementBinding::HTMLInputElementMethods;
use script_bindings::codegen::GenericBindings::NodeBinding::NodeMethods;
use script_bindings::domstring::parse_floating_point_number;
use script_bindings::inheritance::Castable;
use script_bindings::root::DomRoot;
use style::selector_parser::PseudoElement;

use crate::dom::bindings::codegen::Bindings::ElementBinding::ElementMethods;
use crate::dom::bindings::codegen::Bindings::EventBinding::EventMethods;
use crate::dom::bindings::codegen::Bindings::MouseEventBinding::MouseEventMethods;
use crate::dom::bindings::codegen::Bindings::PointerEventBinding::PointerEventMethods;
use crate::dom::bindings::refcounted::Trusted;
use crate::dom::bindings::reflector::DomGlobal;
use crate::dom::bindings::root::MutNullableDom;
use crate::dom::bindings::str::DOMString;
use crate::dom::element::{CustomElementCreationMode, Element, ElementCreator};
use crate::dom::event::Event;
use crate::dom::html::form_controls::htmlinputelement::HTMLInputElement;
use crate::dom::html::form_controls::input_type::text_input_widget::TextInputWidget;
use crate::dom::html::form_controls::input_type::{SpecificInputType, ValueChangeEvents};
use crate::dom::htmlformelement::HTMLFormElement;
use crate::dom::node::{Node, NodeTraits, UnbindContext};
use crate::dom::types::{FocusEvent, KeyboardEvent, MouseEvent, PointerEvent};

/// The arrows of local patch, as Firefox draws them.
const ARROWS_STYLE: &str = "height: 100%; background: ButtonBorder; \
    mask: url('data:image/svg+xml,<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"18\" \
    height=\"18\"><path d=\"M5.5 6.5 9 3.5 12.5 6.5M5.5 11.5 9 14.5 12.5 11.5\" fill=\"none\" \
    stroke=\"black\" stroke-width=\"1.4\"/></svg>') no-repeat;";

/// Firefox's times, in milliseconds: how long an arrow is held before it repeats, and how often
/// it then does (local patch).
const REPEAT_AFTER: i64 = 250;
const REPEAT_EVERY: i64 = if cfg!(target_os = "macos") { 25 } else { 50 };

/// A repeat that comes later than this after its time waits for what else there is to hear.
const LATE: Duration = Duration::from_millis(30);

#[derive(Default, JSTraceable, MallocSizeOf, PartialEq)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
pub(crate) struct NumberInputType {
    text_input_widget: DomRefCell<TextInputWidget>,
    /// local patch: the two arrows that step the value.
    arrows: MutNullableDom<Element>,
    /// local patch: whether the arrow being held is the one up.
    held: Cell<Option<bool>>,
    /// How many times an arrow was pressed: a repeat that waits is of one of them.
    presses: Cell<u32>,
    /// When the repeat that waits is to come.
    #[ignore_malloc_size_of = "a time"]
    due: Cell<Option<Instant>>,
    /// The value when it was pressed: `change` comes when it is let go, if the value is another.
    value_when_pressed: DomRefCell<String>,
}

impl NumberInputType {
    /// Whether the pointer is on the arrow up, or on the one down; `None` when on neither.
    fn arrow_at(&self, event: &MouseEvent) -> Option<bool> {
        let area = self.arrows.get()?.upcast::<Node>().border_box_without_reflow()?;
        let point = event.client_point().map(Au::from_px);
        area.contains(point).then(|| point.y - area.min_y() < area.max_y() - point.y)
    }

    /// An arrow goes down: one step now, and more while it is held (local patch).
    fn press(&self, cx: &mut JSContext, input: &HTMLInputElement, is_up: bool) -> ValueChangeEvents {
        self.held.set(Some(is_up));
        self.presses.set(self.presses.get().wrapping_add(1));
        *self.value_when_pressed.safe_borrow_mut(cx.no_gc()) = input.Value().str().to_owned();
        self.repeat_in(input, REPEAT_AFTER);
        input.step_by_user(cx, is_up) - ValueChangeEvents::Change
    }

    fn repeat_in(&self, input: &HTMLInputElement, milliseconds: i64) {
        let press = self.presses.get();
        self.due
            .set(Some(Instant::now() + Duration::from_millis(milliseconds as u64)));
        let held = Trusted::new(input);
        input.owner_global().run_steps_after_a_timeout(
            DOMString::from("number arrows"),
            milliseconds,
            move |cx, _| held.root().repeat_number_arrow(cx, press),
        );
    }

    /// The time to repeat the step came, if the arrow is still held since that `press`.
    pub(crate) fn repeat(
        &self,
        cx: &mut JSContext,
        input: &HTMLInputElement,
        press: u32,
    ) -> ValueChangeEvents {
        let Some(is_up) = self.held.get().filter(|_| press == self.presses.get()) else {
            return ValueChangeEvents::empty();
        };
        if !input.is_mutable() {
            return self.let_go(input);
        }
        // The page was busy, and the pointer may have let go meanwhile: that it hears first.
        if self.due.take().is_some_and(|due| due.elapsed() > LATE) {
            self.repeat_in(input, 1);
            self.due.set(None);
            return ValueChangeEvents::empty();
        }
        self.repeat_in(input, REPEAT_EVERY);
        input.step_by_user(cx, is_up) - ValueChangeEvents::Change
    }

    fn let_go(&self, input: &HTMLInputElement) -> ValueChangeEvents {
        if self.held.take().is_none() || *input.Value().str() == **self.value_when_pressed.borrow() {
            return ValueChangeEvents::empty();
        }
        ValueChangeEvents::Change
    }

    /// The pointer that holds an arrow, wherever it goes: over the other arrow the steps go the
    /// other way, and off both they end.
    fn follow_pointer(&self, input: &HTMLInputElement, event: &PointerEvent) -> ValueChangeEvents {
        let mouse = event.upcast::<MouseEvent>();
        match &*event.upcast::<Event>().type_() {
            "pointerdown" => {
                if event.IsPrimary() &&
                    mouse.button() == MouseButton::Primary &&
                    self.arrow_at(mouse).is_some()
                {
                    let _ = input.upcast::<Element>().SetPointerCapture(event.PointerId());
                }
            },
            "pointermove" if self.held.get().is_some() => match self.arrow_at(mouse) {
                Some(is_up) => self.held.set(Some(is_up)),
                None => return self.let_go(input),
            },
            "pointerup" | "pointercancel" | "lostpointercapture" => return self.let_go(input),
            _ => {},
        }
        ValueChangeEvents::empty()
    }
}

impl SpecificInputType for NumberInputType {
    fn text_input_widget(&self) -> Option<&DomRefCell<TextInputWidget>> {
        Some(&self.text_input_widget)
    }

    fn sanitize_value(&self, _input: &HTMLInputElement, value: &mut DOMString) {
        if !value.is_valid_floating_point_number_string() {
            value.clear();
        }
        // Spec says that user agent "may" round the value
        // when it's suffering a step mismatch, but WPT tests
        // want it unrounded, and this matches other browser
        // behavior (typing an unrounded number into an
        // integer field box and pressing enter generally keeps
        // the number intact but makes the input box :invalid)
    }

    /// <https://html.spec.whatwg.org/multipage/#number-state-(type=number):concept-input-value-string-number>
    fn convert_string_to_number(&self, input: &str) -> Option<f64> {
        parse_floating_point_number(input)
    }

    /// <https://html.spec.whatwg.org/multipage/#number-state-(type=number):concept-input-value-string-number>
    fn convert_number_to_string(&self, input: f64) -> Option<DOMString> {
        let mut value = DOMString::from(input.to_string());
        value.set_best_representation_of_the_floating_point_number();
        Some(value)
    }

    /// <https://html.spec.whatwg.org/multipage/#number-state-(type=number):suffering-from-bad-input>
    fn suffers_from_bad_input(&self, value: &DOMString) -> bool {
        !value.is_valid_floating_point_number_string()
    }

    fn update_shadow_tree(&self, cx: &mut JSContext, input: &HTMLInputElement) {
        self.text_input_widget
            .borrow()
            .update_shadow_tree(cx, input);

        // local patch
        if self.arrows.get().is_none() &&
            let Some(container) = self.text_input_widget.borrow().inner_container()
        {
            let document = input.owner_document();
            let mut create = |parent: &Element| {
                let element = Element::create(
                    cx,
                    QualName::new(None, ns!(html), local_name!("div")),
                    None,
                    &document,
                    ElementCreator::ScriptCreated,
                    CustomElementCreationMode::Asynchronous,
                    None,
                );
                let _ = parent.upcast::<Node>().AppendChild(cx, element.upcast());
                element
            };
            let arrows = create(&container);
            let drawing = create(&arrows);
            arrows
                .upcast::<Node>()
                .set_implemented_pseudo_element(PseudoElement::ServoNumberArrows);
            drawing.set_string_attribute(cx, &local_name!("style"), ARROWS_STYLE.into());
            self.arrows.set(Some(&*arrows));
        }
    }

    /// local patch: the arrows, and the keys that do the same.
    fn handle_event(
        &self,
        cx: &mut JSContext,
        input: &HTMLInputElement,
        event: &Event,
    ) -> ValueChangeEvents {
        if !event.IsTrusted() || !input.is_mutable() {
            return ValueChangeEvents::empty();
        }
        if let Some(event) = event.downcast::<PointerEvent>() {
            return self.follow_pointer(input, event);
        }
        if event.is::<FocusEvent>() && *event.type_() == *"blur" {
            return self.let_go(input);
        }
        if let Some(event) = event.downcast::<MouseEvent>() {
            let pressed = (event.Button() == 0 &&
                *event.upcast::<Event>().type_() == *"mousedown")
                .then(|| self.arrow_at(event))
                .flatten();
            return match pressed {
                Some(is_up) => self.press(cx, input, is_up),
                None => ValueChangeEvents::empty(),
            };
        }
        let is_up = if let Some(event) = event.downcast::<KeyboardEvent>() {
            match event.key() {
                Key::Named(NamedKey::ArrowUp) if event.modifiers().is_empty() => Some(true),
                Key::Named(NamedKey::ArrowDown) if event.modifiers().is_empty() => Some(false),
                _ => None,
            }
            .filter(|_| *event.upcast::<Event>().type_() == *"keydown")
        } else {
            None
        };
        match is_up {
            Some(is_up) => input.step_by_user(cx, is_up),
            None => ValueChangeEvents::empty(),
        }
    }

    fn update_placeholder_contents(&self, cx: &mut JSContext, input: &HTMLInputElement) {
        self.text_input_widget
            .borrow()
            .update_placeholder_contents(cx, input)
    }

    fn unbind_from_tree(
        &self,
        _cx: &mut JSContext,
        _input: &HTMLInputElement,
        _form_owner: Option<DomRoot<HTMLFormElement>>,
        _context: &UnbindContext,
    ) {
        self.held.set(None);
    }
}

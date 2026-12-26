/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: an element with `draggable="true"` dragged with the mouse onto another of
//! the same page. Links, pictures and selected text, draggable by themselves elsewhere, are not
//! here, nor is what comes from or goes to other programs.
//!
//! <https://html.spec.whatwg.org/multipage/#drag-and-drop-processing-model>

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use euclid::Point2D;
use js::context::JSContext;
use style_traits::CSSPixel;

use crate::dom::bindings::codegen::Bindings::DataTransferBinding::DataTransferMethods;
use crate::dom::bindings::codegen::Bindings::EventBinding::EventMethods;
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::root::{Dom, DomRoot, MutNullableDom};
use crate::dom::bindings::str::DOMString;
use crate::dom::datatransfer::DataTransfer;
use crate::dom::dragevent::DragEvent;
use crate::dom::element::Element;
use crate::dom::event::Event;
use crate::dom::html::htmlelement::HTMLElement;
use crate::dom::mouseevent::MouseEvent;
use crate::dom::iterators::ShadowIncluding;
use crate::dom::node::Node;
use crate::dom::window::Window;
use crate::drag::drag_data_store::{DragDataStore, Mode};

/// How far the pressed mouse goes before it is a drag, as in Firefox on Linux.
const FAR: f32 = 4.0;

/// (Its cells change while the page's listeners run, so it stays in its place, traced.)
#[derive(JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
pub(crate) struct Dragging {
    source: Dom<Element>,
    #[no_trace]
    pressed_at: Point2D<f32, CSSPixel>,
    /// The data, once the drag has started.
    #[ignore_malloc_size_of = "small"]
    #[no_trace]
    store: RefCell<Option<Rc<RefCell<Option<DragDataStore>>>>>,
    effect_allowed: RefCell<String>,
    target: MutNullableDom<Element>,
    /// What letting go here does: <https://html.spec.whatwg.org/multipage/#current-drag-operation>
    #[ignore_malloc_size_of = "static"]
    operation: Cell<&'static str>,
    /// Where the mouse is.
    mouse: MutNullableDom<MouseEvent>,
}

/// What an event of the drag said back.
struct Answer {
    canceled: bool,
    drop_effect: String,
    effect_allowed: String,
}

impl Dragging {
    /// The drag that may start where the mouse was pressed.
    pub(crate) fn from_pressed(node: &Node, at: Point2D<f32, CSSPixel>) -> Option<Rc<Dragging>> {
        let source = node
            .inclusive_ancestors(ShadowIncluding::Yes)
            .filter_map(DomRoot::downcast::<Element>)
            .find(|element| {
                element.is::<HTMLElement>() &&
                    element
                        .get_attribute_string_value(&"draggable".into())
                        .is_some_and(|value| value.eq_ignore_ascii_case("true"))
            })?;
        Some(Rc::new(Dragging {
            source: Dom::from_ref(&*source),
            pressed_at: at,
            store: Default::default(),
            effect_allowed: RefCell::new("uninitialized".to_owned()),
            target: Default::default(),
            operation: Cell::new("none"),
            mouse: Default::default(),
        }))
    }

    pub(crate) fn source(&self) -> DomRoot<Element> {
        DomRoot::from_ref(&*self.source)
    }

    pub(crate) fn started(&self) -> bool {
        self.store.borrow().is_some()
    }

    /// `event_type` at `target`, its data as open as `mode` says.
    #[expect(clippy::too_many_arguments)]
    fn fire(
        &self,
        cx: &mut JSContext,
        window: &Window,
        event_type: &str,
        target: &Element,
        related_target: Option<&Element>,
        mode: Mode,
        drop_effect: &str,
    ) -> Answer {
        let mouse = self.mouse.get().expect("The mouse has moved");
        let store = self.store.borrow().clone().unwrap_or_default();
        let set_mode = |mode| {
            if let Some(store) = store.borrow_mut().as_mut() {
                store.set_mode(mode);
            }
        };
        let data = DataTransfer::new(cx, window, store.clone());
        // (`effectAllowed` can be written only then.)
        set_mode(Mode::ReadWrite);
        data.SetEffectAllowed(DOMString::from(self.effect_allowed.borrow().as_str()));
        data.SetDropEffect(DOMString::from(drop_effect));
        set_mode(mode);
        let cancelable = !matches!(event_type, "dragleave" | "dragend");
        let event = DragEvent::from_mouse_event(
            cx,
            window,
            event_type.into(),
            cancelable,
            &mouse,
            related_target.map(|element| element.upcast()),
            &data,
        );
        event.upcast::<Event>().fire(cx, target.upcast());
        set_mode(Mode::Protected);
        Answer {
            canceled: event.upcast::<Event>().DefaultPrevented(),
            drop_effect: data.DropEffect().to_string(),
            effect_allowed: data.EffectAllowed().to_string(),
        }
    }

    /// Whether the mouse, pressed and now `at`, has gone far enough to drag.
    pub(crate) fn is_far(&self, at: Point2D<f32, CSSPixel>) -> bool {
        (at - self.pressed_at).length() >= FAR
    }

    /// `false`: the page does not want this drag.
    pub(crate) fn start(&self, cx: &mut JSContext, window: &Window, mouse: &MouseEvent) -> bool {
        self.mouse.set(Some(mouse));
        *self.store.borrow_mut() = Some(Rc::new(RefCell::new(Some(DragDataStore::new()))));
        let source = self.source();
        let answer = self.fire(
            cx, window, "dragstart", &source, None, Mode::ReadWrite, "none");
        *self.effect_allowed.borrow_mut() = answer.effect_allowed;
        !answer.canceled
    }

    /// The drag is over `over` now. `false`: the page has ended it.
    pub(crate) fn over(
        &self,
        cx: &mut JSContext,
        window: &Window,
        over: &Element,
        mouse: &MouseEvent,
    ) -> bool {
        self.mouse.set(Some(mouse));
        let source = self.source();
        let drag = self.fire(cx, window, "drag", &source, None, Mode::Protected, "none");
        if drag.canceled {
            return false;
        }
        let before = self.target.get();
        if before.as_deref() != Some(over) {
            let effect = self.usual_effect();
            self.fire(
                cx, window, "dragenter", over, before.as_deref(), Mode::Protected, effect);
            if let Some(before) = before {
                self.fire(
                    cx, window, "dragleave", &before, Some(over), Mode::Protected, "none");
            }
            self.target.set(Some(over));
        }
        let effect = self.usual_effect();
        let answer = self.fire(
            cx, window, "dragover", over, None, Mode::Protected, effect);
        self.operation.set(if answer.canceled {
            self.allowed(&answer.drop_effect)
        } else {
            "none"
        });
        true
    }

    /// The button is let go (`dropped`), or the drag is given up.
    pub(crate) fn end(&self, cx: &mut JSContext, window: &Window, dropped: bool) {
        let mut operation = "none";
        if let Some(target) = self.target.get() {
            if dropped && self.operation.get() != "none" {
                let answer = self.fire(
                    cx, window, "drop", &target, None, Mode::ReadOnly, self.operation.get());
                operation = if answer.canceled {
                    self.allowed(&answer.drop_effect)
                } else {
                    self.operation.get()
                };
            } else {
                self.fire(
                    cx, window, "dragleave", &target, None, Mode::Protected, "none");
            }
        }
        let source = self.source();
        self.fire(cx, window, "dragend", &source, None, Mode::Protected, operation);
    }

    /// The `dropEffect` that dragenter and dragover begin with.
    fn usual_effect(&self) -> &'static str {
        match self.effect_allowed.borrow().as_str() {
            "none" => "none",
            "link" | "linkMove" => "link",
            "move" => "move",
            _ => "copy",
        }
    }

    /// `drop_effect`, if the source allows it.
    fn allowed(&self, drop_effect: &str) -> &'static str {
        let allowed = self.effect_allowed.borrow().to_ascii_lowercase();
        ["copy", "link", "move"]
            .into_iter()
            .find(|effect| {
                *effect == drop_effect &&
                    (allowed.contains(effect) || matches!(&*allowed, "all" | "uninitialized"))
            })
            .unwrap_or("none")
    }
}

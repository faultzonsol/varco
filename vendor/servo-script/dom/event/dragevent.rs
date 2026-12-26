/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch

use dom_struct::dom_struct;
use js::context::JSContext;
use js::rust::HandleObject;
use script_bindings::reflector::reflect_dom_object_with_proto;
use style::Atom;

use crate::dom::bindings::codegen::Bindings::DragEventBinding::{DragEventInit, DragEventMethods};
use crate::dom::bindings::codegen::Bindings::EventBinding::EventMethods;
use crate::dom::bindings::codegen::Bindings::MouseEventBinding::MouseEventMethods;
use crate::dom::bindings::error::Fallible;
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::root::{Dom, DomRoot};
use crate::dom::bindings::str::DOMString;
use crate::dom::datatransfer::DataTransfer;
use crate::dom::event::{Event, EventBubbles, EventCancelable};
use crate::dom::eventtarget::EventTarget;
use crate::dom::mouseevent::MouseEvent;
use crate::dom::window::Window;

/// <https://html.spec.whatwg.org/multipage/#the-dragevent-interface>
#[dom_struct]
pub(crate) struct DragEvent {
    mouseevent: MouseEvent,
    data_transfer: Option<Dom<DataTransfer>>,
}

impl DragEvent {
    fn new_with_proto(
        cx: &mut JSContext,
        window: &Window,
        proto: Option<HandleObject>,
        data_transfer: Option<&DataTransfer>,
    ) -> DomRoot<DragEvent> {
        reflect_dom_object_with_proto(
            cx,
            Box::new(DragEvent {
                mouseevent: MouseEvent::new_inherited(),
                data_transfer: data_transfer.map(Dom::from_ref),
            }),
            window,
            proto,
        )
    }

    /// The drag event where `mouse` is.
    pub(crate) fn from_mouse_event(
        cx: &mut JSContext,
        window: &Window,
        event_type: Atom,
        cancelable: bool,
        mouse: &MouseEvent,
        related_target: Option<&EventTarget>,
        data_transfer: &DataTransfer,
    ) -> DomRoot<DragEvent> {
        let event = Self::new_with_proto(cx, window, None, Some(data_transfer));
        mouse.copy_into(
            &event.mouseevent,
            event_type,
            EventBubbles::Bubbles,
            EventCancelable::from(cancelable),
            related_target,
        );
        event.upcast::<Event>().set_composed(true);
        event
    }
}

impl DragEventMethods<crate::DomTypeHolder> for DragEvent {
    /// <https://html.spec.whatwg.org/multipage/#the-dragevent-interface>
    fn Constructor(
        cx: &mut JSContext,
        window: &Window,
        proto: Option<HandleObject>,
        event_type: DOMString,
        init: &DragEventInit,
    ) -> Fallible<DomRoot<DragEvent>> {
        let mouse = MouseEvent::Constructor(cx, window, None, event_type.clone(), &init.parent)?;
        let event = Self::new_with_proto(cx, window, proto, init.dataTransfer.as_deref());
        let plain = mouse.upcast::<Event>();
        mouse.copy_into(
            &event.mouseevent,
            event_type.into(),
            EventBubbles::from(plain.Bubbles()),
            EventCancelable::from(plain.Cancelable()),
            init.parent.relatedTarget.as_deref(),
        );
        event.upcast::<Event>().set_composed(plain.Composed());
        Ok(event)
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-dragevent-datatransfer>
    fn GetDataTransfer(&self) -> Option<DomRoot<DataTransfer>> {
        self.data_transfer.as_deref().map(DomRoot::from_ref)
    }

    /// <https://dom.spec.whatwg.org/#dom-event-istrusted>
    fn IsTrusted(&self) -> bool {
        self.mouseevent.IsTrusted()
    }
}

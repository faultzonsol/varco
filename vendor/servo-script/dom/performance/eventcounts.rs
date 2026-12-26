/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use dom_struct::dom_struct;
use indexmap::IndexMap;
use js::context::JSContext;
use script_bindings::cell::DomRefCell;
use script_bindings::like::Maplike;
use script_bindings::reflector::{Reflector, reflect_dom_object};

use super::performanceeventtiming::TIMED_EVENTS;
use crate::dom::bindings::codegen::Bindings::EventCountsBinding::EventCountsMethods;
use crate::dom::bindings::root::DomRoot;
use crate::dom::bindings::str::DOMString;
use crate::dom::globalscope::GlobalScope;
use crate::maplike;

/// <https://w3c.github.io/event-timing/#sec-event-counts>
/// local patch.
#[dom_struct]
pub(crate) struct EventCounts {
    reflector: Reflector,
    #[custom_trace]
    internal: DomRefCell<IndexMap<DOMString, u64>>,
}

impl EventCounts {
    pub(crate) fn new(cx: &mut JSContext, global: &GlobalScope) -> DomRoot<EventCounts> {
        reflect_dom_object(
            cx,
            Box::new(EventCounts {
                reflector: Reflector::new(),
                internal: DomRefCell::new(
                    TIMED_EVENTS
                        .iter()
                        .map(|name| (DOMString::from(*name), 0))
                        .collect(),
                ),
            }),
            global,
        )
    }

    pub(crate) fn add(&self, name: &str) {
        if let Some(count) = self.internal.borrow_mut().get_mut(&DOMString::from(name)) {
            *count += 1;
        }
    }
}

impl EventCountsMethods<crate::DomTypeHolder> for EventCounts {
    fn Size(&self) -> u32 {
        self.internal.borrow().len() as u32
    }
}

impl Maplike for EventCounts {
    type Key = DOMString;
    type Value = u64;

    maplike!(self, internal);
}

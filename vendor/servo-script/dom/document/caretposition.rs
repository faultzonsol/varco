/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch.

use dom_struct::dom_struct;
use js::context::JSContext;
use script_bindings::reflector::{Reflector, reflect_dom_object};

use crate::dom::bindings::codegen::Bindings::CaretPositionBinding::CaretPositionMethods;
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::root::{Dom, DomRoot};
use crate::dom::document::caret::caret_rect;
use crate::dom::domrect::DOMRect;
use crate::dom::node::{Node, NodeTraits};

/// <https://drafts.csswg.org/cssom-view/#caretposition>
#[dom_struct]
pub(crate) struct CaretPosition {
    reflector_: Reflector,
    node: Dom<Node>,
    offset: u32,
}

impl CaretPosition {
    pub(crate) fn new(cx: &mut JSContext, node: &Node, offset: u32) -> DomRoot<CaretPosition> {
        let position = CaretPosition {
            reflector_: Reflector::new(),
            node: Dom::from_ref(node),
            offset,
        };
        reflect_dom_object(cx, Box::new(position), &*node.owner_window())
    }
}

impl CaretPositionMethods<crate::DomTypeHolder> for CaretPosition {
    /// <https://drafts.csswg.org/cssom-view/#dom-caretposition-offsetnode>
    fn GetOffsetNode(&self) -> Option<DomRoot<Node>> {
        Some(DomRoot::from_ref(&self.node))
    }

    /// <https://drafts.csswg.org/cssom-view/#dom-caretposition-offset>
    fn Offset(&self) -> u32 {
        self.offset
    }

    /// <https://drafts.csswg.org/cssom-view/#dom-caretposition-getclientrect>
    fn GetClientRect(&self, cx: &mut JSContext) -> Option<DomRoot<DOMRect>> {
        let rect = caret_rect(cx, &(DomRoot::from_ref(&self.node), self.offset))?;
        let window = self.node.owner_window();
        Some(DOMRect::new(
            cx,
            window.upcast(),
            rect.origin.x.into(),
            rect.origin.y.into(),
            0.,
            rect.size.height.into(),
        ))
    }
}

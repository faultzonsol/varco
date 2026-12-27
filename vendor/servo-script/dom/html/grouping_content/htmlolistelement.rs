/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::rc::Rc;

use dom_struct::dom_struct;
use html5ever::{LocalName, Prefix, local_name};
use js::rust::HandleObject;
use style::attr::parse_integer;

use crate::dom::bindings::codegen::Bindings::HTMLOListElementBinding::HTMLOListElementMethods;
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::root::DomRoot;
use crate::dom::bindings::str::DOMString;
use crate::dom::document::Document;
use crate::dom::element::Element;
use crate::dom::html::htmlelement::HTMLElement;
use crate::dom::node::Node;

#[dom_struct]
pub(crate) struct HTMLOListElement {
    htmlelement: HTMLElement,
}

impl HTMLOListElement {
    fn new_inherited(
        local_name: LocalName,
        prefix: Option<Prefix>,
        document: &Document,
    ) -> HTMLOListElement {
        HTMLOListElement {
            htmlelement: HTMLElement::new_inherited(local_name, prefix, document),
        }
    }

    pub(crate) fn new(
        cx: &mut js::context::JSContext,
        local_name: LocalName,
        prefix: Option<Prefix>,
        document: &Document,
        proto: Option<HandleObject>,
    ) -> DomRoot<HTMLOListElement> {
        Node::reflect_weak_referenceable_node_with_proto(
            cx,
            Rc::new(HTMLOListElement::new_inherited(
                local_name, prefix, document,
            )),
            document,
            proto,
        )
    }
}

impl HTMLOListElementMethods<crate::DomTypeHolder> for HTMLOListElement {
    /// <https://html.spec.whatwg.org/multipage/#dom-ol-start>
    fn Start(&self) -> i32 {
        self.upcast::<Element>()
            .get_attribute_string_value(&local_name!("start"))
            .and_then(|start| parse_integer(start.chars()).ok())
            .unwrap_or(1)
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-ol-start>
    fn SetStart(&self, cx: &mut js::context::JSContext, start: i32) {
        self.upcast::<Element>()
            .set_attribute_text(cx, &local_name!("start"), start.to_string().into());
    }

    // local patch.
    reflect_attributes!(
        Bool Reversed SetReversed "reversed";
        String Type SetType "type";
        Bool Compact SetCompact "compact";
    );
}

/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: `document.all`. Upstream has none, and there
//! `value !== document.all` was false for every undefined value: a
//! widespread sanitizer, which asks it, gave pages a text in place of `undefined`
//! (icons were hidden).

use dom_struct::dom_struct;
use js::context::{JSContext, NoGC};
use script_bindings::reflector::{Reflector, reflect_dom_object};

use crate::dom::bindings::codegen::Bindings::HTMLAllCollectionBinding::HTMLAllCollectionMethods;
use crate::dom::bindings::codegen::Bindings::HTMLCollectionBinding::HTMLCollectionMethods;
use crate::dom::bindings::root::{Dom, DomRoot};
use crate::dom::bindings::str::DOMString;
use crate::dom::element::Element;
use crate::dom::html::htmlcollection::HTMLCollection;
use crate::dom::node::Node;
use crate::dom::window::Window;

/// <https://html.spec.whatwg.org/multipage/#htmlallcollection>
#[dom_struct]
pub(crate) struct HTMLAllCollection {
    reflector_: Reflector,
    elements: Dom<HTMLCollection>,
}

impl HTMLAllCollection {
    pub(crate) fn new(cx: &mut JSContext, window: &Window, root: &Node) -> DomRoot<Self> {
        let elements = HTMLCollection::new_with_filter_fn(cx, window, root, |_, _| true);
        reflect_dom_object(
            cx,
            Box::new(Self {
                reflector_: Reflector::new(),
                elements: Dom::from_ref(&*elements),
            }),
            window,
        )
    }
}

impl HTMLAllCollectionMethods<crate::DomTypeHolder> for HTMLAllCollection {
    /// <https://html.spec.whatwg.org/multipage/#dom-htmlallcollection-length>
    fn Length(&self, cx: &JSContext) -> u32 {
        self.elements.Length(cx)
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-htmlallcollection-item>
    fn Item(&self, cx: &JSContext, name_or_index: Option<DOMString>) -> Option<DomRoot<Element>> {
        let name_or_index = name_or_index?;
        match name_or_index.to_string().parse::<u32>() {
            Ok(index) => self.IndexedGetter(cx, index),
            Err(_) => self.NamedItem(cx, name_or_index),
        }
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-htmlallcollection-nameditem>
    fn NamedItem(&self, cx: &JSContext, name: DOMString) -> Option<DomRoot<Element>> {
        self.elements.NamedItem(cx, name)
    }

    /// <https://html.spec.whatwg.org/multipage/#dom-htmlallcollection-getitem>
    fn IndexedGetter(&self, cx: &JSContext, index: u32) -> Option<DomRoot<Element>> {
        self.elements.IndexedGetter(cx, index)
    }

    // check-tidy: no specs after this line
    fn NamedGetter(&self, cx: &JSContext, name: DOMString) -> Option<DomRoot<Element>> {
        self.elements.NamedGetter(cx, name)
    }

    fn SupportedPropertyNames(&self, no_gc: &NoGC) -> Vec<DOMString> {
        self.elements.SupportedPropertyNames(no_gc)
    }
}

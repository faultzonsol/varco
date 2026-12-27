/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: attributes that name several elements by their ids, and that a page can also
//! give the elements themselves (`ariaLabelledByElements` and the like).
//! <https://html.spec.whatwg.org/multipage/#reflecting-content-attributes-in-idl-attributes:element-2>

use html5ever::{LocalName, ns};
use js::context::JSContext;
use js::conversions::{ConversionResult, FromJSValConvertible};
use js::jsapi::Heap;
use js::jsval::{NullValue, UndefinedValue};
use js::rust::{HandleValue, MutableHandleValue};
use stylo_atoms::Atom;

use crate::dom::bindings::codegen::Bindings::NodeBinding::{GetRootNodeOptions, NodeMethods};
use crate::dom::bindings::error::{Error, ErrorResult};
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::root::{Dom, DomRoot};
use crate::dom::bindings::str::DOMString;
use crate::dom::bindings::utils::to_frozen_array;
use crate::dom::element::Element;
use crate::dom::iterators::ShadowIncluding;
use crate::dom::node::Node;
use crate::dom::raredata::AttrAssociatedElements;

impl Element {
    /// <https://html.spec.whatwg.org/multipage/#attr-associated-elements>
    fn attr_associated_elements(
        &self,
        attr: &LocalName,
    ) -> Option<Vec<DomRoot<Element>>> {
        let given: Option<Vec<DomRoot<Element>>> = self.rare_data().as_ref().and_then(|data| {
            let list = data.explicitly_set_attr_element_lists.get(attr)?;
            Some(list.iter().map(|element| element.as_rooted()).collect())
        });
        if let Some(mut given) = given {
            // Not those that are in a shadow tree this one is not in.
            given.retain(|element| {
                self.upcast::<Node>()
                    .inclusive_ancestors(ShadowIncluding::Yes)
                    .skip(1)
                    .any(|ancestor| ancestor.is_ancestor_of(element.upcast()))
            });
            return Some(given);
        }
        let ids = self.get_attribute_string_value(attr)?;
        let root = self
            .upcast::<Node>()
            .GetRootNode(&GetRootNodeOptions::empty());
        let of_id = |id: &str| {
            let id = Atom::from(id);
            root.traverse_preorder(ShadowIncluding::No)
                .filter_map(DomRoot::downcast::<Element>)
                .find(|element| element.get_id().as_ref() == Some(&id))
        };
        Some(ids.split_ascii_whitespace().filter_map(of_id).collect())
    }

    /// The same array as long as it has the same elements.
    pub(crate) fn get_attr_associated_elements(
        &self,
        cx: &mut JSContext,
        attr: &str,
        mut retval: MutableHandleValue,
    ) {
        let attr = LocalName::from(attr);
        let Some(elements) = self.attr_associated_elements(&attr) else {
            if let Some(data) = self.rare_data_mut().as_mut() {
                data.attr_associated_elements.remove(&attr);
            }
            retval.set(NullValue());
            return;
        };
        if let Some(data) = self.rare_data().as_ref() &&
            let Some(last) = data.attr_associated_elements.get(&attr) &&
            last.elements.len() == elements.len() &&
            last.elements.iter().zip(&elements).all(|(a, b)| **a == **b)
        {
            retval.set(last.array.get());
            return;
        }
        to_frozen_array(cx, elements.as_slice(), retval.reborrow());
        let last = Box::new(AttrAssociatedElements {
            elements: elements.iter().map(|element| Dom::from_ref(&**element)).collect(),
            array: Heap::default(),
        });
        // It has its place in memory now.
        last.array.set(retval.get());
        self.ensure_rare_data(cx.no_gc())
            .attr_associated_elements
            .insert(attr, last);
    }

    pub(crate) fn set_attr_associated_elements(
        &self,
        cx: &mut JSContext,
        attr: &str,
        value: HandleValue,
    ) -> ErrorResult {
        let attr = LocalName::from(attr);
        if value.is_null_or_undefined() {
            if let Some(data) = self.rare_data_mut().as_mut() {
                data.explicitly_set_attr_element_lists.remove(&attr);
            }
            self.remove_attribute(cx, &ns!(), &attr);
            return Ok(());
        }
        let elements = match Vec::<DomRoot<Element>>::from_jsval(cx, value, ()) {
            Ok(ConversionResult::Success(elements)) => elements,
            Ok(ConversionResult::Failure(message)) => {
                return Err(Error::Type(message.into_owned()));
            },
            Err(()) => return Err(Error::JSFailed),
        };
        // This forgets the elements it was given before.
        self.set_string_attribute(cx, &attr, DOMString::new());
        self.ensure_rare_data(cx.no_gc())
            .explicitly_set_attr_element_lists
            .insert(
                attr,
                elements.iter().map(|element| Dom::from_ref(&**element)).collect(),
            );
        Ok(())
    }
}

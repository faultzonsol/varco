/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::rc::Rc;

use dom_struct::dom_struct;
use html5ever::{LocalName, Prefix};
use js::rust::HandleObject;

use crate::dom::bindings::codegen::Bindings::SVGRectElementBinding::SVGRectElementMethods;
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::root::DomRoot;
use crate::dom::document::Document;
use crate::dom::node::Node;
use crate::dom::node::virtualmethods::VirtualMethods;
use crate::dom::svg::svgdata::svg_attributes;
use crate::dom::svg::svggeometryelement::SVGGeometryElement;

#[dom_struct]
pub(crate) struct SVGRectElement {
    svggeometryelement: SVGGeometryElement,
}

impl SVGRectElement {
    fn new_inherited(
        local_name: LocalName,
        prefix: Option<Prefix>,
        document: &Document,
    ) -> SVGRectElement {
        SVGRectElement {
            svggeometryelement: SVGGeometryElement::new_inherited(local_name, prefix, document),
        }
    }

    pub(crate) fn new(
        cx: &mut js::context::JSContext,
        local_name: LocalName,
        prefix: Option<Prefix>,
        document: &Document,
        proto: Option<HandleObject>,
    ) -> DomRoot<SVGRectElement> {
        Node::reflect_weak_referenceable_node_with_proto(
            cx,
            Rc::new(SVGRectElement::new_inherited(local_name, prefix, document)),
            document,
            proto,
        )
    }
}

// local patch: the SVG DOM.
impl SVGRectElementMethods<crate::DomTypeHolder> for SVGRectElement {
    svg_attributes!(
        X, SVGAnimatedLength("x", "0");
        Y, SVGAnimatedLength("y", "0");
        Width, SVGAnimatedLength("width", "0");
        Height, SVGAnimatedLength("height", "0");
        Rx, SVGAnimatedLength("rx", "0");
        Ry, SVGAnimatedLength("ry", "0");
    );
}

impl VirtualMethods for SVGRectElement {
    fn super_type(&self) -> Option<&dyn VirtualMethods> {
        Some(self.upcast::<SVGGeometryElement>() as &dyn VirtualMethods)
    }
}

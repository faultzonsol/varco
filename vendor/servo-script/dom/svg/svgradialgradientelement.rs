/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::rc::Rc;

use dom_struct::dom_struct;
use html5ever::{LocalName, Prefix};
use js::rust::HandleObject;

use crate::dom::bindings::codegen::Bindings::SVGRadialGradientElementBinding::SVGRadialGradientElementMethods;
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::root::DomRoot;
use crate::dom::document::Document;
use crate::dom::node::Node;
use crate::dom::node::virtualmethods::VirtualMethods;
use crate::dom::svg::svgdata::svg_attributes;
use crate::dom::svg::svggradientelement::SVGGradientElement;

#[dom_struct]
pub(crate) struct SVGRadialGradientElement {
    svggradientelement: SVGGradientElement,
}

impl SVGRadialGradientElement {
    fn new_inherited(
        local_name: LocalName,
        prefix: Option<Prefix>,
        document: &Document,
    ) -> SVGRadialGradientElement {
        SVGRadialGradientElement {
            svggradientelement: SVGGradientElement::new_inherited(local_name, prefix, document),
        }
    }

    pub(crate) fn new(
        cx: &mut js::context::JSContext,
        local_name: LocalName,
        prefix: Option<Prefix>,
        document: &Document,
        proto: Option<HandleObject>,
    ) -> DomRoot<SVGRadialGradientElement> {
        Node::reflect_weak_referenceable_node_with_proto(
            cx,
            Rc::new(SVGRadialGradientElement::new_inherited(
                local_name, prefix, document,
            )),
            document,
            proto,
        )
    }
}

// local patch: the SVG DOM.
impl SVGRadialGradientElementMethods<crate::DomTypeHolder> for SVGRadialGradientElement {
    svg_attributes!(
        Cx, SVGAnimatedLength("cx", "50%");
        Cy, SVGAnimatedLength("cy", "50%");
        R, SVGAnimatedLength("r", "50%");
        Fx, SVGAnimatedLength("fx", "50%");
        Fy, SVGAnimatedLength("fy", "50%");
        Fr, SVGAnimatedLength("fr", "0%");
    );
}

impl VirtualMethods for SVGRadialGradientElement {
    fn super_type(&self) -> Option<&dyn VirtualMethods> {
        Some(self.upcast::<SVGGradientElement>() as &dyn VirtualMethods)
    }
}

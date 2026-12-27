/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::rc::Rc;

use dom_struct::dom_struct;
use html5ever::{LocalName, Prefix};
use js::rust::HandleObject;
use stylo_dom::ElementState;

use crate::dom::bindings::codegen::Bindings::SVGPatternElementBinding::SVGPatternElementMethods;
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::root::DomRoot;
use crate::dom::document::Document;
use crate::dom::node::Node;
use crate::dom::node::virtualmethods::VirtualMethods;
use crate::dom::svg::svgdata::{self, svg_attributes};
use crate::dom::svg::svgelement::SVGElement;

#[dom_struct]
pub(crate) struct SVGPatternElement {
    svgelement: SVGElement,
}

impl SVGPatternElement {
    fn new_inherited(
        local_name: LocalName,
        prefix: Option<Prefix>,
        document: &Document,
    ) -> SVGPatternElement {
        SVGPatternElement {
            svgelement: SVGElement::new_inherited_with_state(
                ElementState::empty(),
                local_name,
                prefix,
                document,
            ),
        }
    }

    pub(crate) fn new(
        cx: &mut js::context::JSContext,
        local_name: LocalName,
        prefix: Option<Prefix>,
        document: &Document,
        proto: Option<HandleObject>,
    ) -> DomRoot<SVGPatternElement> {
        Node::reflect_weak_referenceable_node_with_proto(
            cx,
            Rc::new(SVGPatternElement::new_inherited(
                local_name, prefix, document,
            )),
            document,
            proto,
        )
    }
}

// local patch: the SVG DOM.
impl SVGPatternElementMethods<crate::DomTypeHolder> for SVGPatternElement {
    svg_attributes!(
        PatternUnits, SVGAnimatedEnumeration("patternUnits", svgdata::UNITS, 2);
        PatternContentUnits, SVGAnimatedEnumeration("patternContentUnits", svgdata::UNITS, 1);
        PatternTransform, SVGAnimatedTransformList("patternTransform");
        X, SVGAnimatedLength("x", "0");
        Y, SVGAnimatedLength("y", "0");
        Width, SVGAnimatedLength("width", "0");
        Height, SVGAnimatedLength("height", "0");
        ViewBox, SVGAnimatedRect("viewBox");
        PreserveAspectRatio, SVGAnimatedPreserveAspectRatio("preserveAspectRatio");
        Href, SVGAnimatedString("href");
    );
}

impl VirtualMethods for SVGPatternElement {
    fn super_type(&self) -> Option<&dyn VirtualMethods> {
        Some(self.upcast::<SVGElement>() as &dyn VirtualMethods)
    }
}

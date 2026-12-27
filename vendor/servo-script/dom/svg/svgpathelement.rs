/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::rc::Rc;

use dom_struct::dom_struct;
use html5ever::{LocalName, Prefix, local_name};
use js::context::JSContext;
use js::rust::HandleObject;
use style::values::specified::svg_path::SVGPathData;
use style_traits::CssWriter;

use crate::dom::bindings::codegen::Bindings::SVGPathElementBinding::{
    SVGPathDataSettings, SVGPathElementMethods, SVGPathSegment,
};
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::root::DomRoot;
use crate::dom::document::Document;
use crate::dom::element::Element;
use crate::dom::node::Node;
use crate::dom::node::virtualmethods::VirtualMethods;
use crate::dom::svg::svggeometryelement::SVGGeometryElement;

#[dom_struct]
pub(crate) struct SVGPathElement {
    svggeometryelement: SVGGeometryElement,
}

impl SVGPathElement {
    fn new_inherited(
        local_name: LocalName,
        prefix: Option<Prefix>,
        document: &Document,
    ) -> SVGPathElement {
        SVGPathElement {
            svggeometryelement: SVGGeometryElement::new_inherited(local_name, prefix, document),
        }
    }

    pub(crate) fn new(
        cx: &mut js::context::JSContext,
        local_name: LocalName,
        prefix: Option<Prefix>,
        document: &Document,
        proto: Option<HandleObject>,
    ) -> DomRoot<SVGPathElement> {
        Node::reflect_weak_referenceable_node_with_proto(
            cx,
            Rc::new(SVGPathElement::new_inherited(local_name, prefix, document)),
            document,
            proto,
        )
    }
}

// local patch
impl SVGPathElementMethods<crate::DomTypeHolder> for SVGPathElement {
    /// <https://svgwg.org/specs/paths/#__svg__SVGPathData__getPathData>
    fn GetPathData(&self, settings: &SVGPathDataSettings) -> Vec<SVGPathSegment> {
        let d = self
            .upcast::<Element>()
            .get_string_attribute(&local_name!("d"));
        let (mut path, _) = SVGPathData::parse_bytes(d.str().as_bytes());
        if settings.normalize {
            path = path.normalize(true);
        }
        let mut segments: Vec<SVGPathSegment> = Vec::new();
        for word in written(&path).split_ascii_whitespace() {
            match (word.parse(), segments.last_mut()) {
                (Ok(number), Some(segment)) => segment.values.push(number),
                _ => segments.push(SVGPathSegment {
                    type_: word.into(),
                    values: Vec::new(),
                }),
            }
        }
        segments
    }

    /// <https://svgwg.org/specs/paths/#__svg__SVGPathData__setPathData>
    fn SetPathData(&self, cx: &mut JSContext, path_data: Vec<SVGPathSegment>) {
        let mut d = String::new();
        for segment in path_data {
            let name = segment.type_.str().to_string();
            let numbers = match &*name {
                "M" | "m" | "L" | "l" | "T" | "t" => 2,
                "H" | "h" | "V" | "v" => 1,
                "Q" | "q" | "S" | "s" => 4,
                "C" | "c" => 6,
                "A" | "a" => 7,
                "Z" | "z" => 0,
                _ => break,
            };
            if segment.values.len() != numbers {
                break;
            }
            d.push_str(&name);
            for number in segment.values {
                d.push_str(&format!(" {number}"));
            }
            d.push(' ');
        }
        // As far as it is right.
        let (path, _) = SVGPathData::parse_bytes(d.as_bytes());
        self.upcast::<Element>()
            .set_string_attribute(cx, &local_name!("d"), written(&path).into());
    }
}

fn written(path: &SVGPathData) -> String {
    let mut text = String::new();
    let _ = path.to_css(&mut CssWriter::new(&mut text), false);
    text
}

impl VirtualMethods for SVGPathElement {
    fn super_type(&self) -> Option<&dyn VirtualMethods> {
        Some(self.upcast::<SVGGeometryElement>() as &dyn VirtualMethods)
    }
}

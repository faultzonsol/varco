/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: `<animate>`, `<set>`, `<animateTransform>` and `<animateMotion>`. What they do is in
//! `net_traits::smil`, where the drawing of their `<svg>` is written as it is at a time.

use dom_struct::dom_struct;
use html5ever::{LocalName, Prefix, ns};
use js::context::JSContext;
use net_traits::smil;
use script_bindings::cell::DomRefCell;
use script_bindings::num::Finite;
use style::attr::AttrValue;

use crate::dom::bindings::codegen::Bindings::NodeBinding::NodeMethods;
use crate::dom::bindings::codegen::Bindings::SVGAnimationElementBinding::SVGAnimationElementMethods;
use crate::dom::bindings::error::{Error, Fallible};
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::root::DomRoot;
use crate::dom::document::Document;
use crate::dom::element::Element;
use crate::dom::iterators::ShadowIncluding;
use crate::dom::node::Node;
use crate::dom::svg::svgdata::svg_attributes;
use crate::dom::svg::svgelement::SVGElement;
use crate::dom::svg::svgsvgelement::SVGSVGElement;

#[dom_struct]
pub(crate) struct SVGAnimationElement {
    svgelement: SVGElement,
    /// When scripts had it begin and end, in the time of its `<svg>`.
    begins: DomRefCell<Vec<f64>>,
    ends: DomRefCell<Vec<f64>>,
}

impl SVGAnimationElement {
    pub(crate) fn new_inherited(
        local_name: LocalName,
        prefix: Option<Prefix>,
        document: &Document,
    ) -> SVGAnimationElement {
        SVGAnimationElement {
            svgelement: SVGElement::new_inherited(local_name, prefix, document),
            begins: Default::default(),
            ends: Default::default(),
        }
    }

    /// The `<svg>` that has the time.
    fn svg(&self) -> Option<DomRoot<SVGSVGElement>> {
        self.upcast::<Node>()
            .ancestors()
            .filter_map(DomRoot::downcast::<SVGSVGElement>)
            .last()
    }

    fn at_time(&self, cx: &mut JSContext, times: &DomRefCell<Vec<f64>>, offset: Finite<f32>) {
        let Some(svg) = self.svg() else {
            return;
        };
        times.borrow_mut().push(svg.time_of_now() + f64::from(*offset));
        svg.has_other_moves(cx.no_gc());
    }

    /// The copy of an `<svg>` has the times that are no attribute of these.
    pub(crate) fn write_times(cx: &mut JSContext, original: &Node, copy: &Node) {
        let animations = |root: &Node| -> Vec<DomRoot<SVGAnimationElement>> {
            root.traverse_preorder(ShadowIncluding::No)
                .filter_map(DomRoot::downcast)
                .collect()
        };
        for (original, copy) in animations(original).iter().zip(animations(copy)) {
            for (name, times) in [
                (smil::BEGINS, &original.begins),
                (smil::ENDS, &original.ends),
            ] {
                let times: Vec<String> = times
                    .borrow()
                    .iter()
                    .map(|time| format!("{time}s"))
                    .collect();
                if !times.is_empty() {
                    let value = AttrValue::String(times.join(";"));
                    copy.upcast::<Element>()
                        .set_attribute(cx, &LocalName::from(name), value);
                }
            }
        }
    }
}

impl SVGAnimationElementMethods<crate::DomTypeHolder> for SVGAnimationElement {
    svg_attributes!(
        RequiredExtensions, SVGStringList("requiredExtensions");
        SystemLanguage, SVGStringList("systemLanguage");
    );

    /// <https://svgwg.org/specs/animations/#__svg__SVGAnimationElement__targetElement>
    fn GetTargetElement(&self, cx: &mut JSContext) -> Option<DomRoot<SVGElement>> {
        let element = self.upcast::<Element>();
        let href = element
            .get_attribute_string_value_with_namespace(&ns!(), &html5ever::local_name!("href"))
            .or_else(|| {
                element.get_attribute_string_value_with_namespace(
                    &ns!(xlink),
                    &html5ever::local_name!("href"),
                )
            });
        let Some(href) = href else {
            return self
                .upcast::<Node>()
                .GetParentNode()
                .and_then(DomRoot::downcast);
        };
        let href = String::from(href);
        let id = href.trim().strip_prefix('#')?;
        self.svg()?
            .element_in_scope(cx, id)
            .and_then(DomRoot::downcast)
    }

    /// <https://svgwg.org/specs/animations/#__svg__SVGAnimationElement__getStartTime>
    fn GetStartTime(&self, cx: &mut JSContext) -> Fallible<Finite<f32>> {
        self.svg()
            .and_then(|svg| {
                svg.time_of_now();
                svg.began(cx, self)
            })
            .map(|time| Finite::wrap(time as f32))
            .ok_or(Error::InvalidState(None))
    }

    /// <https://svgwg.org/specs/animations/#__svg__SVGAnimationElement__getCurrentTime>
    fn GetCurrentTime(&self) -> Finite<f32> {
        Finite::wrap(self.svg().map_or(0., |svg| svg.time_of_now()) as f32)
    }

    /// <https://svgwg.org/specs/animations/#__svg__SVGAnimationElement__getSimpleDuration>
    fn GetSimpleDuration(&self) -> Fallible<Finite<f32>> {
        let duration = self
            .upcast::<Element>()
            .get_string_attribute(&LocalName::from("dur"));
        smil::clock(&String::from(duration))
            .filter(|duration| *duration > 0.)
            .map(|duration| Finite::wrap(duration as f32))
            .ok_or(Error::NotSupported(None))
    }

    /// <https://svgwg.org/specs/animations/#__svg__SVGAnimationElement__beginElement>
    fn BeginElement(&self, cx: &mut JSContext) {
        self.at_time(cx, &self.begins, Finite::wrap(0.));
    }

    /// <https://svgwg.org/specs/animations/#__svg__SVGAnimationElement__beginElementAt>
    fn BeginElementAt(&self, cx: &mut JSContext, offset: Finite<f32>) {
        self.at_time(cx, &self.begins, offset);
    }

    /// <https://svgwg.org/specs/animations/#__svg__SVGAnimationElement__endElement>
    fn EndElement(&self, cx: &mut JSContext) {
        self.at_time(cx, &self.ends, Finite::wrap(0.));
    }

    /// <https://svgwg.org/specs/animations/#__svg__SVGAnimationElement__endElementAt>
    fn EndElementAt(&self, cx: &mut JSContext, offset: Finite<f32>) {
        self.at_time(cx, &self.ends, offset);
    }
}

/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use dom_struct::dom_struct;
use html5ever::{LocalName, Prefix};
use js::context::JSContext;
use stylo_dom::ElementState;

use crate::dom::bindings::codegen::Bindings::SVGGraphicsElementBinding::SVGGraphicsElementMethods;
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::root::DomRoot;
use crate::dom::document::Document;
use crate::dom::geometry::dommatrix::DOMMatrix;
use crate::dom::geometry::domrect::DOMRect;
use crate::dom::iterators::ShadowIncluding;
use crate::dom::node::virtualmethods::VirtualMethods;
use crate::dom::node::{Node, NodeTraits};
use crate::dom::svg::svgdata::svg_attributes;
use crate::dom::svg::svgelement::SVGElement;
use crate::dom::svg::svgsvgelement::SVGSVGElement;

/// local patch: what usvg measured of an SVG element, in its own
/// user space (`bbox`) and to the canvas of the outermost `<svg>`
/// (`transform`); `text` for a `<text>`. No `bbox` for a group with nothing in it.
pub(crate) struct Measured<'a> {
    pub(crate) bbox: Option<resvg::usvg::Rect>,
    pub(crate) transform: resvg::usvg::Transform,
    pub(crate) text: Option<&'a resvg::usvg::Text>,
}

#[dom_struct]
pub(crate) struct SVGGraphicsElement {
    svgelement: SVGElement,
}

impl SVGGraphicsElement {
    pub(crate) fn new_inherited(
        tag_name: LocalName,
        prefix: Option<Prefix>,
        document: &Document,
    ) -> SVGGraphicsElement {
        SVGGraphicsElement::new_inherited_with_state(
            ElementState::empty(),
            tag_name,
            prefix,
            document,
        )
    }

    pub(crate) fn new_inherited_with_state(
        state: ElementState,
        tag_name: LocalName,
        prefix: Option<Prefix>,
        document: &Document,
    ) -> SVGGraphicsElement {
        SVGGraphicsElement {
            svgelement: SVGElement::new_inherited_with_state(state, tag_name, prefix, document),
        }
    }

    /// The outermost `<svg>` this element is in (itself, for that one).
    pub(crate) fn outermost_svg(&self) -> Option<DomRoot<SVGSVGElement>> {
        self.upcast::<Node>()
            .inclusive_ancestors(ShadowIncluding::No)
            .filter_map(DomRoot::downcast::<SVGSVGElement>)
            .last()
    }

    /// local patch: `None` when the element is not drawn.
    pub(crate) fn with_measured<R>(
        &self,
        cx: &mut JSContext,
        measure: impl FnOnce(Measured<'_>) -> R,
    ) -> Option<R> {
        let (tree, id) = self
            .outermost_svg()?
            .measured_tree(cx, self.upcast::<Node>())?;
        let measured = if id.is_empty() {
            let root = tree.root();
            Measured {
                bbox: root.bounding_box(),
                transform: root.abs_transform(),
                text: None,
            }
        } else {
            let node = tree.node_by_id(&id)?;
            Measured {
                bbox: node.bounding_box(),
                transform: node.abs_transform(),
                text: match node {
                    resvg::usvg::Node::Text(text) => Some(text),
                    _ => None,
                },
            }
        };
        Some(measure(measured))
    }

    fn matrix(
        &self,
        cx: &mut JSContext,
        offset: (f64, f64),
    ) -> Option<DomRoot<DOMMatrix>> {
        let t = self.with_measured(cx, |measured| measured.transform)?;
        let matrix = euclid::default::Transform3D::new(
            t.sx as f64, t.ky as f64, 0.0, 0.0,
            t.kx as f64, t.sy as f64, 0.0, 0.0,
            0.0, 0.0, 1.0, 0.0,
            t.tx as f64 + offset.0, t.ty as f64 + offset.1, 0.0, 1.0,
        );
        Some(DOMMatrix::new(cx, self.owner_window().upcast(), true, matrix))
    }
}

impl SVGGraphicsElementMethods<crate::DomTypeHolder> for SVGGraphicsElement {
    // local patch: the SVG DOM, here and below.
    svg_attributes!(
        Transform, SVGAnimatedTransformList("transform");
        RequiredExtensions, SVGStringList("requiredExtensions");
        SystemLanguage, SVGStringList("systemLanguage");
    );

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGGraphicsElement__getBBox>
    /// local patch. The fill box, and zeros for an element not drawn.
    fn GetBBox(&self, cx: &mut JSContext) -> DomRoot<DOMRect> {
        let (x, y, width, height) = self
            .with_measured(cx, |measured| measured.bbox)
            .flatten()
            .map(|bbox| (bbox.x(), bbox.y(), bbox.width(), bbox.height()))
            .unwrap_or_default();
        DOMRect::new(
            cx,
            self.owner_window().upcast(),
            x as f64,
            y as f64,
            width as f64,
            height as f64,
        )
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGGraphicsElement__getCTM>
    fn GetCTM(&self, cx: &mut JSContext) -> Option<DomRoot<DOMMatrix>> {
        self.matrix(cx, (0.0, 0.0))
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGGraphicsElement__getScreenCTM>
    fn GetScreenCTM(&self, cx: &mut JSContext) -> Option<DomRoot<DOMMatrix>> {
        let origin = self
            .outermost_svg()?
            .upcast::<Node>()
            .border_box(cx)
            .unwrap_or_default()
            .origin;
        self.matrix(cx, (origin.x.to_f64_px(), origin.y.to_f64_px()))
    }
}

impl VirtualMethods for SVGGraphicsElement {
    fn super_type(&self) -> Option<&dyn VirtualMethods> {
        Some(self.upcast::<SVGElement>() as &dyn VirtualMethods)
    }
}

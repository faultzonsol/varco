/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use dom_struct::dom_struct;
use html5ever::{LocalName, Prefix, local_name, ns};
use js::context::JSContext;
use kurbo::{BezPath, ParamCurve, ParamCurveArclen, PathSeg, Point, Shape};
use resvg::usvg;
use resvg::usvg::tiny_skia_path::PathSegment;
use script_bindings::num::Finite;
use style::properties::{LonghandId, PropertyDeclarationId};
use stylo_dom::ElementState;

use crate::dom::bindings::codegen::Bindings::DOMPointBinding::DOMPointInit;
use crate::dom::bindings::codegen::Bindings::SVGGeometryElementBinding::SVGGeometryElementMethods;
use crate::dom::bindings::error::{Error, Fallible};
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::root::DomRoot;
use crate::dom::document::Document;
use crate::dom::element::Element;
use crate::dom::geometry::dompoint::DOMPoint;
use crate::dom::node::virtualmethods::VirtualMethods;
use crate::dom::node::{Node, NodeTraits};
use crate::dom::svg::svgdata::{computed_length, svg_attributes};
use crate::dom::svg::svgelement::SVGElement;
use crate::dom::svg::svgsvgelement::SVGSVGElement;
use crate::dom::svg::svggraphicselement::SVGGraphicsElement;

#[dom_struct]
pub(crate) struct SVGGeometryElement {
    svggraphicselement: SVGGraphicsElement,
}

impl SVGGeometryElement {
    pub(crate) fn new_inherited(
        tag_name: LocalName,
        prefix: Option<Prefix>,
        document: &Document,
    ) -> SVGGeometryElement {
        SVGGeometryElement::new_inherited_with_state(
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
    ) -> SVGGeometryElement {
        SVGGeometryElement {
            svggraphicselement: SVGGraphicsElement::new_inherited_with_state(
                state, tag_name, prefix, document,
            ),
        }
    }
}

/// How far from the true length of a curve the measured one may be.
const ACCURACY: f64 = 1e-4;

/// The first path of a tree.
fn first_path(group: &usvg::Group) -> Option<&usvg::Path> {
    group.children().iter().find_map(|node| match node {
        usvg::Node::Path(path) => Some(&**path),
        usvg::Node::Group(group) => first_path(group),
        _ => None,
    })
}

/// local patch: the outline of this element as usvg makes it of its attributes alone,
/// so an element that is not drawn has one too.
impl SVGGeometryElement {
    /// A property of its style, as text.
    fn property(&self, cx: &mut JSContext, property: LonghandId) -> String {
        self.upcast::<Element>().style(cx).map_or(String::new(), |style| {
            style.computed_value_to_string(PropertyDeclarationId::Longhand(property))
        })
    }

    /// The lines and curves of its equivalent path, and where the path begins.
    fn outline(&self) -> Option<(Point, Vec<PathSeg>)> {
        let attributes = |element: &Element, names: &[&str]| {
            names
                .iter()
                .filter_map(|name| {
                    let value = element
                        .get_attribute_string_value_with_namespace(&ns!(), &LocalName::from(*name))?;
                    let value = value.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;");
                    (!value.is_empty()).then(|| format!(" {name}=\"{value}\""))
                })
                .collect::<String>()
        };
        let element = self.upcast::<Element>();
        // What percentages are of.
        let viewport = self
            .upcast::<Node>()
            .ancestors()
            .find_map(DomRoot::downcast::<SVGSVGElement>)
            .map(|svg| attributes(svg.upcast(), &["width", "height", "viewBox"]))
            .unwrap_or_default();
        let shape = attributes(
            element,
            &[
                "d", "x", "y", "width", "height", "rx", "ry", "cx", "cy", "r", "x1", "y1", "x2",
                "y2", "points",
            ],
        );
        let name = element.local_name();
        let source = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\"{viewport}><{name} stroke=\"#000\"{shape}/></svg>"
        );
        let tree = usvg::Tree::from_str(&source, &usvg::Options::default()).ok()?;

        let point = |p: usvg::tiny_skia_path::Point| Point::new(p.x as f64, p.y as f64);
        let (mut first, mut start, mut last) = (None, Point::ZERO, Point::ZERO);
        let mut lines = Vec::new();
        let Some(path) = first_path(tree.root()) else {
            // A path of a single point is not drawn, but it is there.
            let d = element.get_attribute_string_value_with_namespace(&ns!(), &local_name!("d"))?;
            let first = kurbo::BezPath::from_svg(&d).ok()?.elements().first().copied()?;
            return first.end_point().map(|point| (point, Vec::new()));
        };
        for segment in path.data().segments() {
            let line = match segment {
                PathSegment::MoveTo(to) => {
                    start = point(to);
                    last = start;
                    first.get_or_insert(start);
                    continue;
                },
                PathSegment::LineTo(to) => PathSeg::Line(kurbo::Line::new(last, point(to))),
                PathSegment::QuadTo(a, to) => {
                    PathSeg::Quad(kurbo::QuadBez::new(last, point(a), point(to)))
                },
                PathSegment::CubicTo(a, b, to) => {
                    PathSeg::Cubic(kurbo::CubicBez::new(last, point(a), point(b), point(to)))
                },
                PathSegment::Close => PathSeg::Line(kurbo::Line::new(last, start)),
            };
            last = line.eval(1.);
            lines.push(line);
        }
        Some((first?, lines))
    }
}

impl SVGGeometryElementMethods<crate::DomTypeHolder> for SVGGeometryElement {
    // local patch: the SVG DOM, here and below.
    svg_attributes!(
        PathLength, SVGAnimatedNumber("pathLength", 0, 0.);
    );

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGGeometryElement__isPointInFill>
    fn IsPointInFill(&self, cx: &mut JSContext, point: &DOMPointInit) -> bool {
        let Some((_, lines)) = self.outline() else {
            return false;
        };
        // Every subpath is filled as if it were closed.
        let mut closed = Vec::with_capacity(lines.len());
        let mut start: Option<Point> = None;
        for (index, line) in lines.iter().enumerate() {
            let from = *start.get_or_insert(line.start());
            closed.push(*line);
            if lines.get(index + 1).is_none_or(|next| next.start() != line.end()) {
                closed.push(PathSeg::Line(kurbo::Line::new(line.end(), from)));
                start = None;
            }
        }
        let winding = BezPath::from_path_segments(closed.into_iter())
            .winding(Point::new(point.x, point.y));
        let even_odd = self.property(cx, LonghandId::FillRule) == "evenodd";
        if even_odd { winding % 2 != 0 } else { winding != 0 }
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGGeometryElement__isPointInStroke>
    fn IsPointInStroke(&self, cx: &mut JSContext, point: &DOMPointInit) -> bool {
        let Some((_, lines)) = self.outline() else {
            return false;
        };
        let element = self.upcast::<SVGElement>();
        let width = computed_length(cx, element, LonghandId::StrokeWidth) as f64;
        if width <= 0. {
            return false;
        }
        let cap = match &*self.property(cx, LonghandId::StrokeLinecap) {
            "round" => kurbo::Cap::Round,
            "square" => kurbo::Cap::Square,
            _ => kurbo::Cap::Butt,
        };
        let join = match &*self.property(cx, LonghandId::StrokeLinejoin) {
            "round" => kurbo::Join::Round,
            "bevel" => kurbo::Join::Bevel,
            _ => kurbo::Join::Miter,
        };
        let limit = self.property(cx, LonghandId::StrokeMiterlimit).parse();
        let dashes: Vec<f64> = self
            .property(cx, LonghandId::StrokeDasharray)
            .split([',', ' '])
            .filter_map(|dash| dash.trim_end_matches("px").parse().ok())
            .collect();
        let mut stroke = kurbo::Stroke::new(width)
            .with_caps(cap)
            .with_join(join)
            .with_miter_limit(limit.unwrap_or(4.));
        if dashes.iter().sum::<f64>() > 0. {
            let offset = computed_length(cx, element, LonghandId::StrokeDashoffset) as f64;
            // An odd number of them is said twice.
            let twice = dashes.len() % 2 + 1;
            stroke = stroke.with_dashes(offset, dashes.repeat(twice));
        }
        let path = BezPath::from_path_segments(lines.into_iter());
        kurbo::stroke(path, &stroke, &kurbo::StrokeOpts::default(), 0.01)
            .winding(Point::new(point.x, point.y)) !=
            0
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGGeometryElement__getTotalLength>
    fn GetTotalLength(&self) -> Fallible<Finite<f32>> {
        let (_, lines) = self.outline().ok_or(Error::InvalidState(None))?;
        let length: f64 = lines.iter().map(|line| line.arclen(ACCURACY)).sum();
        Ok(Finite::new(length as f32).unwrap_or(Finite::wrap(0.)))
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGGeometryElement__getPointAtLength>
    fn GetPointAtLength(
        &self,
        cx: &mut JSContext,
        distance: Finite<f32>,
    ) -> Fallible<DomRoot<DOMPoint>> {
        let (mut at, lines) = self.outline().ok_or(Error::InvalidState(None))?;
        // > Clamp distance to [0, length].
        let mut left = (*distance as f64).max(0.);
        for line in lines {
            let length = line.arclen(ACCURACY);
            if left <= length {
                at = line.eval(line.inv_arclen(left, ACCURACY));
                break;
            }
            left -= length;
            at = line.eval(1.);
        }
        Ok(DOMPoint::new(cx, self.owner_window().upcast(), at.x, at.y, 0., 1.))
    }
}

impl VirtualMethods for SVGGeometryElement {
    fn super_type(&self) -> Option<&dyn VirtualMethods> {
        Some(self.upcast::<SVGGraphicsElement>() as &dyn VirtualMethods)
    }
}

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
        if settings.normalize {
            segments = without_arcs(segments);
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

/// The pieces of a normalized path with each arc as the curves that draw it.
fn without_arcs(segments: Vec<SVGPathSegment>) -> Vec<SVGPathSegment> {
    let mut all = Vec::with_capacity(segments.len());
    let (mut start, mut at) = ([0.; 2], [0.; 2]);
    for segment in segments {
        let to = match segment.values[..] {
            [.., x, y] => [x, y],
            _ => start,
        };
        let name = segment.type_.str().to_string();
        match (&*name, &segment.values[..]) {
            ("A", &[rx, ry, turned, large, sweep, ..]) => {
                let curves = curves_of_arc(at, [rx, ry], turned, large != 0., sweep != 0., to);
                all.extend(curves.into_iter().map(|curve| SVGPathSegment {
                    type_: "C".into(),
                    values: curve.to_vec(),
                }));
            },
            (name, _) => {
                if name == "M" {
                    start = to;
                }
                all.push(segment);
            },
        }
        at = to;
    }
    all
}

/// The curves of an arc, one for each quarter of the ellipse or less.
/// <https://svgwg.org/svg2-draft/implnote.html#ArcImplementationNotes>
fn curves_of_arc(
    from: [f32; 2],
    radii: [f32; 2],
    turned: f32,
    large: bool,
    sweep: bool,
    to: [f32; 2],
) -> Vec<[f32; 6]> {
    if from == to {
        return Vec::new();
    }
    let [mut rx, mut ry] = radii.map(|radius| radius.abs() as f64);
    if rx == 0. || ry == 0. {
        return vec![[from[0], from[1], to[0], to[1], to[0], to[1]]];
    }
    let (from, to) = (from.map(f64::from), to.map(f64::from));
    let (sin, cos) = (turned as f64).to_radians().sin_cos();
    // Half of the way, on the axes of the ellipse.
    let half = [(from[0] - to[0]) / 2., (from[1] - to[1]) / 2.];
    let (x, y) = (
        cos * half[0] + sin * half[1],
        cos * half[1] - sin * half[0],
    );
    let short = (x / rx).powi(2) + (y / ry).powi(2);
    let mut away = 0.;
    if short > 1. {
        // Too small to reach: as large as it takes.
        rx *= short.sqrt();
        ry *= short.sqrt();
    } else {
        away = ((1. - short) / short).sqrt();
        if large == sweep {
            away = -away;
        }
    }
    let (cx, cy) = (away * rx * y / ry, -away * ry * x / rx);
    let first = ((y - cy) / ry).atan2((x - cx) / rx);
    let mut angle = ((-y - cy) / ry).atan2((-x - cx) / rx) - first;
    if sweep && angle < 0. {
        angle += std::f64::consts::TAU;
    } else if !sweep && angle > 0. {
        angle -= std::f64::consts::TAU;
    }
    let count = (angle.abs() / std::f64::consts::FRAC_PI_2 - 1e-6).ceil().max(1.);
    let step = angle / count;
    let reach = 4. / 3. * (step / 4.).tan();
    let on_page = |x: f64, y: f64| {
        [
            (cos * rx * x - sin * ry * y + cos * cx - sin * cy + (from[0] + to[0]) / 2.) as f32,
            (sin * rx * x + cos * ry * y + sin * cx + cos * cy + (from[1] + to[1]) / 2.) as f32,
        ]
    };
    (0..count as usize)
        .map(|index| {
            let (sin1, cos1) = (first + step * index as f64).sin_cos();
            let (sin2, cos2) = (first + step * (index + 1) as f64).sin_cos();
            let [x1, y1] = on_page(cos1 - reach * sin1, sin1 + reach * cos1);
            let [x2, y2] = on_page(cos2 + reach * sin2, sin2 - reach * cos2);
            let [x, y] = if index + 1 == count as usize {
                to.map(|side| side as f32)
            } else {
                on_page(cos2, sin2)
            };
            [x1, y1, x2, y2, x, y]
        })
        .collect()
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

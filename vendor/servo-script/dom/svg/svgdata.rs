/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: the values of the SVG DOM: lengths, numbers,
//! angles, transforms, their lists, and the `SVGAnimated…` objects that hold
//! them. Upstream Servo has none of it, so every page that reads
//! `circle.cx.baseVal.value` or `svg.className.baseVal` stopped there.
//!
//! None keeps a state of its own: a value reads its attribute when it is
//! asked and writes it when it is changed. Nothing is animated by SMIL here,
//! so `animVal` is `baseVal`, as SVG 2 allows.

use std::cell::Cell;

use dom_struct::dom_struct;
use euclid::default::{Transform2D, Transform3D};
use html5ever::{LocalName, local_name, ns};
use js::context::JSContext;
use script_bindings::cell::DomRefCell;
use script_bindings::num::Finite;
use script_bindings::reflector::{Reflector, reflect_dom_object};
use style::properties::{LonghandId, PropertyDeclarationId};

use crate::dom::bindings::codegen::Bindings::DOMMatrixBinding::DOMMatrix2DInit;
use crate::dom::bindings::codegen::Bindings::DOMPointBinding::DOMPointMethods;
use crate::dom::bindings::codegen::Bindings::DOMRectBinding::DOMRectMethods;
use crate::dom::bindings::codegen::Bindings::DocumentBinding::DocumentMethods;
use crate::dom::bindings::codegen::Bindings::SVGAngleBinding::{SVGAngleConstants, SVGAngleMethods};
use crate::dom::bindings::codegen::Bindings::SVGAnimatedAngleBinding::SVGAnimatedAngleMethods;
use crate::dom::bindings::codegen::Bindings::SVGAnimatedBooleanBinding::SVGAnimatedBooleanMethods;
use crate::dom::bindings::codegen::Bindings::SVGAnimatedEnumerationBinding::SVGAnimatedEnumerationMethods;
use crate::dom::bindings::codegen::Bindings::SVGAnimatedIntegerBinding::SVGAnimatedIntegerMethods;
use crate::dom::bindings::codegen::Bindings::SVGAnimatedLengthBinding::SVGAnimatedLengthMethods;
use crate::dom::bindings::codegen::Bindings::SVGAnimatedLengthListBinding::SVGAnimatedLengthListMethods;
use crate::dom::bindings::codegen::Bindings::SVGAnimatedNumberBinding::SVGAnimatedNumberMethods;
use crate::dom::bindings::codegen::Bindings::SVGAnimatedNumberListBinding::SVGAnimatedNumberListMethods;
use crate::dom::bindings::codegen::Bindings::SVGAnimatedPreserveAspectRatioBinding::SVGAnimatedPreserveAspectRatioMethods;
use crate::dom::bindings::codegen::Bindings::SVGAnimatedRectBinding::SVGAnimatedRectMethods;
use crate::dom::bindings::codegen::Bindings::SVGAnimatedStringBinding::SVGAnimatedStringMethods;
use crate::dom::bindings::codegen::Bindings::SVGAnimatedTransformListBinding::SVGAnimatedTransformListMethods;
use crate::dom::bindings::codegen::Bindings::SVGLengthBinding::{SVGLengthConstants, SVGLengthMethods};
use crate::dom::bindings::codegen::Bindings::SVGLengthListBinding::SVGLengthListMethods;
use crate::dom::bindings::codegen::Bindings::SVGNumberBinding::SVGNumberMethods;
use crate::dom::bindings::codegen::Bindings::SVGNumberListBinding::SVGNumberListMethods;
use crate::dom::bindings::codegen::Bindings::SVGPointListBinding::SVGPointListMethods;
use crate::dom::bindings::codegen::Bindings::SVGPreserveAspectRatioBinding::SVGPreserveAspectRatioMethods;
use crate::dom::bindings::codegen::Bindings::SVGStringListBinding::SVGStringListMethods;
use crate::dom::bindings::codegen::Bindings::SVGTransformBinding::{
    SVGTransformConstants, SVGTransformMethods,
};
use crate::dom::bindings::codegen::Bindings::SVGTransformListBinding::SVGTransformListMethods;
use crate::dom::bindings::error::{Error, ErrorResult, Fallible};
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::root::{Dom, DomRoot, MutNullableDom};
use crate::dom::bindings::str::DOMString;
use crate::dom::element::Element;
use crate::dom::geometry::dommatrix::DOMMatrix;
use crate::dom::geometry::dommatrixreadonly::{DOMMatrixReadOnly, dommatrix2dinit_to_matrix};
use crate::dom::geometry::dompoint::DOMPoint;
use crate::dom::geometry::domrect::DOMRect;
use crate::dom::globalscope::GlobalScope;
use crate::dom::node::{Node, NodeTraits};
use crate::dom::svg::svgelement::SVGElement;
use crate::dom::svg::svgsvgelement::SVGSVGElement;

// ---------------------------------------------------------------- the words

pub(crate) const UNITS: &[&str] = &["userSpaceOnUse", "objectBoundingBox"];
pub(crate) const SPREAD: &[&str] = &["pad", "reflect", "repeat"];
pub(crate) const LENGTH_ADJUST: &[&str] = &["spacing", "spacingAndGlyphs"];
pub(crate) const TEXT_PATH_METHOD: &[&str] = &["align", "stretch"];
pub(crate) const TEXT_PATH_SPACING: &[&str] = &["auto", "exact"];
pub(crate) const MARKER_UNITS: &[&str] = &["userSpaceOnUse", "strokeWidth"];
/// The second stands for any angle.
pub(crate) const ORIENT: &[&str] = &["auto", "0"];
pub(crate) const BLEND: &[&str] = &[
    "normal", "multiply", "screen", "darken", "lighten", "overlay", "color-dodge", "color-burn",
    "hard-light", "soft-light", "difference", "exclusion", "hue", "saturation", "color",
    "luminosity",
];
pub(crate) const COLOR_MATRIX: &[&str] = &["matrix", "saturate", "hueRotate", "luminanceToAlpha"];
pub(crate) const TRANSFER: &[&str] = &["identity", "table", "discrete", "linear", "gamma"];
pub(crate) const COMPOSITE: &[&str] = &["over", "in", "out", "atop", "xor", "arithmetic"];
pub(crate) const EDGE: &[&str] = &["duplicate", "wrap", "none"];
pub(crate) const CHANNEL: &[&str] = &["R", "G", "B", "A"];
pub(crate) const MORPHOLOGY: &[&str] = &["erode", "dilate"];
pub(crate) const TURBULENCE: &[&str] = &["fractalNoise", "turbulence"];
pub(crate) const STITCH: &[&str] = &["stitch", "noStitch"];

// -------------------------------------------------------------- reading text

/// The number `text` begins with, and what follows it.
fn number(text: &str) -> Option<(f64, &str)> {
    let bytes = text.as_bytes();
    let digits = |mut at: usize| {
        while bytes.get(at).is_some_and(u8::is_ascii_digit) {
            at += 1;
        }
        at
    };
    let start = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    let mut end = digits(start);
    let mut found = end > start;
    if bytes.get(end) == Some(&b'.') && digits(end + 1) > end + 1 {
        end = digits(end + 1);
        found = true;
    }
    if !found {
        return None;
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(bytes.get(end + 1), Some(b'+' | b'-')));
        let from = end + 1 + sign;
        if digits(from) > from {
            end = digits(from);
        }
    }
    let value: f64 = text[..end].parse().ok()?;
    (value as f32).is_finite().then_some((value, &text[end..]))
}

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c')
}

/// Without the spaces and the one comma that may stand between two values.
/// `None` when a comma is followed by nothing.
fn after_comma(text: &str) -> Option<&str> {
    let text = text.trim_start_matches(is_space);
    match text.strip_prefix(',') {
        Some(rest) => {
            let rest = rest.trim_start_matches(is_space);
            (!rest.is_empty()).then_some(rest)
        },
        None => Some(text),
    }
}

/// The values of a list, and whether all of it could be read.
fn list<T>(text: &str, read: impl Fn(&str) -> Option<(T, &str)>) -> (Vec<T>, bool) {
    let mut values = Vec::new();
    let mut left = text.trim_start_matches(is_space);
    while !left.is_empty() {
        let Some((value, rest)) = read(left) else {
            return (values, false);
        };
        values.push(value);
        let Some(rest) = after_comma(rest) else {
            return (values, false);
        };
        left = rest;
    }
    (values, true)
}

/// A number as SVG writes it.
fn finite(value: f64) -> Finite<f32> {
    Finite::new(value as f32).unwrap_or_default()
}

// ---------------------------------------------------- the attribute behind it

/// The attribute that a value reads and writes.
#[derive(JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
struct Reflected {
    element: Dom<SVGElement>,
    #[no_trace]
    name: LocalName,
}

impl Reflected {
    #[cfg_attr(crown, expect(crown::unrooted_must_root))]
    fn new(element: &SVGElement, name: &str) -> Reflected {
        Reflected {
            element: Dom::from_ref(element),
            name: LocalName::from(name),
        }
    }

    fn element(&self) -> &Element {
        self.element.upcast()
    }

    fn read(&self) -> Option<String> {
        self.element()
            .get_attribute_string_value_with_namespace(&ns!(), &self.name)
    }

    fn write(&self, cx: &mut JSContext, value: String) {
        self.element()
            .set_attribute_text(cx, &self.name, value.into());
    }
}

/// An object made for an attribute, so that asking again gives the same.
#[derive(JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
pub(crate) struct AttributeObject {
    #[no_trace]
    name: LocalName,
    part: u8,
    object: AnimatedObject,
}

macro_rules! attribute_objects {
    ($($type:ident),+ $(,)?) => {
        #[derive(JSTraceable, MallocSizeOf)]
        #[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
        enum AnimatedObject {
            $($type(Dom<$type>)),+
        }

        $(impl $type {
            /// The object of this attribute, which `make` makes the first time.
            #[cfg_attr(crown, expect(crown::unrooted_must_root))]
            fn cached(
                cx: &mut JSContext,
                element: &SVGElement,
                name: &str,
                part: u8,
                make: impl FnOnce(&mut JSContext) -> $type,
            ) -> DomRoot<$type> {
                let found = element.attribute_objects().borrow().iter().find_map(|known| {
                    match &known.object {
                        AnimatedObject::$type(object)
                            if *known.name == *name && known.part == part =>
                        {
                            Some(DomRoot::from_ref(&**object))
                        },
                        _ => None,
                    }
                });
                if let Some(found) = found {
                    return found;
                }
                let object = Box::new(make(cx));
                let object = reflect_dom_object(cx, object, &*element.owner_window());
                element.attribute_objects().borrow_mut().push(AttributeObject {
                    name: LocalName::from(name),
                    part,
                    object: AnimatedObject::$type(Dom::from_ref(&*object)),
                });
                object
            }
        })+
    };
}

attribute_objects!(
    SVGAnimatedAngle,
    SVGAnimatedBoolean,
    SVGAnimatedEnumeration,
    SVGAnimatedInteger,
    SVGAnimatedLength,
    SVGAnimatedLengthList,
    SVGAnimatedNumber,
    SVGAnimatedNumberList,
    SVGAnimatedPreserveAspectRatio,
    SVGAnimatedRect,
    SVGAnimatedString,
    SVGAnimatedTransformList,
    SVGPointList,
    SVGStringList,
);

/// The attributes of an element's interface that are objects of this file:
/// `cx, SVGAnimatedLength("cx", "0")`, the last being what it is without the
/// attribute.
macro_rules! svg_attributes {
    ($($method:ident, $type:ident($($argument:expr),+);)+) => {$(
        fn $method(
            &self,
            cx: &mut js::context::JSContext,
        ) -> crate::dom::bindings::root::DomRoot<crate::dom::svg::svgdata::$type> {
            use crate::dom::bindings::inheritance::Castable as _;
            crate::dom::svg::svgdata::$type::of(
                cx,
                self.upcast::<crate::dom::svg::svgelement::SVGElement>(),
                $($argument),+
            )
        }
    )+};
}
pub(crate) use svg_attributes;

// ------------------------------------------------------------------ lengths

/// The CSS units that the SVG DOM has no number for, past the ones it has.
const OTHER_UNITS: &[&str] = &["rem", "ch", "vw", "vh", "vmin", "vmax", "q"];
const UNITS_OF_LENGTH: &[&str] = &["", "", "%", "em", "ex", "px", "cm", "mm", "in", "pt", "pc"];

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LengthValue {
    number: f32,
    unit: u16,
}

impl LengthValue {
    const ZERO: LengthValue = LengthValue {
        number: 0.,
        unit: SVGLengthConstants::SVG_LENGTHTYPE_NUMBER,
    };

    fn read(text: &str) -> Option<(LengthValue, &str)> {
        let (value, rest) = number(text)?;
        let end = rest
            .find(|c: char| !c.is_ascii_alphabetic() && c != '%')
            .unwrap_or(rest.len());
        let (unit, rest) = rest.split_at(end);
        let unit = match unit {
            "" => SVGLengthConstants::SVG_LENGTHTYPE_NUMBER,
            unit => UNITS_OF_LENGTH
                .iter()
                .chain(OTHER_UNITS)
                .position(|known| known.eq_ignore_ascii_case(unit))? as u16,
        };
        Some((LengthValue { number: value as f32, unit }, rest))
    }

    fn parse(text: &str) -> Option<LengthValue> {
        let (value, rest) = LengthValue::read(text.trim_matches(is_space))?;
        rest.is_empty().then_some(value)
    }

    fn parse_list(text: &str) -> Vec<LengthValue> {
        let (values, whole) = list(text, LengthValue::read);
        if whole { values } else { Vec::new() }
    }

    /// How many units of the user space one of its own is, for this attribute
    /// of this element.
    fn scale(self, cx: &mut JSContext, of: Option<&Reflected>) -> Option<f32> {
        use SVGLengthConstants::*;
        let unit = |name: &str| {
            OTHER_UNITS
                .get((self.unit as usize).wrapping_sub(UNITS_OF_LENGTH.len()))
                .is_some_and(|unit| *unit == name)
        };
        let absolute = match self.unit {
            SVG_LENGTHTYPE_NUMBER | SVG_LENGTHTYPE_PX => 1.,
            SVG_LENGTHTYPE_CM => 96. / 2.54,
            SVG_LENGTHTYPE_MM => 96. / 25.4,
            SVG_LENGTHTYPE_IN => 96.,
            SVG_LENGTHTYPE_PT => 96. / 72.,
            SVG_LENGTHTYPE_PC => 16.,
            _ if unit("q") => 96. / 101.6,
            _ => {
                let of = of?;
                let element = of.element();
                let document = element.owner_document();
                let font_size = |cx: &mut JSContext, element: &Element| {
                    let style = element.style(cx)?;
                    Some(style.get_font().font_size.computed_size().px())
                };
                if self.unit == SVG_LENGTHTYPE_PERCENTAGE {
                    return Some(percentage_base(cx, &of.element, &of.name) / 100.);
                } else if self.unit == SVG_LENGTHTYPE_EMS {
                    return font_size(cx, element);
                } else if self.unit == SVG_LENGTHTYPE_EXS || unit("ch") {
                    // What CSS says to take for a font that does not tell.
                    return Some(font_size(cx, element)? / 2.);
                } else if unit("rem") {
                    let root = document.GetDocumentElement()?;
                    return font_size(cx, &root);
                }
                let size = document.window().viewport_details().size;
                match () {
                    _ if unit("vw") => size.width / 100.,
                    _ if unit("vh") => size.height / 100.,
                    _ if unit("vmin") => size.width.min(size.height) / 100.,
                    _ if unit("vmax") => size.width.max(size.height) / 100.,
                    _ => return None,
                }
            },
        };
        Some(absolute)
    }

    fn user_units(self, cx: &mut JSContext, of: Option<&Reflected>) -> f32 {
        if self.number == 0. {
            return 0.;
        }
        self.number * self.scale(cx, of).unwrap_or(0.)
    }
}

impl std::fmt::Display for LengthValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let unit = UNITS_OF_LENGTH.iter().chain(OTHER_UNITS).nth(self.unit as usize);
        write!(f, "{}{}", self.number, unit.unwrap_or(&""))
    }
}

/// The nearest element around this one that has a viewport of its own.
fn viewport_of(element: &SVGElement) -> Option<DomRoot<SVGSVGElement>> {
    element
        .upcast::<Node>()
        .ancestors()
        .take_while(|node| node.is::<SVGElement>())
        .find_map(DomRoot::downcast::<SVGSVGElement>)
}

/// What a percentage of this attribute is of: the width, the height or the
/// diagonal of the viewport it is in.
fn percentage_base(cx: &mut JSContext, element: &SVGElement, name: &str) -> f32 {
    let (width, height) = match viewport_of(element) {
        Some(viewport) => viewport_size(cx, &viewport),
        // Outermost, it is laid out by CSS, which has worked its box out.
        None => {
            // Of its own size this is what is wanted, whatever part it is.
            let share = if matches!(name, "width" | "height") {
                Reflected::new(element, name)
                    .read()
                    .and_then(|text| LengthValue::parse(&text))
                    .filter(|value| value.number > 0.)
                    .map_or(1., |value| value.number / 100.)
            } else {
                1.
            };
            let (width, height) = element
                .upcast::<Node>()
                .content_box(cx)
                .map(|area| (area.size.width.to_f32_px(), area.size.height.to_f32_px()))
                .unwrap_or_default();
            (width / share, height / share)
        },
    };
    let vertical = matches!(
        name,
        "y" | "y1" | "y2" | "cy" | "ry" | "fy" | "dy" | "height" | "refY" | "markerHeight"
    );
    let horizontal = matches!(
        name,
        "x" | "x1" | "x2" | "cx" | "rx" | "fx" | "dx" | "width" | "refX" | "markerWidth" |
            "textLength"
    );
    if vertical {
        height
    } else if horizontal {
        width
    } else {
        ((width * width + height * height) / 2.).sqrt()
    }
}

/// The size of the coordinate system inside an `<svg>`.
fn viewport_size(cx: &mut JSContext, svg: &SVGSVGElement) -> (f32, f32) {
    let element = svg.upcast::<SVGElement>();
    if let Some([_, _, width, height]) = view_box(&Reflected::new(element, "viewBox")) {
        return (width as f32, height as f32);
    }
    if viewport_of(element).is_none() &&
        let Some(area) = svg.upcast::<Node>().content_box(cx)
    {
        return (area.size.width.to_f32_px(), area.size.height.to_f32_px());
    }
    let mut side = |name: &str| {
        let of = Reflected::new(element, name);
        of.read()
            .and_then(|text| LengthValue::parse(&text))
            .unwrap_or(LengthValue {
                number: 100.,
                unit: SVGLengthConstants::SVG_LENGTHTYPE_PERCENTAGE,
            })
            .user_units(cx, Some(&of))
    };
    (side("width"), side("height"))
}

/// The length `text` is for this element, in user units: of a property that
/// CSS has computed.
pub(crate) fn computed_length(
    cx: &mut JSContext,
    element: &SVGElement,
    property: LonghandId,
) -> f32 {
    let Some(style) = element.upcast::<Element>().style(cx) else {
        return 0.;
    };
    let text = style.computed_value_to_string(PropertyDeclarationId::Longhand(property));
    LengthValue::parse(&text).map_or(0., |value| {
        value.user_units(cx, Some(&Reflected::new(element, "")))
    })
}

/// <https://svgwg.org/svg2-draft/types.html#InterfaceSVGLength>
#[dom_struct]
pub(crate) struct SVGLength {
    reflector_: Reflector,
    #[no_trace]
    #[ignore_malloc_size_of = "small"]
    own: Cell<LengthValue>,
    attribute: Option<Reflected>,
    /// What it is without the attribute.
    #[no_trace]
    #[ignore_malloc_size_of = "small"]
    initial: LengthValue,
    list: MutNullableDom<SVGLengthList>,
}

impl SVGLength {
    #[cfg_attr(crown, expect(crown::unrooted_must_root))]
    fn make(
        cx: &mut JSContext,
        global: &GlobalScope,
        value: LengthValue,
        attribute: Option<Reflected>,
    ) -> DomRoot<SVGLength> {
        let length = SVGLength {
            reflector_: Reflector::new(),
            own: Cell::new(value),
            attribute,
            initial: value,
            list: Default::default(),
        };
        reflect_dom_object(cx, Box::new(length), global)
    }

    fn detached(cx: &mut JSContext, global: &GlobalScope, value: LengthValue) -> DomRoot<Self> {
        SVGLength::make(cx, global, value, None)
    }

    pub(crate) fn new(cx: &mut JSContext, global: &GlobalScope) -> DomRoot<SVGLength> {
        SVGLength::detached(cx, global, LengthValue::ZERO)
    }

    fn is_taken(&self) -> bool {
        self.attribute.is_some() || self.list.get().is_some()
    }

    fn current(&self) -> LengthValue {
        if let Some(attribute) = &self.attribute {
            let value = attribute.read().and_then(|text| LengthValue::parse(&text));
            self.own.set(value.unwrap_or(self.initial));
        } else if let Some(list) = self.list.get() {
            list.sync();
        }
        self.own.get()
    }

    fn set_own(&self, value: LengthValue) {
        self.own.set(value);
    }

    fn change(&self, cx: &mut JSContext, value: LengthValue) {
        self.current();
        self.own.set(value);
        if let Some(attribute) = &self.attribute {
            attribute.write(cx, value.to_string());
        } else if let Some(list) = self.list.get() {
            list.write(cx);
        }
    }

    fn scale(&self, cx: &mut JSContext, value: LengthValue) -> Option<f32> {
        let list = self.list.get();
        let of = self
            .attribute
            .as_ref()
            .or(list.as_ref().map(|list| &list.attribute));
        value.scale(cx, of)
    }
}

impl SVGLengthMethods<crate::DomTypeHolder> for SVGLength {
    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGLength__unitType>
    fn UnitType(&self) -> u16 {
        match self.current().unit {
            unit if unit <= SVGLengthConstants::SVG_LENGTHTYPE_PC => unit,
            _ => SVGLengthConstants::SVG_LENGTHTYPE_UNKNOWN,
        }
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGLength__value>
    fn Value(&self, cx: &mut JSContext) -> Finite<f32> {
        let value = self.current();
        if value.number == 0. {
            return Finite::default();
        }
        let scale = self.scale(cx, value).unwrap_or(0.);
        finite((value.number * scale) as f64)
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGLength__value>
    fn SetValue(&self, cx: &mut JSContext, value: Finite<f32>) {
        let value = LengthValue {
            number: *value,
            unit: SVGLengthConstants::SVG_LENGTHTYPE_NUMBER,
        };
        self.change(cx, value);
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGLength__valueInSpecifiedUnits>
    fn ValueInSpecifiedUnits(&self) -> Finite<f32> {
        finite(self.current().number as f64)
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGLength__valueInSpecifiedUnits>
    fn SetValueInSpecifiedUnits(&self, cx: &mut JSContext, value: Finite<f32>) {
        let unit = self.current().unit;
        self.change(cx, LengthValue { number: *value, unit });
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGLength__valueAsString>
    fn ValueAsString(&self) -> DOMString {
        self.current().to_string().into()
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGLength__valueAsString>
    fn SetValueAsString(&self, cx: &mut JSContext, value: DOMString) -> ErrorResult {
        let value = LengthValue::parse(&value.str()).ok_or(Error::Syntax(None))?;
        self.change(cx, value);
        Ok(())
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGLength__newValueSpecifiedUnits>
    fn NewValueSpecifiedUnits(
        &self,
        cx: &mut JSContext,
        unit: u16,
        value: Finite<f32>,
    ) -> ErrorResult {
        if unit == 0 || unit > SVGLengthConstants::SVG_LENGTHTYPE_PC {
            return Err(Error::NotSupported(None));
        }
        self.change(cx, LengthValue { number: *value, unit });
        Ok(())
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGLength__convertToSpecifiedUnits>
    fn ConvertToSpecifiedUnits(&self, cx: &mut JSContext, unit: u16) -> ErrorResult {
        if unit == 0 || unit > SVGLengthConstants::SVG_LENGTHTYPE_PC {
            return Err(Error::NotSupported(None));
        }
        let value = self.current();
        let from = self.scale(cx, value).ok_or(Error::NotSupported(None))?;
        let to = self
            .scale(cx, LengthValue { number: 1., unit })
            .filter(|scale| *scale != 0.)
            .ok_or(Error::NotSupported(None))?;
        let number = value.number * from / to;
        self.change(cx, LengthValue { number, unit });
        Ok(())
    }
}

/// <https://svgwg.org/svg2-draft/types.html#InterfaceSVGAnimatedLength>
#[dom_struct]
pub(crate) struct SVGAnimatedLength {
    reflector_: Reflector,
    base: Dom<SVGLength>,
}

impl SVGAnimatedLength {
    pub(crate) fn of(
        cx: &mut JSContext,
        element: &SVGElement,
        name: &str,
        initial: &str,
    ) -> DomRoot<SVGAnimatedLength> {
        SVGAnimatedLength::cached(cx, element, name, 0, |cx| {
            let initial = LengthValue::parse(initial).unwrap_or(LengthValue::ZERO);
            let of = Some(Reflected::new(element, name));
            let base = SVGLength::make(cx, element.owner_window().upcast(), initial, of);
            SVGAnimatedLength {
                reflector_: Reflector::new(),
                base: Dom::from_ref(&*base),
            }
        })
    }
}

/// `baseVal`, and `animVal`, which is the same.
macro_rules! base_and_animated {
    ($animated:ident, $methods:ident, $base:ident) => {
        impl $methods<crate::DomTypeHolder> for $animated {
            /// The value of the attribute.
            fn BaseVal(&self) -> DomRoot<$base> {
                DomRoot::from_ref(&*self.base)
            }

            /// The same: see the top of this file.
            fn AnimVal(&self) -> DomRoot<$base> {
                self.BaseVal()
            }
        }
    };
}
base_and_animated!(SVGAnimatedLength, SVGAnimatedLengthMethods, SVGLength);

// ------------------------------------------------------------------- angles

#[derive(Clone, Copy, Debug, PartialEq)]
struct AngleValue {
    number: f32,
    unit: u16,
}

const UNITS_OF_ANGLE: &[&str] = &["", "", "deg", "rad", "grad", "turn"];

impl AngleValue {
    const ZERO: AngleValue = AngleValue {
        number: 0.,
        unit: SVGAngleConstants::SVG_ANGLETYPE_UNSPECIFIED,
    };

    fn parse(text: &str) -> Option<AngleValue> {
        let (value, unit) = number(text.trim_matches(is_space))?;
        let unit = match unit {
            "" => SVGAngleConstants::SVG_ANGLETYPE_UNSPECIFIED,
            unit => UNITS_OF_ANGLE
                .iter()
                .position(|known| known.eq_ignore_ascii_case(unit))? as u16,
        };
        Some(AngleValue { number: value as f32, unit })
    }

    /// How many degrees one of its unit is.
    fn scale(self) -> f64 {
        match self.unit {
            SVGAngleConstants::SVG_ANGLETYPE_RAD => 180. / std::f64::consts::PI,
            SVGAngleConstants::SVG_ANGLETYPE_GRAD => 0.9,
            5 => 360.,
            _ => 1.,
        }
    }
}

impl std::fmt::Display for AngleValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}{}", self.number, UNITS_OF_ANGLE[self.unit as usize])
    }
}

/// <https://svgwg.org/svg2-draft/types.html#InterfaceSVGAngle>
#[dom_struct]
pub(crate) struct SVGAngle {
    reflector_: Reflector,
    #[no_trace]
    #[ignore_malloc_size_of = "small"]
    own: Cell<AngleValue>,
    attribute: Option<Reflected>,
}

impl SVGAngle {
    #[cfg_attr(crown, expect(crown::unrooted_must_root))]
    fn make(
        cx: &mut JSContext,
        global: &GlobalScope,
        attribute: Option<Reflected>,
    ) -> DomRoot<SVGAngle> {
        let angle = SVGAngle {
            reflector_: Reflector::new(),
            own: Cell::new(AngleValue::ZERO),
            attribute,
        };
        reflect_dom_object(cx, Box::new(angle), global)
    }

    pub(crate) fn new(cx: &mut JSContext, global: &GlobalScope) -> DomRoot<SVGAngle> {
        SVGAngle::make(cx, global, None)
    }

    fn current(&self) -> AngleValue {
        if let Some(attribute) = &self.attribute {
            let value = attribute.read().and_then(|text| AngleValue::parse(&text));
            self.own.set(value.unwrap_or(AngleValue::ZERO));
        }
        self.own.get()
    }

    fn change(&self, cx: &mut JSContext, value: AngleValue) {
        self.own.set(value);
        if let Some(attribute) = &self.attribute {
            attribute.write(cx, value.to_string());
        }
    }
}

impl SVGAngleMethods<crate::DomTypeHolder> for SVGAngle {
    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGAngle__unitType>
    fn UnitType(&self) -> u16 {
        match self.current().unit {
            unit if unit <= SVGAngleConstants::SVG_ANGLETYPE_GRAD => unit,
            _ => SVGAngleConstants::SVG_ANGLETYPE_UNKNOWN,
        }
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGAngle__value>
    fn Value(&self) -> Finite<f32> {
        let value = self.current();
        finite(value.number as f64 * value.scale())
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGAngle__value>
    fn SetValue(&self, cx: &mut JSContext, value: Finite<f32>) {
        let unit = SVGAngleConstants::SVG_ANGLETYPE_UNSPECIFIED;
        self.change(cx, AngleValue { number: *value, unit });
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGAngle__valueInSpecifiedUnits>
    fn ValueInSpecifiedUnits(&self) -> Finite<f32> {
        finite(self.current().number as f64)
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGAngle__valueInSpecifiedUnits>
    fn SetValueInSpecifiedUnits(&self, cx: &mut JSContext, value: Finite<f32>) {
        let unit = self.current().unit;
        self.change(cx, AngleValue { number: *value, unit });
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGAngle__valueAsString>
    fn ValueAsString(&self) -> DOMString {
        self.current().to_string().into()
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGAngle__valueAsString>
    fn SetValueAsString(&self, cx: &mut JSContext, value: DOMString) -> ErrorResult {
        let value = AngleValue::parse(&value.str()).ok_or(Error::Syntax(None))?;
        self.change(cx, value);
        Ok(())
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGAngle__newValueSpecifiedUnits>
    fn NewValueSpecifiedUnits(
        &self,
        cx: &mut JSContext,
        unit: u16,
        value: Finite<f32>,
    ) -> ErrorResult {
        if unit == 0 || unit > SVGAngleConstants::SVG_ANGLETYPE_GRAD {
            return Err(Error::NotSupported(None));
        }
        self.change(cx, AngleValue { number: *value, unit });
        Ok(())
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGAngle__convertToSpecifiedUnits>
    fn ConvertToSpecifiedUnits(&self, cx: &mut JSContext, unit: u16) -> ErrorResult {
        if unit == 0 || unit > SVGAngleConstants::SVG_ANGLETYPE_GRAD {
            return Err(Error::NotSupported(None));
        }
        let from = self.current();
        let mut to = AngleValue { number: 0., unit };
        to.number = (from.number as f64 * from.scale() / to.scale()) as f32;
        self.change(cx, to);
        Ok(())
    }
}

/// <https://svgwg.org/svg2-draft/types.html#InterfaceSVGAnimatedAngle>
#[dom_struct]
pub(crate) struct SVGAnimatedAngle {
    reflector_: Reflector,
    base: Dom<SVGAngle>,
}

impl SVGAnimatedAngle {
    pub(crate) fn of(
        cx: &mut JSContext,
        element: &SVGElement,
        name: &str,
    ) -> DomRoot<SVGAnimatedAngle> {
        SVGAnimatedAngle::cached(cx, element, name, 0, |cx| {
            let of = Some(Reflected::new(element, name));
            let base = SVGAngle::make(cx, element.owner_window().upcast(), of);
            SVGAnimatedAngle {
                reflector_: Reflector::new(),
                base: Dom::from_ref(&*base),
            }
        })
    }
}
base_and_animated!(SVGAnimatedAngle, SVGAnimatedAngleMethods, SVGAngle);

// ------------------------------------------------------------------ numbers

/// The numbers of an attribute that holds one or two (`stdDeviation="2 3"`):
/// `part` is 0 when there is only one, else which it is, and the second is the
/// first when it is not written.
fn read_part(attribute: &Reflected, part: u8) -> Option<f64> {
    let text = attribute.read()?;
    let (numbers, whole) = list(&text, |text| {
        let (value, rest) = number(text)?;
        // `offset="50%"`
        Some(match rest.strip_prefix('%') {
            Some(rest) => (value / 100., rest),
            None => (value, rest),
        })
    });
    if !whole || numbers.len() > if part == 0 { 1 } else { 2 } {
        return None;
    }
    numbers.get(part.saturating_sub(1) as usize).or(numbers.first()).copied()
}

fn write_part(cx: &mut JSContext, attribute: &Reflected, part: u8, value: f32, initial: f32) {
    let other = match part {
        0 => value,
        part => read_part(attribute, 3 - part).map_or(initial, |other| other as f32),
    };
    let text = if other == value {
        value.to_string()
    } else if part == 1 {
        format!("{value} {other}")
    } else {
        format!("{other} {value}")
    };
    attribute.write(cx, text);
}

/// <https://svgwg.org/svg2-draft/types.html#InterfaceSVGAnimatedNumber>
#[dom_struct]
pub(crate) struct SVGAnimatedNumber {
    reflector_: Reflector,
    attribute: Reflected,
    part: u8,
    initial: f32,
}

impl SVGAnimatedNumber {
    pub(crate) fn of(
        cx: &mut JSContext,
        element: &SVGElement,
        name: &str,
        part: u8,
        initial: f32,
    ) -> DomRoot<SVGAnimatedNumber> {
        SVGAnimatedNumber::cached(cx, element, name, part, |_| SVGAnimatedNumber {
            reflector_: Reflector::new(),
            attribute: Reflected::new(element, name),
            part,
            initial,
        })
    }
}

impl SVGAnimatedNumberMethods<crate::DomTypeHolder> for SVGAnimatedNumber {
    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGAnimatedNumber__baseVal>
    fn BaseVal(&self) -> Finite<f32> {
        finite(read_part(&self.attribute, self.part).unwrap_or(self.initial as f64))
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGAnimatedNumber__baseVal>
    fn SetBaseVal(&self, cx: &mut JSContext, value: Finite<f32>) {
        write_part(cx, &self.attribute, self.part, *value, self.initial);
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGAnimatedNumber__animVal>
    fn AnimVal(&self) -> Finite<f32> {
        self.BaseVal()
    }
}

/// <https://svgwg.org/svg2-draft/types.html#InterfaceSVGAnimatedInteger>
#[dom_struct]
pub(crate) struct SVGAnimatedInteger {
    reflector_: Reflector,
    attribute: Reflected,
    part: u8,
    initial: i32,
}

impl SVGAnimatedInteger {
    pub(crate) fn of(
        cx: &mut JSContext,
        element: &SVGElement,
        name: &str,
        part: u8,
        initial: i32,
    ) -> DomRoot<SVGAnimatedInteger> {
        SVGAnimatedInteger::cached(cx, element, name, part, |_| SVGAnimatedInteger {
            reflector_: Reflector::new(),
            attribute: Reflected::new(element, name),
            part,
            initial,
        })
    }
}

impl SVGAnimatedIntegerMethods<crate::DomTypeHolder> for SVGAnimatedInteger {
    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGAnimatedInteger__baseVal>
    fn BaseVal(&self) -> i32 {
        read_part(&self.attribute, self.part)
            .filter(|value| value.fract() == 0.)
            .map_or(self.initial, |value| value as i32)
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGAnimatedInteger__baseVal>
    fn SetBaseVal(&self, cx: &mut JSContext, value: i32) {
        write_part(cx, &self.attribute, self.part, value as f32, self.initial as f32);
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGAnimatedInteger__animVal>
    fn AnimVal(&self) -> i32 {
        self.BaseVal()
    }
}

// --------------------------------------------------- words, strings, booleans

/// <https://svgwg.org/svg2-draft/types.html#InterfaceSVGAnimatedEnumeration>
#[dom_struct]
pub(crate) struct SVGAnimatedEnumeration {
    reflector_: Reflector,
    attribute: Reflected,
    /// Its words, the first being 1.
    #[no_trace]
    #[ignore_malloc_size_of = "static"]
    words: &'static [&'static str],
    initial: u16,
}

impl SVGAnimatedEnumeration {
    pub(crate) fn of(
        cx: &mut JSContext,
        element: &SVGElement,
        name: &str,
        words: &'static [&'static str],
        initial: u16,
    ) -> DomRoot<SVGAnimatedEnumeration> {
        SVGAnimatedEnumeration::cached(cx, element, name, 0, |_| SVGAnimatedEnumeration {
            reflector_: Reflector::new(),
            attribute: Reflected::new(element, name),
            words,
            initial,
        })
    }
}

impl SVGAnimatedEnumerationMethods<crate::DomTypeHolder> for SVGAnimatedEnumeration {
    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGAnimatedEnumeration__baseVal>
    fn BaseVal(&self) -> u16 {
        let Some(text) = self.attribute.read() else {
            return self.initial;
        };
        let word = text.trim_matches(is_space);
        if self.words == ORIENT && word == "auto-start-reverse" {
            return 0;
        }
        self.words
            .iter()
            .position(|known| *known == word)
            .map_or(self.initial, |index| index as u16 + 1)
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGAnimatedEnumeration__baseVal>
    fn SetBaseVal(&self, cx: &mut JSContext, value: u16) -> ErrorResult {
        let word = (value as usize)
            .checked_sub(1)
            .and_then(|index| self.words.get(index))
            .ok_or_else(|| Error::Type(c"Not a value of this attribute.".to_owned()))?;
        self.attribute.write(cx, word.to_string());
        Ok(())
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGAnimatedEnumeration__animVal>
    fn AnimVal(&self) -> u16 {
        self.BaseVal()
    }
}

/// <https://svgwg.org/svg2-draft/types.html#InterfaceSVGAnimatedString>
#[dom_struct]
pub(crate) struct SVGAnimatedString {
    reflector_: Reflector,
    attribute: Reflected,
}

impl SVGAnimatedString {
    pub(crate) fn of(
        cx: &mut JSContext,
        element: &SVGElement,
        name: &str,
    ) -> DomRoot<SVGAnimatedString> {
        SVGAnimatedString::cached(cx, element, name, 0, |_| SVGAnimatedString {
            reflector_: Reflector::new(),
            attribute: Reflected::new(element, name),
        })
    }

    /// Whether the element has `xlink:href`, and it stands for its `href`.
    fn old_href(&self) -> Option<String> {
        if self.attribute.name != local_name!("href") || self.attribute.read().is_some() {
            return None;
        }
        self.attribute
            .element()
            .get_attribute_string_value_with_namespace(&ns!(xlink), &local_name!("href"))
    }
}

impl SVGAnimatedStringMethods<crate::DomTypeHolder> for SVGAnimatedString {
    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGAnimatedString__baseVal>
    fn BaseVal(&self) -> DOMString {
        self.old_href()
            .or_else(|| self.attribute.read())
            .unwrap_or_default()
            .into()
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGAnimatedString__baseVal>
    fn SetBaseVal(&self, cx: &mut JSContext, value: DOMString) {
        if self.old_href().is_none() {
            return self.attribute.write(cx, value.into());
        }
        self.attribute.element().set_attribute_with_namespace(
            cx,
            local_name!("href"),
            style::attr::AttrValue::String(value.into()),
            LocalName::from("xlink:href"),
            ns!(xlink),
            Some("xlink".into()),
        );
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGAnimatedString__animVal>
    fn AnimVal(&self) -> DOMString {
        self.BaseVal()
    }
}

/// <https://svgwg.org/svg2-draft/types.html#InterfaceSVGAnimatedBoolean>
#[dom_struct]
pub(crate) struct SVGAnimatedBoolean {
    reflector_: Reflector,
    attribute: Reflected,
}

impl SVGAnimatedBoolean {
    pub(crate) fn of(
        cx: &mut JSContext,
        element: &SVGElement,
        name: &str,
    ) -> DomRoot<SVGAnimatedBoolean> {
        SVGAnimatedBoolean::cached(cx, element, name, 0, |_| SVGAnimatedBoolean {
            reflector_: Reflector::new(),
            attribute: Reflected::new(element, name),
        })
    }
}

impl SVGAnimatedBooleanMethods<crate::DomTypeHolder> for SVGAnimatedBoolean {
    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGAnimatedBoolean__baseVal>
    fn BaseVal(&self) -> bool {
        self.attribute.read().is_some_and(|text| text == "true")
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGAnimatedBoolean__baseVal>
    fn SetBaseVal(&self, cx: &mut JSContext, value: bool) {
        self.attribute.write(cx, value.to_string());
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGAnimatedBoolean__animVal>
    fn AnimVal(&self) -> bool {
        self.BaseVal()
    }
}

// -------------------------------------------------------------------- lists

/// The six numbers of a matrix, `a` to `f`.
type Matrix = [f64; 6];

const IDENTITY: Matrix = [1., 0., 0., 1., 0., 0.];

fn multiply(m: Matrix, by: Matrix) -> Matrix {
    let [a, b, c, d, e, f] = m;
    let [a2, b2, c2, d2, e2, f2] = by;
    [
        a * a2 + c * b2,
        b * a2 + d * b2,
        a * c2 + c * d2,
        b * c2 + d * d2,
        a * e2 + c * f2 + e,
        b * e2 + d * f2 + f,
    ]
}

/// A transform function, with what it was written with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TransformValue {
    kind: u16,
    matrix: Matrix,
    angle: f32,
    center: (f32, f32),
}

impl TransformValue {
    fn matrix(matrix: Matrix) -> TransformValue {
        TransformValue {
            kind: SVGTransformConstants::SVG_TRANSFORM_MATRIX,
            matrix,
            angle: 0.,
            center: (0., 0.),
        }
    }

    fn translate(x: f64, y: f64) -> TransformValue {
        TransformValue {
            kind: SVGTransformConstants::SVG_TRANSFORM_TRANSLATE,
            ..TransformValue::matrix([1., 0., 0., 1., x, y])
        }
    }

    fn scale(x: f64, y: f64) -> TransformValue {
        TransformValue {
            kind: SVGTransformConstants::SVG_TRANSFORM_SCALE,
            ..TransformValue::matrix([x, 0., 0., y, 0., 0.])
        }
    }

    fn rotate(angle: f64, x: f64, y: f64) -> TransformValue {
        let (sin, cos) = angle.to_radians().sin_cos();
        let turned = multiply([1., 0., 0., 1., x, y], [cos, sin, -sin, cos, 0., 0.]);
        TransformValue {
            kind: SVGTransformConstants::SVG_TRANSFORM_ROTATE,
            angle: angle as f32,
            center: (x as f32, y as f32),
            matrix: multiply(turned, [1., 0., 0., 1., -x, -y]),
        }
    }

    fn skew_x(angle: f64) -> TransformValue {
        TransformValue {
            kind: SVGTransformConstants::SVG_TRANSFORM_SKEWX,
            angle: angle as f32,
            ..TransformValue::matrix([1., 0., angle.to_radians().tan(), 1., 0., 0.])
        }
    }

    fn skew_y(angle: f64) -> TransformValue {
        TransformValue {
            kind: SVGTransformConstants::SVG_TRANSFORM_SKEWY,
            angle: angle as f32,
            ..TransformValue::matrix([1., angle.to_radians().tan(), 0., 1., 0., 0.])
        }
    }

    fn from_init(init: &DOMMatrix2DInit) -> Fallible<TransformValue> {
        let m = dommatrix2dinit_to_matrix(init)?;
        Ok(TransformValue::matrix([m.m11, m.m12, m.m21, m.m22, m.m31, m.m32]))
    }

    fn read(text: &str) -> Option<(TransformValue, &str)> {
        let (name, rest) = text.split_once('(')?;
        let (arguments, rest) = rest.split_once(')')?;
        let (numbers, whole) = list(arguments, number);
        if !whole {
            return None;
        }
        let value = match (name.trim_end_matches(is_space), &numbers[..]) {
            ("matrix", &[a, b, c, d, e, f]) => TransformValue::matrix([a, b, c, d, e, f]),
            ("translate", &[x]) => TransformValue::translate(x, 0.),
            ("translate", &[x, y]) => TransformValue::translate(x, y),
            ("scale", &[x]) => TransformValue::scale(x, x),
            ("scale", &[x, y]) => TransformValue::scale(x, y),
            ("rotate", &[angle]) => TransformValue::rotate(angle, 0., 0.),
            ("rotate", &[angle, x, y]) => TransformValue::rotate(angle, x, y),
            ("skewX", &[angle]) => TransformValue::skew_x(angle),
            ("skewY", &[angle]) => TransformValue::skew_y(angle),
            _ => return None,
        };
        Some((value, rest))
    }

    fn parse_list(text: &str) -> Vec<TransformValue> {
        let (values, whole) = list(text, TransformValue::read);
        if whole { values } else { Vec::new() }
    }

    fn to_3d(self) -> Transform3D<f64> {
        let [a, b, c, d, e, f] = self.matrix;
        Transform2D::new(a, b, c, d, e, f).to_3d()
    }
}

impl std::fmt::Display for TransformValue {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use SVGTransformConstants::*;
        let [a, b, c, d, e, f] = self.matrix;
        let (x, y) = self.center;
        match self.kind {
            SVG_TRANSFORM_TRANSLATE if f == 0. => write!(out, "translate({e})"),
            SVG_TRANSFORM_TRANSLATE => write!(out, "translate({e}, {f})"),
            SVG_TRANSFORM_SCALE if a == d => write!(out, "scale({a})"),
            SVG_TRANSFORM_SCALE => write!(out, "scale({a}, {d})"),
            SVG_TRANSFORM_ROTATE if self.center == (0., 0.) => {
                write!(out, "rotate({})", self.angle)
            },
            SVG_TRANSFORM_ROTATE => write!(out, "rotate({}, {x}, {y})", self.angle),
            SVG_TRANSFORM_SKEWX => write!(out, "skewX({})", self.angle),
            SVG_TRANSFORM_SKEWY => write!(out, "skewY({})", self.angle),
            _ => write!(out, "matrix({a}, {b}, {c}, {d}, {e}, {f})"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PointValue {
    pub(crate) x: f64,
    pub(crate) y: f64,
}

impl PointValue {
    fn read(text: &str) -> Option<(PointValue, &str)> {
        let (x, rest) = number(text)?;
        let (y, rest) = number(after_comma(rest)?)?;
        Some((PointValue { x, y }, rest))
    }

    /// Up to the first that cannot be read, as the shape is drawn.
    fn parse_list(text: &str) -> Vec<PointValue> {
        list(text, PointValue::read).0
    }
}

impl std::fmt::Display for PointValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{},{}", self.x, self.y)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct NumberValue(f32);

impl NumberValue {
    fn parse_list(text: &str) -> Vec<NumberValue> {
        let (values, whole) = list(text, number);
        if !whole {
            return Vec::new();
        }
        values.into_iter().map(|value| NumberValue(value as f32)).collect()
    }
}

impl std::fmt::Display for NumberValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// The lists whose items are objects. An item is an object from when it is
/// asked for, and stays the same one while the list has its place.
macro_rules! list_of_objects {
    ($list:ident, $methods:ident, $item:ident, $value:ident) => {
        /// <https://svgwg.org/svg2-draft/types.html#ListInterfaces>
        #[dom_struct]
        pub(crate) struct $list {
            reflector_: Reflector,
            attribute: Reflected,
            /// The attribute as it was when its values were read.
            text: DomRefCell<String>,
            #[no_trace]
            #[ignore_malloc_size_of = "small"]
            values: DomRefCell<Vec<$value>>,
            objects: DomRefCell<Vec<Option<Dom<$item>>>>,
        }

        #[cfg_attr(crown, expect(crown::unrooted_must_root))]
        impl $list {
            fn new_inherited(element: &SVGElement, name: &str) -> $list {
                $list {
                    reflector_: Reflector::new(),
                    attribute: Reflected::new(element, name),
                    text: Default::default(),
                    values: Default::default(),
                    objects: Default::default(),
                }
            }

            fn global(&self) -> DomRoot<GlobalScope> {
                DomRoot::upcast(self.attribute.element.owner_window())
            }

            /// Read the attribute again if it changed.
            pub(crate) fn sync(&self) {
                let text = self.attribute.read().unwrap_or_default();
                if *self.text.borrow() == text {
                    return;
                }
                let values = $value::parse_list(&text);
                let mut objects = self.objects.borrow_mut();
                for (index, object) in objects.iter().enumerate() {
                    let Some(object) = object else {
                        continue;
                    };
                    match values.get(index) {
                        Some(value) => object.set_own(*value),
                        None => object.list().set(None),
                    }
                }
                objects.resize_with(values.len(), || None);
                *self.values.borrow_mut() = values;
                *self.text.borrow_mut() = text;
            }

            /// Write the attribute, now that the list or an item of it changed.
            pub(crate) fn write(&self, cx: &mut JSContext) {
                let mut values = self.values.borrow_mut();
                for (value, object) in values.iter_mut().zip(self.objects.borrow().iter()) {
                    if let Some(object) = object {
                        *value = object.own();
                    }
                }
                let text: Vec<String> = values.iter().map(|value| value.to_string()).collect();
                drop(values);
                let text = text.join(" ");
                *self.text.borrow_mut() = text.clone();
                self.attribute.write(cx, text);
            }

            fn length(&self) -> usize {
                self.sync();
                self.values.borrow().len()
            }

            fn item(&self, cx: &mut JSContext, index: u32) -> Option<DomRoot<$item>> {
                let index = index as usize;
                if index >= self.length() {
                    return None;
                }
                if let Some(object) = &self.objects.borrow()[index] {
                    return Some(DomRoot::from_ref(&**object));
                }
                let value = self.values.borrow()[index];
                let object = $item::detached(cx, &self.global(), value);
                object.list().set(Some(self));
                self.objects.borrow_mut()[index] = Some(Dom::from_ref(&*object));
                Some(object)
            }

            /// `item` itself, or a copy when it is already somewhere.
            fn adopt(&self, cx: &mut JSContext, item: &$item) -> DomRoot<$item> {
                let item = if item.is_taken() {
                    $item::detached(cx, &self.global(), item.current())
                } else {
                    DomRoot::from_ref(item)
                };
                item.list().set(Some(self));
                item
            }

            fn insert(&self, cx: &mut JSContext, index: usize, item: &$item) -> DomRoot<$item> {
                let item = self.adopt(cx, item);
                let index = index.min(self.length());
                self.values.borrow_mut().insert(index, item.own());
                self.objects.borrow_mut().insert(index, Some(Dom::from_ref(&*item)));
                self.write(cx);
                item
            }

            fn empty(&self) {
                for object in self.objects.borrow_mut().drain(..).flatten() {
                    object.list().set(None);
                }
                self.values.borrow_mut().clear();
            }
        }

        impl $methods<crate::DomTypeHolder> for $list {
            /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGNameList__length>
            fn Length(&self) -> u32 {
                self.length() as u32
            }

            /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGNameList__numberOfItems>
            fn NumberOfItems(&self) -> u32 {
                self.Length()
            }

            /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGNameList__clear>
            fn Clear(&self, cx: &mut JSContext) {
                self.sync();
                self.empty();
                self.write(cx);
            }

            /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGNameList__initialize>
            fn Initialize(&self, cx: &mut JSContext, item: &$item) -> DomRoot<$item> {
                self.sync();
                let item = self.adopt(cx, item);
                self.empty();
                item.list().set(None);
                self.insert(cx, 0, &item)
            }

            /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGNameList__getItem>
            fn GetItem(&self, cx: &mut JSContext, index: u32) -> Fallible<DomRoot<$item>> {
                self.item(cx, index).ok_or(Error::IndexSize(None))
            }

            /// <https://svgwg.org/svg2-draft/types.html#ListInterfaces>
            fn IndexedGetter(
                &self,
                cx: &mut JSContext,
                index: u32,
            ) -> Fallible<Option<DomRoot<$item>>> {
                Ok(self.item(cx, index))
            }

            /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGNameList__insertItemBefore>
            fn InsertItemBefore(
                &self,
                cx: &mut JSContext,
                item: &$item,
                index: u32,
            ) -> DomRoot<$item> {
                self.sync();
                self.insert(cx, index as usize, item)
            }

            /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGNameList__replaceItem>
            fn ReplaceItem(
                &self,
                cx: &mut JSContext,
                item: &$item,
                index: u32,
            ) -> Fallible<DomRoot<$item>> {
                let index = index as usize;
                if index >= self.length() {
                    return Err(Error::IndexSize(None));
                }
                let item = self.adopt(cx, item);
                let old = self.objects.borrow_mut()[index].replace(Dom::from_ref(&*item));
                if let Some(old) = old {
                    old.list().set(None);
                }
                self.write(cx);
                Ok(item)
            }

            /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGNameList__removeItem>
            fn RemoveItem(&self, cx: &mut JSContext, index: u32) -> Fallible<DomRoot<$item>> {
                let item = self.item(cx, index).ok_or(Error::IndexSize(None))?;
                item.list().set(None);
                self.values.borrow_mut().remove(index as usize);
                self.objects.borrow_mut().remove(index as usize);
                self.write(cx);
                Ok(item)
            }

            /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGNameList__appendItem>
            fn AppendItem(&self, cx: &mut JSContext, item: &$item) -> DomRoot<$item> {
                let end = self.length();
                self.insert(cx, end, item)
            }

            /// <https://svgwg.org/svg2-draft/types.html#ListInterfaces>
            fn IndexedSetter(&self, cx: &mut JSContext, index: u32, item: &$item) -> ErrorResult {
                self.ReplaceItem(cx, item, index).map(|_| ())
            }

            extra_list_methods!($list);
        }
    };
}

macro_rules! extra_list_methods {
    (SVGTransformList) => {
        /// <https://svgwg.org/svg2-draft/coords.html#__svg__SVGTransformList__createSVGTransformFromMatrix>
        fn CreateSVGTransformFromMatrix(
            &self,
            cx: &mut JSContext,
            matrix: &DOMMatrix2DInit,
        ) -> Fallible<DomRoot<SVGTransform>> {
            SVGTransform::from_matrix(cx, &self.global(), matrix)
        }

        /// <https://svgwg.org/svg2-draft/coords.html#__svg__SVGTransformList__consolidate>
        fn Consolidate(&self, cx: &mut JSContext) -> Option<DomRoot<SVGTransform>> {
            if self.length() == 0 {
                return None;
            }
            let matrix = self
                .values
                .borrow()
                .iter()
                .fold(IDENTITY, |matrix, value| multiply(matrix, value.matrix));
            self.empty();
            let item = SVGTransform::detached(cx, &self.global(), TransformValue::matrix(matrix));
            Some(self.insert(cx, 0, &item))
        }
    };
    ($other:ident) => {};
}

list_of_objects!(SVGLengthList, SVGLengthListMethods, SVGLength, LengthValue);
list_of_objects!(SVGNumberList, SVGNumberListMethods, SVGNumber, NumberValue);
list_of_objects!(SVGPointList, SVGPointListMethods, DOMPoint, PointValue);
list_of_objects!(SVGTransformList, SVGTransformListMethods, SVGTransform, TransformValue);

/// What the lists ask of an item.
macro_rules! list_item {
    ($item:ident, $list:ident, $value:ident) => {
        impl $item {
            fn own(&self) -> $value {
                self.own.get()
            }

            fn list(&self) -> &MutNullableDom<$list> {
                &self.list
            }
        }
    };
}
list_item!(SVGLength, SVGLengthList, LengthValue);
list_item!(SVGNumber, SVGNumberList, NumberValue);
list_item!(SVGTransform, SVGTransformList, TransformValue);

impl SVGPointList {
    /// Of `<polygon>` and `<polyline>`.
    pub(crate) fn of(
        cx: &mut JSContext,
        element: &SVGElement,
        name: &str,
    ) -> DomRoot<SVGPointList> {
        SVGPointList::cached(cx, element, name, 0, |_| {
            SVGPointList::new_inherited(element, name)
        })
    }
}

/// The `SVGAnimated…` objects that hold a list.
macro_rules! animated_list {
    ($animated:ident, $methods:ident, $list:ident) => {
        /// <https://svgwg.org/svg2-draft/types.html#BasicDataTypeInterfaces>
        #[dom_struct]
        pub(crate) struct $animated {
            reflector_: Reflector,
            base: Dom<$list>,
        }

        impl $animated {
            pub(crate) fn of(
                cx: &mut JSContext,
                element: &SVGElement,
                name: &str,
            ) -> DomRoot<$animated> {
                $animated::cached(cx, element, name, 0, |cx| {
                    let list = Box::new($list::new_inherited(element, name));
                    let list = reflect_dom_object(cx, list, &*element.owner_window());
                    $animated {
                        reflector_: Reflector::new(),
                        base: Dom::from_ref(&*list),
                    }
                })
            }
        }
        base_and_animated!($animated, $methods, $list);
    };
}
animated_list!(SVGAnimatedLengthList, SVGAnimatedLengthListMethods, SVGLengthList);
animated_list!(SVGAnimatedNumberList, SVGAnimatedNumberListMethods, SVGNumberList);
animated_list!(SVGAnimatedTransformList, SVGAnimatedTransformListMethods, SVGTransformList);

// ------------------------------------------------------------ items of lists

/// <https://svgwg.org/svg2-draft/types.html#InterfaceSVGNumber>
#[dom_struct]
pub(crate) struct SVGNumber {
    reflector_: Reflector,
    #[no_trace]
    #[ignore_malloc_size_of = "small"]
    own: Cell<NumberValue>,
    list: MutNullableDom<SVGNumberList>,
}

impl SVGNumber {
    fn detached(cx: &mut JSContext, global: &GlobalScope, value: NumberValue) -> DomRoot<Self> {
        let number = SVGNumber {
            reflector_: Reflector::new(),
            own: Cell::new(value),
            list: Default::default(),
        };
        reflect_dom_object(cx, Box::new(number), global)
    }

    pub(crate) fn new(cx: &mut JSContext, global: &GlobalScope) -> DomRoot<SVGNumber> {
        SVGNumber::detached(cx, global, NumberValue(0.))
    }

    fn is_taken(&self) -> bool {
        self.list.get().is_some()
    }

    fn current(&self) -> NumberValue {
        if let Some(list) = self.list.get() {
            list.sync();
        }
        self.own.get()
    }

    fn set_own(&self, value: NumberValue) {
        self.own.set(value);
    }
}

impl SVGNumberMethods<crate::DomTypeHolder> for SVGNumber {
    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGNumber__value>
    fn Value(&self) -> Finite<f32> {
        finite(self.current().0 as f64)
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGNumber__value>
    fn SetValue(&self, cx: &mut JSContext, value: Finite<f32>) {
        self.current();
        self.own.set(NumberValue(*value));
        if let Some(list) = self.list.get() {
            list.write(cx);
        }
    }
}

/// A `DOMPoint` as an item of `points`: its own list and values are in its file.
impl DOMPoint {
    fn detached(cx: &mut JSContext, global: &GlobalScope, value: PointValue) -> DomRoot<Self> {
        DOMPoint::new(cx, global, value.x, value.y, 0., 1.)
    }

    fn is_taken(&self) -> bool {
        self.list().get().is_some()
    }

    fn current(&self) -> PointValue {
        PointValue { x: self.X(), y: self.Y() }
    }
}

/// <https://svgwg.org/svg2-draft/coords.html#InterfaceSVGTransform>
#[dom_struct]
pub(crate) struct SVGTransform {
    reflector_: Reflector,
    #[no_trace]
    #[ignore_malloc_size_of = "small"]
    own: Cell<TransformValue>,
    list: MutNullableDom<SVGTransformList>,
    /// Its matrix as a page has it, which changes this when it is changed.
    matrix: MutNullableDom<DOMMatrix>,
}

impl SVGTransform {
    fn detached(cx: &mut JSContext, global: &GlobalScope, value: TransformValue) -> DomRoot<Self> {
        let transform = SVGTransform {
            reflector_: Reflector::new(),
            own: Cell::new(value),
            list: Default::default(),
            matrix: Default::default(),
        };
        reflect_dom_object(cx, Box::new(transform), global)
    }

    pub(crate) fn new(cx: &mut JSContext, global: &GlobalScope) -> DomRoot<SVGTransform> {
        SVGTransform::detached(cx, global, TransformValue::matrix(IDENTITY))
    }

    pub(crate) fn from_matrix(
        cx: &mut JSContext,
        global: &GlobalScope,
        matrix: &DOMMatrix2DInit,
    ) -> Fallible<DomRoot<SVGTransform>> {
        let value = TransformValue::from_init(matrix)?;
        Ok(SVGTransform::detached(cx, global, value))
    }

    fn is_taken(&self) -> bool {
        self.list.get().is_some()
    }

    fn current(&self) -> TransformValue {
        if let Some(list) = self.list.get() {
            list.sync();
        }
        self.own.get()
    }

    fn set_own(&self, value: TransformValue) {
        self.own.set(value);
        if let Some(matrix) = self.matrix.get() {
            matrix.upcast::<DOMMatrixReadOnly>().set_matrix(value.to_3d());
        }
    }

    fn change(&self, cx: &mut JSContext, value: TransformValue) {
        self.current();
        self.set_own(value);
        if let Some(list) = self.list.get() {
            list.write(cx);
        }
    }

    /// The page changed the matrix it had from here.
    pub(crate) fn matrix_changed(&self, cx: &mut JSContext, matrix: Transform3D<f64>) {
        let m = matrix;
        self.change(
            cx,
            TransformValue::matrix([m.m11, m.m12, m.m21, m.m22, m.m41, m.m42]),
        );
    }
}

impl SVGTransformMethods<crate::DomTypeHolder> for SVGTransform {
    /// <https://svgwg.org/svg2-draft/coords.html#__svg__SVGTransform__type>
    fn Type(&self) -> u16 {
        self.current().kind
    }

    /// <https://svgwg.org/svg2-draft/coords.html#__svg__SVGTransform__matrix>
    fn Matrix(&self, cx: &mut JSContext) -> DomRoot<DOMMatrix> {
        let value = self.current();
        self.matrix.or_init(|| {
            let window = DomRoot::downcast::<crate::dom::window::Window>(
                crate::dom::bindings::reflector::DomGlobal::global(self),
            )
            .expect("SVG is only in windows");
            let matrix = DOMMatrix::new(cx, window.upcast(), true, value.to_3d());
            matrix.belongs_to(self);
            matrix
        })
    }

    /// <https://svgwg.org/svg2-draft/coords.html#__svg__SVGTransform__angle>
    fn Angle(&self) -> Finite<f32> {
        finite(self.current().angle as f64)
    }

    /// <https://svgwg.org/svg2-draft/coords.html#__svg__SVGTransform__setMatrix>
    fn SetMatrix(&self, cx: &mut JSContext, matrix: &DOMMatrix2DInit) -> ErrorResult {
        self.change(cx, TransformValue::from_init(matrix)?);
        Ok(())
    }

    /// <https://svgwg.org/svg2-draft/coords.html#__svg__SVGTransform__setTranslate>
    fn SetTranslate(&self, cx: &mut JSContext, x: Finite<f32>, y: Finite<f32>) {
        self.change(cx, TransformValue::translate(*x as f64, *y as f64));
    }

    /// <https://svgwg.org/svg2-draft/coords.html#__svg__SVGTransform__setScale>
    fn SetScale(&self, cx: &mut JSContext, x: Finite<f32>, y: Finite<f32>) {
        self.change(cx, TransformValue::scale(*x as f64, *y as f64));
    }

    /// <https://svgwg.org/svg2-draft/coords.html#__svg__SVGTransform__setRotate>
    fn SetRotate(&self, cx: &mut JSContext, angle: Finite<f32>, x: Finite<f32>, y: Finite<f32>) {
        self.change(cx, TransformValue::rotate(*angle as f64, *x as f64, *y as f64));
    }

    /// <https://svgwg.org/svg2-draft/coords.html#__svg__SVGTransform__setSkewX>
    fn SetSkewX(&self, cx: &mut JSContext, angle: Finite<f32>) {
        self.change(cx, TransformValue::skew_x(*angle as f64));
    }

    /// <https://svgwg.org/svg2-draft/coords.html#__svg__SVGTransform__setSkewY>
    fn SetSkewY(&self, cx: &mut JSContext, angle: Finite<f32>) {
        self.change(cx, TransformValue::skew_y(*angle as f64));
    }
}

/// <https://svgwg.org/svg2-draft/types.html#InterfaceSVGStringList>
#[dom_struct]
pub(crate) struct SVGStringList {
    reflector_: Reflector,
    attribute: Reflected,
}

impl SVGStringList {
    pub(crate) fn of(
        cx: &mut JSContext,
        element: &SVGElement,
        name: &str,
    ) -> DomRoot<SVGStringList> {
        SVGStringList::cached(cx, element, name, 0, |_| SVGStringList {
            reflector_: Reflector::new(),
            attribute: Reflected::new(element, name),
        })
    }

    /// Languages are between commas, extensions between spaces.
    fn has_commas(&self) -> bool {
        &*self.attribute.name == "systemLanguage"
    }

    fn strings(&self) -> Vec<String> {
        let commas = self.has_commas();
        self.attribute
            .read()
            .unwrap_or_default()
            .split(|c| if commas { c == ',' } else { is_space(c) })
            .map(|string| string.trim_matches(is_space).to_owned())
            .filter(|string| !string.is_empty())
            .collect()
    }

    fn write(&self, cx: &mut JSContext, strings: Vec<String>) {
        let between = if self.has_commas() { ", " } else { " " };
        self.attribute.write(cx, strings.join(between));
    }
}

impl SVGStringListMethods<crate::DomTypeHolder> for SVGStringList {
    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGNameList__length>
    fn Length(&self) -> u32 {
        self.strings().len() as u32
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGNameList__numberOfItems>
    fn NumberOfItems(&self) -> u32 {
        self.Length()
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGNameList__clear>
    fn Clear(&self, cx: &mut JSContext) {
        self.write(cx, Vec::new());
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGNameList__initialize>
    fn Initialize(&self, cx: &mut JSContext, item: DOMString) -> DOMString {
        self.write(cx, vec![item.clone().into()]);
        item
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGNameList__getItem>
    fn GetItem(&self, index: u32) -> Fallible<DOMString> {
        self.IndexedGetter(index)?.ok_or(Error::IndexSize(None))
    }

    /// <https://svgwg.org/svg2-draft/types.html#ListInterfaces>
    fn IndexedGetter(&self, index: u32) -> Fallible<Option<DOMString>> {
        Ok(self.strings().into_iter().nth(index as usize).map(DOMString::from))
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGNameList__insertItemBefore>
    fn InsertItemBefore(&self, cx: &mut JSContext, item: DOMString, index: u32) -> DOMString {
        let mut strings = self.strings();
        let index = (index as usize).min(strings.len());
        strings.insert(index, item.clone().into());
        self.write(cx, strings);
        item
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGNameList__replaceItem>
    fn ReplaceItem(
        &self,
        cx: &mut JSContext,
        item: DOMString,
        index: u32,
    ) -> Fallible<DOMString> {
        let mut strings = self.strings();
        let place = strings.get_mut(index as usize).ok_or(Error::IndexSize(None))?;
        *place = item.clone().into();
        self.write(cx, strings);
        Ok(item)
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGNameList__removeItem>
    fn RemoveItem(&self, cx: &mut JSContext, index: u32) -> Fallible<DOMString> {
        let mut strings = self.strings();
        if index as usize >= strings.len() {
            return Err(Error::IndexSize(None));
        }
        let item = strings.remove(index as usize);
        self.write(cx, strings);
        Ok(item.into())
    }

    /// <https://svgwg.org/svg2-draft/types.html#__svg__SVGNameList__appendItem>
    fn AppendItem(&self, cx: &mut JSContext, item: DOMString) -> DOMString {
        self.InsertItemBefore(cx, item, u32::MAX)
    }

    /// <https://svgwg.org/svg2-draft/types.html#ListInterfaces>
    fn IndexedSetter(&self, cx: &mut JSContext, index: u32, item: DOMString) -> ErrorResult {
        self.ReplaceItem(cx, item, index).map(|_| ())
    }
}

// ------------------------------------------------------- fitting to a viewBox

const ALIGN: &[&str] = &[
    "", "none", "xMinYMin", "xMidYMin", "xMaxYMin", "xMinYMid", "xMidYMid", "xMaxYMid", "xMinYMax",
    "xMidYMax", "xMaxYMax",
];
const X_MID_Y_MID: u16 = 6;

/// <https://svgwg.org/svg2-draft/coords.html#InterfaceSVGPreserveAspectRatio>
#[dom_struct]
pub(crate) struct SVGPreserveAspectRatio {
    reflector_: Reflector,
    attribute: Reflected,
}

impl SVGPreserveAspectRatio {
    /// Its alignment, and whether it slices.
    fn read(&self) -> (u16, bool) {
        let text = self.attribute.read().unwrap_or_default();
        let mut words = text.split(is_space).filter(|word| !word.is_empty());
        let align = words
            .next()
            .and_then(|word| ALIGN.iter().position(|known| *known == word));
        match (align, words.next(), words.next()) {
            (Some(align), None | Some("meet"), None) => (align as u16, false),
            (Some(align), Some("slice"), None) => (align as u16, true),
            _ => (X_MID_Y_MID, false),
        }
    }

    fn write(&self, cx: &mut JSContext, align: u16, slice: bool) {
        // Nothing is cut when nothing keeps its proportions.
        let end = if slice && align != 1 { " slice" } else { "" };
        self.attribute.write(cx, format!("{}{end}", ALIGN[align as usize]));
    }
}

impl SVGPreserveAspectRatioMethods<crate::DomTypeHolder> for SVGPreserveAspectRatio {
    /// <https://svgwg.org/svg2-draft/coords.html#__svg__SVGPreserveAspectRatio__align>
    fn Align(&self) -> u16 {
        self.read().0
    }

    /// <https://svgwg.org/svg2-draft/coords.html#__svg__SVGPreserveAspectRatio__align>
    fn SetAlign(&self, cx: &mut JSContext, value: u16) -> ErrorResult {
        if value == 0 || value as usize >= ALIGN.len() {
            return Err(Error::NotSupported(None));
        }
        self.write(cx, value, self.read().1);
        Ok(())
    }

    /// <https://svgwg.org/svg2-draft/coords.html#__svg__SVGPreserveAspectRatio__meetOrSlice>
    fn MeetOrSlice(&self) -> u16 {
        if self.read().1 { 2 } else { 1 }
    }

    /// <https://svgwg.org/svg2-draft/coords.html#__svg__SVGPreserveAspectRatio__meetOrSlice>
    fn SetMeetOrSlice(&self, cx: &mut JSContext, value: u16) -> ErrorResult {
        if value == 0 || value > 2 {
            return Err(Error::NotSupported(None));
        }
        self.write(cx, self.read().0, value == 2);
        Ok(())
    }
}

/// <https://svgwg.org/svg2-draft/coords.html#InterfaceSVGAnimatedPreserveAspectRatio>
#[dom_struct]
pub(crate) struct SVGAnimatedPreserveAspectRatio {
    reflector_: Reflector,
    base: Dom<SVGPreserveAspectRatio>,
}

impl SVGAnimatedPreserveAspectRatio {
    pub(crate) fn of(
        cx: &mut JSContext,
        element: &SVGElement,
        name: &str,
    ) -> DomRoot<SVGAnimatedPreserveAspectRatio> {
        SVGAnimatedPreserveAspectRatio::cached(cx, element, name, 0, |cx| {
            let base = Box::new(SVGPreserveAspectRatio {
                reflector_: Reflector::new(),
                attribute: Reflected::new(element, name),
            });
            let base = reflect_dom_object(cx, base, &*element.owner_window());
            SVGAnimatedPreserveAspectRatio {
                reflector_: Reflector::new(),
                base: Dom::from_ref(&*base),
            }
        })
    }
}
base_and_animated!(
    SVGAnimatedPreserveAspectRatio,
    SVGAnimatedPreserveAspectRatioMethods,
    SVGPreserveAspectRatio
);

/// The four numbers of a `viewBox` that makes a coordinate system.
fn view_box(attribute: &Reflected) -> Option<[f64; 4]> {
    four_numbers(attribute).filter(|numbers| numbers[2] > 0. && numbers[3] > 0.)
}

fn four_numbers(attribute: &Reflected) -> Option<[f64; 4]> {
    let (numbers, whole) = list(&attribute.read()?, number);
    numbers.try_into().ok().filter(|_| whole)
}

/// <https://svgwg.org/svg2-draft/types.html#InterfaceSVGAnimatedRect>
#[dom_struct]
pub(crate) struct SVGAnimatedRect {
    reflector_: Reflector,
    attribute: Reflected,
    base: Dom<DOMRect>,
}

impl SVGAnimatedRect {
    pub(crate) fn of(
        cx: &mut JSContext,
        element: &SVGElement,
        name: &str,
    ) -> DomRoot<SVGAnimatedRect> {
        let rect = SVGAnimatedRect::cached(cx, element, name, 0, |cx| {
            let base = DOMRect::new(cx, element.owner_window().upcast(), 0., 0., 0., 0.);
            SVGAnimatedRect {
                reflector_: Reflector::new(),
                attribute: Reflected::new(element, name),
                base: Dom::from_ref(&*base),
            }
        });
        rect.base.belongs_to(&rect);
        rect
    }

    /// The numbers it has now.
    pub(crate) fn current(&self) -> [f64; 4] {
        four_numbers(&self.attribute).unwrap_or_default()
    }

    /// The page changed one of them.
    pub(crate) fn change(&self, cx: &mut JSContext, numbers: [f64; 4]) {
        let [x, y, width, height] = numbers;
        self.attribute.write(cx, format!("{x} {y} {width} {height}"));
    }
}
base_and_animated!(SVGAnimatedRect, SVGAnimatedRectMethods, DOMRect);

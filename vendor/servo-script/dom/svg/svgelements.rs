/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: the interfaces of the SVG elements that upstream Servo has
//! none for: what clips, masks, marks and filters, text on a path and the
//! elements that only describe. They are drawn as before (by resvg, from the
//! markup); this is what a page reads and changes of them.

use std::rc::Rc;

use dom_struct::dom_struct;
use html5ever::{LocalName, Prefix, local_name};
use js::context::JSContext;
use js::rust::HandleObject;
use script_bindings::num::Finite;

use crate::dom::bindings::codegen::Bindings::SVGAngleBinding::SVGAngleMethods;
use crate::dom::bindings::codegen::Bindings::SVGClipPathElementBinding::SVGClipPathElementMethods;
use crate::dom::bindings::codegen::Bindings::SVGComponentTransferFunctionElementBinding::SVGComponentTransferFunctionElementMethods;
use crate::dom::bindings::codegen::Bindings::SVGFEBlendElementBinding::SVGFEBlendElementMethods;
use crate::dom::bindings::codegen::Bindings::SVGFEColorMatrixElementBinding::SVGFEColorMatrixElementMethods;
use crate::dom::bindings::codegen::Bindings::SVGFEComponentTransferElementBinding::SVGFEComponentTransferElementMethods;
use crate::dom::bindings::codegen::Bindings::SVGFECompositeElementBinding::SVGFECompositeElementMethods;
use crate::dom::bindings::codegen::Bindings::SVGFEConvolveMatrixElementBinding::SVGFEConvolveMatrixElementMethods;
use crate::dom::bindings::codegen::Bindings::SVGFEDiffuseLightingElementBinding::SVGFEDiffuseLightingElementMethods;
use crate::dom::bindings::codegen::Bindings::SVGFEDisplacementMapElementBinding::SVGFEDisplacementMapElementMethods;
use crate::dom::bindings::codegen::Bindings::SVGFEDistantLightElementBinding::SVGFEDistantLightElementMethods;
use crate::dom::bindings::codegen::Bindings::SVGFEDropShadowElementBinding::SVGFEDropShadowElementMethods;
use crate::dom::bindings::codegen::Bindings::SVGFEFloodElementBinding::SVGFEFloodElementMethods;
use crate::dom::bindings::codegen::Bindings::SVGFEGaussianBlurElementBinding::SVGFEGaussianBlurElementMethods;
use crate::dom::bindings::codegen::Bindings::SVGFEImageElementBinding::SVGFEImageElementMethods;
use crate::dom::bindings::codegen::Bindings::SVGFEMergeElementBinding::SVGFEMergeElementMethods;
use crate::dom::bindings::codegen::Bindings::SVGFEMergeNodeElementBinding::SVGFEMergeNodeElementMethods;
use crate::dom::bindings::codegen::Bindings::SVGFEMorphologyElementBinding::SVGFEMorphologyElementMethods;
use crate::dom::bindings::codegen::Bindings::SVGFEOffsetElementBinding::SVGFEOffsetElementMethods;
use crate::dom::bindings::codegen::Bindings::SVGFEPointLightElementBinding::SVGFEPointLightElementMethods;
use crate::dom::bindings::codegen::Bindings::SVGFESpecularLightingElementBinding::SVGFESpecularLightingElementMethods;
use crate::dom::bindings::codegen::Bindings::SVGFESpotLightElementBinding::SVGFESpotLightElementMethods;
use crate::dom::bindings::codegen::Bindings::SVGFETileElementBinding::SVGFETileElementMethods;
use crate::dom::bindings::codegen::Bindings::SVGFETurbulenceElementBinding::SVGFETurbulenceElementMethods;
use crate::dom::bindings::codegen::Bindings::SVGFilterElementBinding::SVGFilterElementMethods;
use crate::dom::bindings::codegen::Bindings::SVGMarkerElementBinding::SVGMarkerElementMethods;
use crate::dom::bindings::codegen::Bindings::SVGForeignObjectElementBinding::SVGForeignObjectElementMethods;
use crate::dom::bindings::codegen::Bindings::SVGMPathElementBinding::SVGMPathElementMethods;
use crate::dom::bindings::codegen::Bindings::SVGMaskElementBinding::SVGMaskElementMethods;
use crate::dom::bindings::codegen::Bindings::SVGTextPathElementBinding::SVGTextPathElementMethods;
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::root::DomRoot;
use crate::dom::bindings::str::DOMString;
use crate::dom::document::Document;
use crate::dom::element::{Element, reflect_cross_origin_attribute, set_cross_origin_attribute};
use crate::dom::node::Node;
use crate::dom::svg::svganimationelement::SVGAnimationElement;
use crate::dom::svg::svgdata::{
    self, SVGAngle, SVGAnimatedAngle, SVGAnimatedEnumeration, SVGAnimatedNumber, svg_attributes,
};
use crate::dom::svg::svgelement::SVGElement;
use crate::dom::svg::svggraphicselement::SVGGraphicsElement;
use crate::dom::svg::svgtextcontentelement::SVGTextContentElement;

macro_rules! elements {
    ($($name:ident: $parent:ident;)+) => {$(
        #[dom_struct]
        pub(crate) struct $name {
            parent: $parent,
        }

        impl $name {
            pub(crate) fn new_inherited(
                local_name: LocalName,
                prefix: Option<Prefix>,
                document: &Document,
            ) -> $name {
                $name {
                    parent: $parent::new_inherited(local_name, prefix, document),
                }
            }
        }
    )+};
}

/// Those that a document can have, all but the one the `feFunc…` share.
macro_rules! constructors {
    ($($name:ident),+ $(,)?) => {$(
        impl $name {
            pub(crate) fn new(
                cx: &mut JSContext,
                local_name: LocalName,
                prefix: Option<Prefix>,
                document: &Document,
                proto: Option<HandleObject>,
            ) -> DomRoot<$name> {
                Node::reflect_weak_referenceable_node_with_proto(
                    cx,
                    Rc::new($name::new_inherited(local_name, prefix, document)),
                    document,
                    proto,
                )
            }
        }
    )+};
}

elements!(
    SVGClipPathElement: SVGElement;
    SVGMaskElement: SVGElement;
    SVGMarkerElement: SVGElement;
    SVGTextPathElement: SVGTextContentElement;
    SVGTitleElement: SVGElement;
    SVGDescElement: SVGElement;
    SVGMetadataElement: SVGElement;
    SVGSwitchElement: SVGGraphicsElement;
    SVGAnimateElement: SVGAnimationElement;
    SVGSetElement: SVGAnimationElement;
    SVGAnimateTransformElement: SVGAnimationElement;
    SVGAnimateMotionElement: SVGAnimationElement;
    SVGMPathElement: SVGElement;
    SVGForeignObjectElement: SVGGraphicsElement;
    SVGFilterElement: SVGElement;
    SVGFEBlendElement: SVGElement;
    SVGFEColorMatrixElement: SVGElement;
    SVGFEComponentTransferElement: SVGElement;
    SVGFECompositeElement: SVGElement;
    SVGFEConvolveMatrixElement: SVGElement;
    SVGFEDiffuseLightingElement: SVGElement;
    SVGFEDisplacementMapElement: SVGElement;
    SVGFEDropShadowElement: SVGElement;
    SVGFEFloodElement: SVGElement;
    SVGFEGaussianBlurElement: SVGElement;
    SVGFEImageElement: SVGElement;
    SVGFEMergeElement: SVGElement;
    SVGFEMorphologyElement: SVGElement;
    SVGFEOffsetElement: SVGElement;
    SVGFESpecularLightingElement: SVGElement;
    SVGFETileElement: SVGElement;
    SVGFETurbulenceElement: SVGElement;
    SVGFEMergeNodeElement: SVGElement;
    SVGFEDistantLightElement: SVGElement;
    SVGFEPointLightElement: SVGElement;
    SVGFESpotLightElement: SVGElement;
    SVGComponentTransferFunctionElement: SVGElement;
    SVGFEFuncRElement: SVGComponentTransferFunctionElement;
    SVGFEFuncGElement: SVGComponentTransferFunctionElement;
    SVGFEFuncBElement: SVGComponentTransferFunctionElement;
    SVGFEFuncAElement: SVGComponentTransferFunctionElement;
);

constructors!(
    SVGClipPathElement,
    SVGMaskElement,
    SVGMarkerElement,
    SVGTextPathElement,
    SVGTitleElement,
    SVGDescElement,
    SVGMetadataElement,
    SVGSwitchElement,
    SVGAnimateElement,
    SVGSetElement,
    SVGAnimateTransformElement,
    SVGAnimateMotionElement,
    SVGMPathElement,
    SVGForeignObjectElement,
    SVGFilterElement,
    SVGFEBlendElement,
    SVGFEColorMatrixElement,
    SVGFEComponentTransferElement,
    SVGFECompositeElement,
    SVGFEConvolveMatrixElement,
    SVGFEDiffuseLightingElement,
    SVGFEDisplacementMapElement,
    SVGFEDropShadowElement,
    SVGFEFloodElement,
    SVGFEGaussianBlurElement,
    SVGFEImageElement,
    SVGFEMergeElement,
    SVGFEMorphologyElement,
    SVGFEOffsetElement,
    SVGFESpecularLightingElement,
    SVGFETileElement,
    SVGFETurbulenceElement,
    SVGFEMergeNodeElement,
    SVGFEDistantLightElement,
    SVGFEPointLightElement,
    SVGFESpotLightElement,
    SVGFEFuncRElement,
    SVGFEFuncGElement,
    SVGFEFuncBElement,
    SVGFEFuncAElement,
);

impl SVGClipPathElementMethods<crate::DomTypeHolder> for SVGClipPathElement {
    svg_attributes!(
        ClipPathUnits, SVGAnimatedEnumeration("clipPathUnits", svgdata::UNITS, 1);
        Transform, SVGAnimatedTransformList("transform");
    );
}

impl SVGMPathElementMethods<crate::DomTypeHolder> for SVGMPathElement {
    svg_attributes!(
        Href, SVGAnimatedString("href");
    );
}

impl SVGForeignObjectElementMethods<crate::DomTypeHolder> for SVGForeignObjectElement {
    svg_attributes!(
        X, SVGAnimatedLength("x", "0");
        Y, SVGAnimatedLength("y", "0");
        Width, SVGAnimatedLength("width", "0");
        Height, SVGAnimatedLength("height", "0");
    );
}

impl SVGMaskElementMethods<crate::DomTypeHolder> for SVGMaskElement {
    svg_attributes!(
        MaskUnits, SVGAnimatedEnumeration("maskUnits", svgdata::UNITS, 2);
        MaskContentUnits, SVGAnimatedEnumeration("maskContentUnits", svgdata::UNITS, 1);
        X, SVGAnimatedLength("x", "-10%");
        Y, SVGAnimatedLength("y", "-10%");
        Width, SVGAnimatedLength("width", "120%");
        Height, SVGAnimatedLength("height", "120%");
        RequiredExtensions, SVGStringList("requiredExtensions");
        SystemLanguage, SVGStringList("systemLanguage");
    );
}

impl SVGMarkerElementMethods<crate::DomTypeHolder> for SVGMarkerElement {
    svg_attributes!(
        RefX, SVGAnimatedLength("refX", "0");
        RefY, SVGAnimatedLength("refY", "0");
        MarkerUnits, SVGAnimatedEnumeration("markerUnits", svgdata::MARKER_UNITS, 2);
        MarkerWidth, SVGAnimatedLength("markerWidth", "3");
        MarkerHeight, SVGAnimatedLength("markerHeight", "3");
        OrientType, SVGAnimatedEnumeration("orient", svgdata::ORIENT, 2);
        ViewBox, SVGAnimatedRect("viewBox");
        PreserveAspectRatio, SVGAnimatedPreserveAspectRatio("preserveAspectRatio");
    );
    svg_attributes!(OrientAngle, SVGAnimatedAngle("orient"););

    /// <https://svgwg.org/svg2-draft/painting.html#__svg__SVGMarkerElement__setOrientToAuto>
    fn SetOrientToAuto(&self, cx: &mut JSContext) {
        self.upcast::<Element>()
            .set_attribute(cx, &local_name!("orient"), "auto".to_owned().into());
    }

    /// <https://svgwg.org/svg2-draft/painting.html#__svg__SVGMarkerElement__setOrientToAngle>
    fn SetOrientToAngle(&self, cx: &mut JSContext, angle: &SVGAngle) {
        let angle = String::from(angle.ValueAsString());
        self.upcast::<Element>()
            .set_attribute(cx, &local_name!("orient"), angle.into());
    }
}

impl SVGTextPathElementMethods<crate::DomTypeHolder> for SVGTextPathElement {
    svg_attributes!(
        StartOffset, SVGAnimatedLength("startOffset", "0");
        Method, SVGAnimatedEnumeration("method", svgdata::TEXT_PATH_METHOD, 1);
        Spacing, SVGAnimatedEnumeration("spacing", svgdata::TEXT_PATH_SPACING, 2);
        Href, SVGAnimatedString("href");
    );
}

impl SVGFilterElementMethods<crate::DomTypeHolder> for SVGFilterElement {
    svg_attributes!(
        FilterUnits, SVGAnimatedEnumeration("filterUnits", svgdata::UNITS, 2);
        PrimitiveUnits, SVGAnimatedEnumeration("primitiveUnits", svgdata::UNITS, 1);
        X, SVGAnimatedLength("x", "-10%");
        Y, SVGAnimatedLength("y", "-10%");
        Width, SVGAnimatedLength("width", "120%");
        Height, SVGAnimatedLength("height", "120%");
        Href, SVGAnimatedString("href");
    );
}

impl SVGFEBlendElementMethods<crate::DomTypeHolder> for SVGFEBlendElement {
    svg_attributes!(
        In1, SVGAnimatedString("in");
        In2, SVGAnimatedString("in2");
        Mode, SVGAnimatedEnumeration("mode", svgdata::BLEND, 1);
        X, SVGAnimatedLength("x", "0%");
        Y, SVGAnimatedLength("y", "0%");
        Width, SVGAnimatedLength("width", "100%");
        Height, SVGAnimatedLength("height", "100%");
        Result, SVGAnimatedString("result");
    );
}

impl SVGFEColorMatrixElementMethods<crate::DomTypeHolder> for SVGFEColorMatrixElement {
    svg_attributes!(
        In1, SVGAnimatedString("in");
        Type, SVGAnimatedEnumeration("type", svgdata::COLOR_MATRIX, 1);
        Values, SVGAnimatedNumberList("values");
        X, SVGAnimatedLength("x", "0%");
        Y, SVGAnimatedLength("y", "0%");
        Width, SVGAnimatedLength("width", "100%");
        Height, SVGAnimatedLength("height", "100%");
        Result, SVGAnimatedString("result");
    );
}

impl SVGFEComponentTransferElementMethods<crate::DomTypeHolder> for SVGFEComponentTransferElement {
    svg_attributes!(
        In1, SVGAnimatedString("in");
        X, SVGAnimatedLength("x", "0%");
        Y, SVGAnimatedLength("y", "0%");
        Width, SVGAnimatedLength("width", "100%");
        Height, SVGAnimatedLength("height", "100%");
        Result, SVGAnimatedString("result");
    );
}

impl SVGFECompositeElementMethods<crate::DomTypeHolder> for SVGFECompositeElement {
    svg_attributes!(
        In1, SVGAnimatedString("in");
        In2, SVGAnimatedString("in2");
        Operator, SVGAnimatedEnumeration("operator", svgdata::COMPOSITE, 1);
        K1, SVGAnimatedNumber("k1", 0, 0.);
        K2, SVGAnimatedNumber("k2", 0, 0.);
        K3, SVGAnimatedNumber("k3", 0, 0.);
        K4, SVGAnimatedNumber("k4", 0, 0.);
        X, SVGAnimatedLength("x", "0%");
        Y, SVGAnimatedLength("y", "0%");
        Width, SVGAnimatedLength("width", "100%");
        Height, SVGAnimatedLength("height", "100%");
        Result, SVGAnimatedString("result");
    );
}

impl SVGFEConvolveMatrixElementMethods<crate::DomTypeHolder> for SVGFEConvolveMatrixElement {
    svg_attributes!(
        In1, SVGAnimatedString("in");
        OrderX, SVGAnimatedInteger("order", 1, 3);
        OrderY, SVGAnimatedInteger("order", 2, 3);
        KernelMatrix, SVGAnimatedNumberList("kernelMatrix");
        Divisor, SVGAnimatedNumber("divisor", 0, 1.);
        Bias, SVGAnimatedNumber("bias", 0, 0.);
        TargetX, SVGAnimatedInteger("targetX", 0, 0);
        TargetY, SVGAnimatedInteger("targetY", 0, 0);
        EdgeMode, SVGAnimatedEnumeration("edgeMode", svgdata::EDGE, 1);
        KernelUnitLengthX, SVGAnimatedNumber("kernelUnitLength", 1, 0.);
        KernelUnitLengthY, SVGAnimatedNumber("kernelUnitLength", 2, 0.);
        PreserveAlpha, SVGAnimatedBoolean("preserveAlpha");
        X, SVGAnimatedLength("x", "0%");
        Y, SVGAnimatedLength("y", "0%");
        Width, SVGAnimatedLength("width", "100%");
        Height, SVGAnimatedLength("height", "100%");
        Result, SVGAnimatedString("result");
    );
}

impl SVGFEDiffuseLightingElementMethods<crate::DomTypeHolder> for SVGFEDiffuseLightingElement {
    svg_attributes!(
        In1, SVGAnimatedString("in");
        SurfaceScale, SVGAnimatedNumber("surfaceScale", 0, 1.);
        DiffuseConstant, SVGAnimatedNumber("diffuseConstant", 0, 1.);
        KernelUnitLengthX, SVGAnimatedNumber("kernelUnitLength", 1, 0.);
        KernelUnitLengthY, SVGAnimatedNumber("kernelUnitLength", 2, 0.);
        X, SVGAnimatedLength("x", "0%");
        Y, SVGAnimatedLength("y", "0%");
        Width, SVGAnimatedLength("width", "100%");
        Height, SVGAnimatedLength("height", "100%");
        Result, SVGAnimatedString("result");
    );
}

impl SVGFEDisplacementMapElementMethods<crate::DomTypeHolder> for SVGFEDisplacementMapElement {
    svg_attributes!(
        In1, SVGAnimatedString("in");
        In2, SVGAnimatedString("in2");
        Scale, SVGAnimatedNumber("scale", 0, 0.);
        XChannelSelector, SVGAnimatedEnumeration("xChannelSelector", svgdata::CHANNEL, 4);
        YChannelSelector, SVGAnimatedEnumeration("yChannelSelector", svgdata::CHANNEL, 4);
        X, SVGAnimatedLength("x", "0%");
        Y, SVGAnimatedLength("y", "0%");
        Width, SVGAnimatedLength("width", "100%");
        Height, SVGAnimatedLength("height", "100%");
        Result, SVGAnimatedString("result");
    );
}

impl SVGFEDropShadowElementMethods<crate::DomTypeHolder> for SVGFEDropShadowElement {
    svg_attributes!(
        In1, SVGAnimatedString("in");
        Dx, SVGAnimatedNumber("dx", 0, 2.);
        Dy, SVGAnimatedNumber("dy", 0, 2.);
        StdDeviationX, SVGAnimatedNumber("stdDeviation", 1, 2.);
        StdDeviationY, SVGAnimatedNumber("stdDeviation", 2, 2.);
        X, SVGAnimatedLength("x", "0%");
        Y, SVGAnimatedLength("y", "0%");
        Width, SVGAnimatedLength("width", "100%");
        Height, SVGAnimatedLength("height", "100%");
        Result, SVGAnimatedString("result");
    );

    /// <https://drafts.csswg.org/filter-effects-1/#dom-svgfedropshadowelement-setstddeviation>
    fn SetStdDeviation(&self, cx: &mut JSContext, x: Finite<f32>, y: Finite<f32>) {
        self.upcast::<Element>().set_attribute_text(
            cx,
            &LocalName::from("stdDeviation"),
            format!("{} {}", *x, *y).into(),
        );
    }
}

impl SVGFEFloodElementMethods<crate::DomTypeHolder> for SVGFEFloodElement {
    svg_attributes!(
        X, SVGAnimatedLength("x", "0%");
        Y, SVGAnimatedLength("y", "0%");
        Width, SVGAnimatedLength("width", "100%");
        Height, SVGAnimatedLength("height", "100%");
        Result, SVGAnimatedString("result");
    );
}

impl SVGFEGaussianBlurElementMethods<crate::DomTypeHolder> for SVGFEGaussianBlurElement {
    svg_attributes!(
        In1, SVGAnimatedString("in");
        StdDeviationX, SVGAnimatedNumber("stdDeviation", 1, 0.);
        StdDeviationY, SVGAnimatedNumber("stdDeviation", 2, 0.);
        EdgeMode, SVGAnimatedEnumeration("edgeMode", svgdata::EDGE, 3);
        X, SVGAnimatedLength("x", "0%");
        Y, SVGAnimatedLength("y", "0%");
        Width, SVGAnimatedLength("width", "100%");
        Height, SVGAnimatedLength("height", "100%");
        Result, SVGAnimatedString("result");
    );

    /// <https://drafts.csswg.org/filter-effects-1/#dom-svgfegaussianblurelement-setstddeviation>
    fn SetStdDeviation(&self, cx: &mut JSContext, x: Finite<f32>, y: Finite<f32>) {
        self.upcast::<Element>().set_attribute_text(
            cx,
            &LocalName::from("stdDeviation"),
            format!("{} {}", *x, *y).into(),
        );
    }
}

impl SVGFEImageElementMethods<crate::DomTypeHolder> for SVGFEImageElement {
    svg_attributes!(
        PreserveAspectRatio, SVGAnimatedPreserveAspectRatio("preserveAspectRatio");
        X, SVGAnimatedLength("x", "0%");
        Y, SVGAnimatedLength("y", "0%");
        Width, SVGAnimatedLength("width", "100%");
        Height, SVGAnimatedLength("height", "100%");
        Result, SVGAnimatedString("result");
        Href, SVGAnimatedString("href");
    );

    /// <https://drafts.csswg.org/filter-effects-1/#element-attrdef-feimage-crossorigin>
    fn GetCrossOrigin(&self) -> Option<DOMString> {
        reflect_cross_origin_attribute(self.upcast::<Element>())
    }

    /// <https://drafts.csswg.org/filter-effects-1/#element-attrdef-feimage-crossorigin>
    fn SetCrossOrigin(&self, cx: &mut JSContext, value: Option<DOMString>) {
        set_cross_origin_attribute(cx, self.upcast::<Element>(), value);
    }
}

impl SVGFEMergeElementMethods<crate::DomTypeHolder> for SVGFEMergeElement {
    svg_attributes!(
        X, SVGAnimatedLength("x", "0%");
        Y, SVGAnimatedLength("y", "0%");
        Width, SVGAnimatedLength("width", "100%");
        Height, SVGAnimatedLength("height", "100%");
        Result, SVGAnimatedString("result");
    );
}

impl SVGFEMorphologyElementMethods<crate::DomTypeHolder> for SVGFEMorphologyElement {
    svg_attributes!(
        In1, SVGAnimatedString("in");
        Operator, SVGAnimatedEnumeration("operator", svgdata::MORPHOLOGY, 1);
        RadiusX, SVGAnimatedNumber("radius", 1, 0.);
        RadiusY, SVGAnimatedNumber("radius", 2, 0.);
        X, SVGAnimatedLength("x", "0%");
        Y, SVGAnimatedLength("y", "0%");
        Width, SVGAnimatedLength("width", "100%");
        Height, SVGAnimatedLength("height", "100%");
        Result, SVGAnimatedString("result");
    );
}

impl SVGFEOffsetElementMethods<crate::DomTypeHolder> for SVGFEOffsetElement {
    svg_attributes!(
        In1, SVGAnimatedString("in");
        Dx, SVGAnimatedNumber("dx", 0, 0.);
        Dy, SVGAnimatedNumber("dy", 0, 0.);
        X, SVGAnimatedLength("x", "0%");
        Y, SVGAnimatedLength("y", "0%");
        Width, SVGAnimatedLength("width", "100%");
        Height, SVGAnimatedLength("height", "100%");
        Result, SVGAnimatedString("result");
    );
}

impl SVGFESpecularLightingElementMethods<crate::DomTypeHolder> for SVGFESpecularLightingElement {
    svg_attributes!(
        In1, SVGAnimatedString("in");
        SurfaceScale, SVGAnimatedNumber("surfaceScale", 0, 1.);
        SpecularConstant, SVGAnimatedNumber("specularConstant", 0, 1.);
        SpecularExponent, SVGAnimatedNumber("specularExponent", 0, 1.);
        KernelUnitLengthX, SVGAnimatedNumber("kernelUnitLength", 1, 0.);
        KernelUnitLengthY, SVGAnimatedNumber("kernelUnitLength", 2, 0.);
        X, SVGAnimatedLength("x", "0%");
        Y, SVGAnimatedLength("y", "0%");
        Width, SVGAnimatedLength("width", "100%");
        Height, SVGAnimatedLength("height", "100%");
        Result, SVGAnimatedString("result");
    );
}

impl SVGFETileElementMethods<crate::DomTypeHolder> for SVGFETileElement {
    svg_attributes!(
        In1, SVGAnimatedString("in");
        X, SVGAnimatedLength("x", "0%");
        Y, SVGAnimatedLength("y", "0%");
        Width, SVGAnimatedLength("width", "100%");
        Height, SVGAnimatedLength("height", "100%");
        Result, SVGAnimatedString("result");
    );
}

impl SVGFETurbulenceElementMethods<crate::DomTypeHolder> for SVGFETurbulenceElement {
    svg_attributes!(
        BaseFrequencyX, SVGAnimatedNumber("baseFrequency", 1, 0.);
        BaseFrequencyY, SVGAnimatedNumber("baseFrequency", 2, 0.);
        NumOctaves, SVGAnimatedInteger("numOctaves", 0, 1);
        Seed, SVGAnimatedNumber("seed", 0, 0.);
        StitchTiles, SVGAnimatedEnumeration("stitchTiles", svgdata::STITCH, 2);
        Type, SVGAnimatedEnumeration("type", svgdata::TURBULENCE, 2);
        X, SVGAnimatedLength("x", "0%");
        Y, SVGAnimatedLength("y", "0%");
        Width, SVGAnimatedLength("width", "100%");
        Height, SVGAnimatedLength("height", "100%");
        Result, SVGAnimatedString("result");
    );
}

impl SVGFEMergeNodeElementMethods<crate::DomTypeHolder> for SVGFEMergeNodeElement {
    svg_attributes!(
        In1, SVGAnimatedString("in");
    );
}

impl SVGFEDistantLightElementMethods<crate::DomTypeHolder> for SVGFEDistantLightElement {
    svg_attributes!(
        Azimuth, SVGAnimatedNumber("azimuth", 0, 0.);
        Elevation, SVGAnimatedNumber("elevation", 0, 0.);
    );
}

impl SVGFEPointLightElementMethods<crate::DomTypeHolder> for SVGFEPointLightElement {
    svg_attributes!(
        X, SVGAnimatedNumber("x", 0, 0.);
        Y, SVGAnimatedNumber("y", 0, 0.);
        Z, SVGAnimatedNumber("z", 0, 0.);
    );
}

impl SVGFESpotLightElementMethods<crate::DomTypeHolder> for SVGFESpotLightElement {
    svg_attributes!(
        X, SVGAnimatedNumber("x", 0, 0.);
        Y, SVGAnimatedNumber("y", 0, 0.);
        Z, SVGAnimatedNumber("z", 0, 0.);
        PointsAtX, SVGAnimatedNumber("pointsAtX", 0, 0.);
        PointsAtY, SVGAnimatedNumber("pointsAtY", 0, 0.);
        PointsAtZ, SVGAnimatedNumber("pointsAtZ", 0, 0.);
        SpecularExponent, SVGAnimatedNumber("specularExponent", 0, 1.);
        LimitingConeAngle, SVGAnimatedNumber("limitingConeAngle", 0, 0.);
    );
}

impl SVGComponentTransferFunctionElementMethods<crate::DomTypeHolder> for SVGComponentTransferFunctionElement {
    svg_attributes!(
        Type, SVGAnimatedEnumeration("type", svgdata::TRANSFER, 1);
        TableValues, SVGAnimatedNumberList("tableValues");
        Slope, SVGAnimatedNumber("slope", 0, 1.);
        Intercept, SVGAnimatedNumber("intercept", 0, 0.);
        Amplitude, SVGAnimatedNumber("amplitude", 0, 1.);
        Exponent, SVGAnimatedNumber("exponent", 0, 1.);
        Offset, SVGAnimatedNumber("offset", 0, 0.);
    );
}

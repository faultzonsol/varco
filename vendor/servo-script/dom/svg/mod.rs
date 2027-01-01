/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

pub(crate) mod external_documents;
mod hit_test;
pub(crate) mod svgaelement;
pub(crate) mod svganimationelement;
pub(crate) mod svgcircleelement;
pub(crate) mod svgdata;
pub(crate) mod svgdefselement;
pub(crate) mod svgelement;
pub(crate) mod svgelements;
pub(crate) mod svgellipseelement;
pub(crate) mod svggelement;
pub(crate) mod svggeometryelement;
pub(crate) mod svggradientelement;
pub(crate) mod svggraphicselement;
pub(crate) mod svgimageelement;
pub(crate) mod svglineargradientelement;
pub(crate) mod svglineelement;
pub(crate) mod svgpathelement;
pub(crate) mod svgpatternelement;
pub(crate) mod svgpolygonelement;
pub(crate) mod svgpolylineelement;
pub(crate) mod svgradialgradientelement;
pub(crate) mod svgrectelement;
pub(crate) mod svgstopelement;
pub(crate) mod svgsvgelement;
pub(crate) mod svgsymbolelement;
pub(crate) mod svgtextcontentelement;
pub(crate) mod svgtextelement;
pub(crate) mod svgtextpositioningelement;
pub(crate) mod svgtspanelement;
pub(crate) mod svguseelement;

/// The generated code looks for every interface in a module of its name.
macro_rules! modules {
    ($file:ident: $($module:ident $interface:ident,)+) => {$(
        pub(crate) mod $module {
            pub(crate) use super::$file::$interface;
        }
    )+};
}

modules!(svgdata:
    svgangle SVGAngle,
    svganimatedangle SVGAnimatedAngle,
    svganimatedboolean SVGAnimatedBoolean,
    svganimatedenumeration SVGAnimatedEnumeration,
    svganimatedinteger SVGAnimatedInteger,
    svganimatedlength SVGAnimatedLength,
    svganimatedlengthlist SVGAnimatedLengthList,
    svganimatednumber SVGAnimatedNumber,
    svganimatednumberlist SVGAnimatedNumberList,
    svganimatedpreserveaspectratio SVGAnimatedPreserveAspectRatio,
    svganimatedrect SVGAnimatedRect,
    svganimatedstring SVGAnimatedString,
    svganimatedtransformlist SVGAnimatedTransformList,
    svglength SVGLength,
    svglengthlist SVGLengthList,
    svgnumber SVGNumber,
    svgnumberlist SVGNumberList,
    svgpointlist SVGPointList,
    svgpreserveaspectratio SVGPreserveAspectRatio,
    svgstringlist SVGStringList,
    svgtransform SVGTransform,
    svgtransformlist SVGTransformList,
);

modules!(svgelements:
    svgclippathelement SVGClipPathElement,
    svgmaskelement SVGMaskElement,
    svgmarkerelement SVGMarkerElement,
    svgtextpathelement SVGTextPathElement,
    svgtitleelement SVGTitleElement,
    svgdescelement SVGDescElement,
    svgmetadataelement SVGMetadataElement,
    svgswitchelement SVGSwitchElement,
    svganimateelement SVGAnimateElement,
    svgsetelement SVGSetElement,
    svganimatetransformelement SVGAnimateTransformElement,
    svganimatemotionelement SVGAnimateMotionElement,
    svgmpathelement SVGMPathElement,
    svgforeignobjectelement SVGForeignObjectElement,
    svgfilterelement SVGFilterElement,
    svgfeblendelement SVGFEBlendElement,
    svgfecolormatrixelement SVGFEColorMatrixElement,
    svgfecomponenttransferelement SVGFEComponentTransferElement,
    svgfecompositeelement SVGFECompositeElement,
    svgfeconvolvematrixelement SVGFEConvolveMatrixElement,
    svgfediffuselightingelement SVGFEDiffuseLightingElement,
    svgfedisplacementmapelement SVGFEDisplacementMapElement,
    svgfedropshadowelement SVGFEDropShadowElement,
    svgfefloodelement SVGFEFloodElement,
    svgfegaussianblurelement SVGFEGaussianBlurElement,
    svgfeimageelement SVGFEImageElement,
    svgfemergeelement SVGFEMergeElement,
    svgfemorphologyelement SVGFEMorphologyElement,
    svgfeoffsetelement SVGFEOffsetElement,
    svgfespecularlightingelement SVGFESpecularLightingElement,
    svgfetileelement SVGFETileElement,
    svgfeturbulenceelement SVGFETurbulenceElement,
    svgfemergenodeelement SVGFEMergeNodeElement,
    svgfedistantlightelement SVGFEDistantLightElement,
    svgfepointlightelement SVGFEPointLightElement,
    svgfespotlightelement SVGFESpotLightElement,
    svgcomponenttransferfunctionelement SVGComponentTransferFunctionElement,
    svgfefuncrelement SVGFEFuncRElement,
    svgfefuncgelement SVGFEFuncGElement,
    svgfefuncbelement SVGFEFuncBElement,
    svgfefuncaelement SVGFEFuncAElement,
);

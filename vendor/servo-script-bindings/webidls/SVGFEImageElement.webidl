/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// https://drafts.csswg.org/filter-effects-1/#InterfaceSVGFEImageElement
// local patch: the DOM of SVG.
[Exposed=Window]
interface SVGFEImageElement : SVGElement {
  [SameObject] readonly attribute SVGAnimatedPreserveAspectRatio preserveAspectRatio;
  [CEReactions] attribute DOMString? crossOrigin;
};
SVGFEImageElement includes SVGFilterPrimitiveStandardAttributes;
SVGFEImageElement includes SVGURIReference;

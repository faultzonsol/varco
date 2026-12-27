/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// https://drafts.csswg.org/filter-effects-1/#InterfaceSVGFEComponentTransferElement
// local patch: the DOM of SVG.
[Exposed=Window]
interface SVGFEComponentTransferElement : SVGElement {
  [SameObject] readonly attribute SVGAnimatedString in1;
};
SVGFEComponentTransferElement includes SVGFilterPrimitiveStandardAttributes;

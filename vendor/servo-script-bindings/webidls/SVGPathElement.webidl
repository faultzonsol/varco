/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// https://svgwg.org/svg2-draft/paths.html#InterfaceSVGPathElement
[Exposed=Window]
interface SVGPathElement : SVGGeometryElement {
  // local patch
  sequence<SVGPathSegment> getPathData(optional SVGPathDataSettings settings = {});
  undefined setPathData(sequence<SVGPathSegment> pathData);
};

// local patch
dictionary SVGPathDataSettings {
  boolean normalize = false;
};

// local patch
dictionary SVGPathSegment {
  required DOMString type;
  required sequence<unrestricted float> values;
};

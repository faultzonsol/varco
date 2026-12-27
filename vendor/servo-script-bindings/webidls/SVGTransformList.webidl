/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// https://svgwg.org/svg2-draft/coords.html#InterfaceSVGTransformList
// local patch: the DOM of SVG.
[Exposed=Window]
interface SVGTransformList {
  readonly attribute unsigned long length;
  readonly attribute unsigned long numberOfItems;

  undefined clear();
  SVGTransform initialize(SVGTransform newItem);
  [Throws] getter SVGTransform getItem(unsigned long index);
  SVGTransform insertItemBefore(SVGTransform newItem, unsigned long index);
  [Throws] SVGTransform replaceItem(SVGTransform newItem, unsigned long index);
  [Throws] SVGTransform removeItem(unsigned long index);
  SVGTransform appendItem(SVGTransform newItem);
  [Throws] setter undefined (unsigned long index, SVGTransform newItem);

  // Additional methods not common to other list interfaces.
  [Throws] SVGTransform createSVGTransformFromMatrix(optional DOMMatrix2DInit matrix = {});
  SVGTransform? consolidate();
};

/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// https://svgwg.org/svg2-draft/shapes.html#InterfaceSVGPointList
// local patch: the DOM of SVG.
[Exposed=Window]
interface SVGPointList {
  readonly attribute unsigned long length;
  readonly attribute unsigned long numberOfItems;

  undefined clear();
  DOMPoint initialize(DOMPoint newItem);
  [Throws] getter DOMPoint getItem(unsigned long index);
  DOMPoint insertItemBefore(DOMPoint newItem, unsigned long index);
  [Throws] DOMPoint replaceItem(DOMPoint newItem, unsigned long index);
  [Throws] DOMPoint removeItem(unsigned long index);
  DOMPoint appendItem(DOMPoint newItem);
  [Throws] setter undefined (unsigned long index, DOMPoint newItem);
};

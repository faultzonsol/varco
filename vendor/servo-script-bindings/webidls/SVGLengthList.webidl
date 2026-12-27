/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// https://svgwg.org/svg2-draft/types.html#InterfaceSVGLengthList
// local patch: the DOM of SVG.
[Exposed=Window]
interface SVGLengthList {
  readonly attribute unsigned long length;
  readonly attribute unsigned long numberOfItems;

  undefined clear();
  SVGLength initialize(SVGLength newItem);
  [Throws] getter SVGLength getItem(unsigned long index);
  SVGLength insertItemBefore(SVGLength newItem, unsigned long index);
  [Throws] SVGLength replaceItem(SVGLength newItem, unsigned long index);
  [Throws] SVGLength removeItem(unsigned long index);
  SVGLength appendItem(SVGLength newItem);
  [Throws] setter undefined (unsigned long index, SVGLength newItem);
};

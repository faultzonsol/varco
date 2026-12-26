/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// local patch
// https://html.spec.whatwg.org/multipage/#htmlallcollection
// Its objects are `undefined` to `typeof`, `==` and in conditions: that is in
// what class they are (`emulates_undefined` in wrap.rs).
// TODO: `document.all(…)`, and an HTMLCollection of those with the same name.
[Exposed=Window, LegacyUnenumerableNamedProperties]
interface HTMLAllCollection {
  readonly attribute unsigned long length;
  getter Element? (unsigned long index);
  getter Element? namedItem(DOMString name);
  Element? item(optional DOMString nameOrIndex);
};

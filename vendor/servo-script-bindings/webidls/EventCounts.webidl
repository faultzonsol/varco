/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// local patch
// https://w3c.github.io/event-timing/#sec-event-counts
[Exposed=Window]
interface EventCounts {
    readonly maplike<DOMString, unsigned long long>;
};

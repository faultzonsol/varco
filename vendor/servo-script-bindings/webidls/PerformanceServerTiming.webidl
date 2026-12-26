/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// local patch
// https://w3c.github.io/server-timing/#the-performanceservertiming-interface
[Exposed=(Window,Worker)]
interface PerformanceServerTiming {
    readonly attribute DOMString name;
    readonly attribute DOMHighResTimeStamp duration;
    readonly attribute DOMString description;
    [Default] object toJSON();
};

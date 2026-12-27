/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch.

use dom_struct::dom_struct;
use js::context::JSContext;
use script_bindings::reflector::{Reflector, reflect_dom_object};

use crate::dom::bindings::codegen::Bindings::BarPropBinding::BarPropMethods;
use crate::dom::bindings::root::DomRoot;
use crate::dom::window::Window;

/// <https://html.spec.whatwg.org/multipage/#barprop>
#[dom_struct]
pub(crate) struct BarProp {
    reflector_: Reflector,
}

impl BarProp {
    pub(crate) fn new(cx: &mut JSContext, window: &Window) -> DomRoot<BarProp> {
        let bar = BarProp {
            reflector_: Reflector::new(),
        };
        reflect_dom_object(cx, Box::new(bar), window)
    }
}

impl BarPropMethods<crate::DomTypeHolder> for BarProp {
    /// <https://html.spec.whatwg.org/multipage/#dom-barprop-visible>
    /// Only false in a window that `window.open()` made as a popup: here it
    /// makes a tab like any other.
    fn Visible(&self) -> bool {
        true
    }
}

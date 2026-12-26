/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::cell::Cell;

use content_security_policy::sandboxing_directive::SandboxingFlagSet;
use dom_struct::dom_struct;
use js::context::JSContext;
use script_bindings::reflector::reflect_dom_object;
use stylo_atoms::atom;

use crate::dom::bindings::codegen::Bindings::DocumentBinding::{
    DocumentMethods, DocumentVisibilityState,
};
use crate::dom::bindings::codegen::Bindings::ScreenOrientationBinding::{
    OrientationLockType, OrientationType, ScreenOrientationMethods,
};
use crate::dom::bindings::codegen::Bindings::WindowBinding::WindowMethods;
use crate::dom::bindings::error::{Error, Fallible};
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::reflector::DomGlobal;
use crate::dom::bindings::root::DomRoot;
use crate::dom::eventtarget::EventTarget;
use crate::dom::promise::{Promise, RootedPromise};
use crate::dom::window::Window;

/// local patch: <https://w3c.github.io/screen-orientation/#screenorientation-interface>
///
/// The screen is a computer's monitor: its natural orientation is landscape, and the
/// current one follows from its size. Pages can't rotate it, so `lock()` is not supported.
#[dom_struct]
pub(crate) struct ScreenOrientation {
    eventtarget: EventTarget,
    /// The `[[type]]` slot; `[[angle]]` follows from it.
    orientation_type: Cell<OrientationType>,
}

impl ScreenOrientation {
    pub(crate) fn new(
        cx: &mut JSContext,
        window: &Window,
        portrait: bool,
    ) -> DomRoot<ScreenOrientation> {
        reflect_dom_object(
            cx,
            Box::new(ScreenOrientation {
                eventtarget: EventTarget::new_inherited(),
                orientation_type: Cell::new(Self::type_of(portrait)),
            }),
            window,
        )
    }

    fn type_of(portrait: bool) -> OrientationType {
        if portrait {
            OrientationType::Portrait_primary
        } else {
            OrientationType::Landscape_primary
        }
    }

    /// <https://w3c.github.io/screen-orientation/#dfn-screen-orientation-change-steps>
    pub(crate) fn update(&self, cx: &mut JSContext, portrait: bool) {
        if self.global().as_window().Document().VisibilityState() ==
            DocumentVisibilityState::Hidden
        {
            return;
        }
        let current = Self::type_of(portrait);
        if self.orientation_type.replace(current) != current {
            self.upcast::<EventTarget>().fire_event(cx, atom!("change"));
        }
    }

    /// <https://w3c.github.io/screen-orientation/#dfn-common-safety-checks>
    fn common_safety_checks(&self) -> Fallible<()> {
        let document = self.global().as_window().Document();
        if !document.is_fully_active() {
            return Err(Error::InvalidState(Some(
                "The document is not fully active".into(),
            )));
        }
        if document.has_active_sandboxing_flag(
            SandboxingFlagSet::SANDBOXED_ORIENTATION_LOCK_BROWSING_CONTEXT_FLAG,
        ) {
            return Err(Error::Security(Some(
                "The document is sandboxed without allow-orientation-lock".into(),
            )));
        }
        if document.VisibilityState() == DocumentVisibilityState::Hidden {
            return Err(Error::Security(Some("The document is hidden".into())));
        }
        Ok(())
    }
}

impl ScreenOrientationMethods<crate::DomTypeHolder> for ScreenOrientation {
    /// <https://w3c.github.io/screen-orientation/#lock-method>
    fn Lock(&self, cx: &mut JSContext, _orientation: OrientationLockType) -> RootedPromise {
        let error = self
            .common_safety_checks()
            .err()
            .unwrap_or(Error::NotSupported(Some(
                "This screen's orientation can't be locked".into(),
            )));
        let promise = Promise::new(cx, &self.global());
        promise.reject_error(cx, error);
        promise
    }

    /// <https://w3c.github.io/screen-orientation/#unlock-method>
    fn Unlock(&self) -> Fallible<()> {
        // There is never a lock to undo.
        self.common_safety_checks()
    }

    /// <https://w3c.github.io/screen-orientation/#type-attribute>
    fn Type(&self) -> OrientationType {
        self.orientation_type.get()
    }

    /// <https://w3c.github.io/screen-orientation/#angle-attribute>
    fn Angle(&self) -> u16 {
        // From the values list for a natural landscape orientation.
        match self.orientation_type.get() {
            OrientationType::Landscape_primary => 0,
            OrientationType::Portrait_primary => 90,
            OrientationType::Landscape_secondary => 180,
            OrientationType::Portrait_secondary => 270,
        }
    }

    // <https://w3c.github.io/screen-orientation/#onchange-event-handler-attribute>
    event_handler!(change, GetOnchange, SetOnchange);
}

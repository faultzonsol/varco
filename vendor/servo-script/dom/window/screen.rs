/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::cell::Cell;

use dom_struct::dom_struct;
use embedder_traits::{EmbedderMsg, ScreenMetrics};
use js::context::JSContext;
use script_bindings::reflector::reflect_dom_object;
use servo_base::generic_channel;
use stylo_atoms::atom;

use crate::dom::bindings::codegen::Bindings::ScreenBinding::ScreenMethods;
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::num::Finite;
use crate::dom::bindings::root::{Dom, DomRoot, MutNullableDom};
use crate::dom::eventtarget::EventTarget;
use crate::dom::window::Window;
use crate::dom::window::screenorientation::ScreenOrientation;

#[dom_struct]
pub(crate) struct Screen {
    eventtarget: EventTarget,
    /// local patch: the sizes the page last read, to tell it when they change.
    last_metrics: Cell<Option<(i32, i32, i32, i32)>>,
    window: Dom<Window>,
    orientation: MutNullableDom<ScreenOrientation>,
}

impl Screen {
    fn new_inherited(window: &Window) -> Screen {
        Screen {
            eventtarget: EventTarget::new_inherited(),
            last_metrics: Cell::new(None),
            window: Dom::from_ref(window),
            orientation: Default::default(),
        }
    }

    pub(crate) fn new(cx: &mut JSContext, window: &Window) -> DomRoot<Screen> {
        reflect_dom_object(cx, Box::new(Screen::new_inherited(window)), window)
    }

    /// Retrives [`ScreenMetrics`] from the embedder.
    fn screen_metrics(&self) -> ScreenMetrics {
        let (sender, receiver) = generic_channel::channel().expect("Failed to create IPC channel!");

        self.window.send_to_embedder(EmbedderMsg::GetScreenMetrics(
            self.window.webview_id(),
            sender,
        ));

        let metrics = receiver.recv().unwrap_or_default();
        self.last_metrics.set(Some((
            metrics.screen_size.width,
            metrics.screen_size.height,
            metrics.available_size.width,
            metrics.available_size.height,
        )));
        metrics
    }

    /// Whether the screen is taller than wide.
    fn is_portrait(&self) -> bool {
        let size = self.screen_metrics().screen_size;
        size.height > size.width
    }

    /// The screen may have been rotated: tell `screen.orientation`, if the page has it.
    pub(crate) fn update_orientation(&self, cx: &mut JSContext) {
        let before = self.last_metrics.get();
        if let Some(orientation) = self.orientation.get() {
            orientation.update(cx, self.is_portrait());
        }
        // local patch: <https://w3c.github.io/window-management/#dom-screen-onchange>
        if before.is_none() {
            return;
        }
        self.screen_metrics();
        if self.last_metrics.get() != before {
            self.upcast::<EventTarget>()
                .fire_event(cx, atom!("change"));
        }
    }
}

impl ScreenMethods<crate::DomTypeHolder> for Screen {
    // local patch: <https://w3c.github.io/window-management/#dom-screen-onchange>
    event_handler!(change, GetOnchange, SetOnchange);

    /// local patch: the window is at the screen's corner.
    fn AvailLeft(&self) -> i32 {
        0
    }

    /// local patch: see AvailLeft.
    fn AvailTop(&self) -> i32 {
        0
    }

    /// <https://w3c.github.io/screen-orientation/#extensions-to-the-screen-interface>
    fn Orientation(&self, cx: &mut JSContext) -> DomRoot<ScreenOrientation> {
        self.orientation
            .or_init(|| ScreenOrientation::new(cx, &self.window, self.is_portrait()))
    }

    /// <https://drafts.csswg.org/cssom-view/#dom-screen-availwidth>
    fn AvailWidth(&self) -> Finite<f64> {
        Finite::wrap(self.screen_metrics().available_size.width as f64)
    }

    /// <https://drafts.csswg.org/cssom-view/#dom-screen-availheight>
    fn AvailHeight(&self) -> Finite<f64> {
        Finite::wrap(self.screen_metrics().available_size.height as f64)
    }

    /// <https://drafts.csswg.org/cssom-view/#dom-screen-width>
    fn Width(&self) -> Finite<f64> {
        Finite::wrap(self.screen_metrics().screen_size.width as f64)
    }

    /// <https://drafts.csswg.org/cssom-view/#dom-screen-height>
    fn Height(&self) -> Finite<f64> {
        Finite::wrap(self.screen_metrics().screen_size.height as f64)
    }

    /// <https://drafts.csswg.org/cssom-view/#dom-screen-colordepth>
    fn ColorDepth(&self) -> u32 {
        24
    }

    /// <https://drafts.csswg.org/cssom-view/#dom-screen-pixeldepth>
    fn PixelDepth(&self) -> u32 {
        24
    }
}

/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: the calendar of a date field is drawn by the app (crates/engine tells it,
//! by its own means), as the menu of a `<select>` is. Servo's embedders have no such control, so the
//! question goes as the one for a keyboard of dates (datetime_widget.rs) and the answer comes
//! here (`script_traits::apart`). The app calls the `pub` functions.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use embedder_traits::RgbColor;
use script_traits::apart::{self, ToPages};
use servo_base::id::WebViewId;

use crate::dom::bindings::refcounted::Trusted;
use crate::dom::html::form_controls::htmlinputelement::HTMLInputElement;
use crate::tasks::task_source::SendableTaskSource;

/// Colours gone over that the page has not heard yet, in their order.
type Passed = Arc<Mutex<Vec<RgbColor>>>;

type Asking = (Trusted<HTMLInputElement>, SendableTaskSource, Passed);

static ASKING: Mutex<Option<HashMap<WebViewId, Asking>>> = Mutex::new(None);

pub(crate) fn ask(webview: WebViewId, field: Trusted<HTMLInputElement>, tasks: SendableTaskSource) {
    let mut asking = ASKING.lock().unwrap_or_else(|e| e.into_inner());
    asking.get_or_insert_default().insert(webview, (field, tasks, Passed::default()));
}

/// The person goes over a colour in the panel of the colour field of `webview` (local patch):
/// the page has it at once, as in other browsers. The one the panel closes with goes
/// through Servo's own control, by another way that may be shorter: see [`passed`].
pub fn color_passed(webview: WebViewId, color: [u8; 3]) {
    apart::tell_pages(ToPages::ColorPassed(webview, color));
}

pub(crate) fn passes(webview: WebViewId, [red, green, blue]: [u8; 3]) {
    let asking = ASKING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((field, tasks, passed)) = asking.as_ref().and_then(|asking| asking.get(&webview)) {
        passed.lock().unwrap_or_else(|e| e.into_inner()).push(RgbColor { red, green, blue });
        let (field, passed) = (field.clone(), passed.clone());
        tasks.queue(task!(color_passed: move |cx| {
            let field = field.root();
            for color in take(&passed) {
                field.color_picked(cx, color, false);
            }
        }));
    }
}

/// The colours the person went over in the panel of `webview` that its page has not heard yet:
/// they come before the one the panel closes with.
pub(crate) fn passed(webview: WebViewId) -> Vec<RgbColor> {
    let asking = ASKING.lock().unwrap_or_else(|e| e.into_inner());
    asking.as_ref().and_then(|asking| asking.get(&webview)).map_or(Vec::new(), |(.., passed)| take(passed))
}

fn take(passed: &Passed) -> Vec<RgbColor> {
    std::mem::take(&mut *passed.lock().unwrap_or_else(|e| e.into_inner()))
}

/// The picker of `webview` is closed: its field may go.
pub(crate) fn closed(webview: WebViewId) {
    picked(webview, None);
}

/// What the person chose for the field of `webview` that asked last: a date, a time, both with
/// a "T" between, or "" for none. `None`: they closed the calendar, or the page is gone.
pub fn date_picked(webview: WebViewId, value: Option<String>) {
    apart::tell_pages(ToPages::DatePicked(webview, value));
}

pub(crate) fn picked(webview: WebViewId, value: Option<String>) {
    let mut asking = ASKING.lock().unwrap_or_else(|e| e.into_inner());
    let asked = asking.as_mut().and_then(|asking| asking.remove(&webview));
    drop(asking);
    if let (Some((field, tasks, _)), Some(value)) = (asked, value) {
        tasks.queue(task!(date_picked: move |cx| {
            field.root().date_picked(cx, &value);
        }));
    }
}

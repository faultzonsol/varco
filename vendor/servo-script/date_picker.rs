/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: the calendar of a date field is drawn by the app (crates/engine tells it,
//! by its own means), as the menu of a `<select>` is. Servo's embedders have no such control, so the
//! question goes as the one for a keyboard of dates (datetime_widget.rs) and the answer comes
//! here. Script threads run in the app's own process.

use std::collections::HashMap;
use std::sync::Mutex;

use embedder_traits::RgbColor;
use servo_base::id::WebViewId;

use crate::dom::bindings::refcounted::Trusted;
use crate::dom::html::form_controls::htmlinputelement::HTMLInputElement;
use crate::tasks::task_source::SendableTaskSource;

type Asking = (Trusted<HTMLInputElement>, SendableTaskSource);

static ASKING: Mutex<Option<HashMap<WebViewId, Asking>>> = Mutex::new(None);

pub(crate) fn ask(webview: WebViewId, field: Trusted<HTMLInputElement>, tasks: SendableTaskSource) {
    let mut asking = ASKING.lock().unwrap_or_else(|e| e.into_inner());
    asking.get_or_insert_default().insert(webview, (field, tasks));
}

/// The person goes over a colour in the panel of the colour field of `webview` (local patch):
/// the page has it at once, as in other browsers. The one the panel closes with goes
/// through Servo's own control.
pub fn color_passed(webview: WebViewId, [red, green, blue]: [u8; 3]) {
    let asking = ASKING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((field, tasks)) = asking.as_ref().and_then(|asking| asking.get(&webview)) {
        let field = field.clone();
        tasks.queue(task!(color_passed: move |cx| {
            field.root().color_picked(cx, RgbColor { red, green, blue }, false);
        }));
    }
}

/// The picker of `webview` is closed: its field may go.
pub(crate) fn closed(webview: WebViewId) {
    date_picked(webview, None);
}

/// What the person chose for the field of `webview` that asked last: a date, a time, both with
/// a "T" between, or "" for none. `None`: they closed the calendar, or the page is gone.
pub fn date_picked(webview: WebViewId, value: Option<String>) {
    let mut asking = ASKING.lock().unwrap_or_else(|e| e.into_inner());
    let asked = asking.as_mut().and_then(|asking| asking.remove(&webview));
    drop(asking);
    if let (Some((field, tasks)), Some(value)) = (asked, value) {
        tasks.queue(task!(date_picked: move |cx| {
            field.root().date_picked(cx, &value);
        }));
    }
}

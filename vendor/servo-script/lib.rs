/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

#![cfg_attr(crown, feature(register_tool))]
#![deny(unsafe_code)]
#![doc = "The script crate contains all matters DOM."]
// Register the linter `crown`, which is the Servo-specific linter for the script crate.
#![cfg_attr(crown, register_tool(crown))]

// These are used a lot so let's keep them for now
#[macro_use]
extern crate js;
#[macro_use]
extern crate jstraceable_derive;
#[macro_use]
extern crate log;
#[macro_use]
extern crate malloc_size_of_derive;
#[macro_use]
extern crate stylo_atoms;

#[macro_use]
mod tasks;

#[macro_use]
extern crate script_bindings;

pub(crate) mod conversions;
mod automation;
pub use automation::{
    Failure, Unshown, forget, has_arrived, new_player, popup_sandbox, set_automated,
    set_card_decodes, set_page_on_screen, take_failure, take_unshown, want_download,
};
pub use script_traits::apart::open_in_sandbox;
mod kept;
pub use kept::{answer_pages, forget_caches, forget_service_workers};
mod notifications;
pub use notifications::{
    NotificationNews, NotificationRequest, ShownNotification, notification_news,
    notification_question_done, on_notification_request, set_notification_choices,
};
mod date_picker;
pub use date_picker::{color_passed, date_picked};
mod css;
mod fetch;
#[macro_use]
mod dom;
pub(crate) use dom::canvas_context;
mod drag;
mod engine;
mod event_loop;
pub mod layout_dom;
pub(crate) mod messaging;
pub(crate) mod mime;
mod navigation;
mod realms;
mod routed_promise;
mod runtime;
mod scripting;
pub mod test;
mod unminify;
mod url;
mod window_named_properties;
mod xpath;

pub use event_loop::script_thread::ScriptThread;
pub(crate) use script_bindings::DomTypes;
pub(crate) use script_bindings::reflector::{DomObject, MutDomObject, Reflector};

pub(crate) use crate::dom::bindings::codegen::DomTypeHolder::DomTypeHolder;
// These trait exports are public, because they are used in the DOM bindings.
// Since they are used in derive macros,
// it is useful that they are accessible at the root of the crate.
pub(crate) use crate::dom::bindings::inheritance::HasParent;
pub(crate) use crate::dom::bindings::trace::{CustomTraceable, JSTraceable};
pub use crate::dom::html::form_controls::input_type::submit_input_type::DEFAULT_SUBMIT_VALUE as HTML_INPUT_TYPE_SUBMIT_DEFAULT_VALUE;
pub use crate::dom::serviceworker::serviceworker_manager::ServiceWorkerManager;
pub use crate::engine::handle::JSEngineSetup;
pub use crate::engine::init::{init, raise_file_handle_limit};

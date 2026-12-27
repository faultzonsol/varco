/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use dom_struct::dom_struct;
use js::context::JSContext;
use js::jsapi::JSObject;
use js::rust::{CustomAutoRooterGuard, HandleValue};
use script_bindings::reflector::Reflector;
use servo_url::ServoUrl;
use uuid::Uuid;

use super::serviceworker_manager::{ClientInfo, ToManager};
use crate::dom::bindings::codegen::Bindings::ClientBinding::{
    ClientMethods, ClientType, FrameType,
};
use crate::dom::bindings::codegen::Bindings::MessagePortBinding::StructuredSerializeOptions;
use crate::dom::bindings::error::ErrorResult;
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::reflector::DomGlobal;
use crate::dom::bindings::root::DomRoot;
use crate::dom::bindings::str::{DOMString, USVString};
use crate::dom::bindings::structuredclone;
use crate::dom::serviceworkerglobalscope::ServiceWorkerGlobalScope;
use crate::dom::windowclient::WindowClient;

/// <https://w3c.github.io/ServiceWorker/#client>. local patch: a page, as the manager knows it.
#[dom_struct]
pub(crate) struct Client {
    reflector_: Reflector,
    #[no_trace]
    #[ignore_malloc_size_of = "It is not on the heap"]
    id: Uuid,
    #[no_trace]
    url: ServoUrl,
    is_top_level: bool,
}

impl Client {
    pub(super) fn new_inherited(info: ClientInfo) -> Client {
        Client {
            reflector_: Reflector::new(),
            id: info.id,
            url: info.url,
            is_top_level: info.is_top_level,
        }
    }

    /// The object for a page.
    pub(crate) fn of(
        cx: &mut JSContext,
        worker: &ServiceWorkerGlobalScope,
        info: ClientInfo,
    ) -> DomRoot<Client> {
        DomRoot::upcast(WindowClient::new(cx, worker, info))
    }

    /// <https://w3c.github.io/ServiceWorker/#dom-client-postmessage-message-options>
    fn post_message_impl(
        &self,
        cx: &mut JSContext,
        message: HandleValue,
        transfer: CustomAutoRooterGuard<Vec<*mut JSObject>>,
    ) -> ErrorResult {
        let data = structuredclone::write(cx, message, Some(transfer))?;
        if let Some(worker) = self.global().downcast::<ServiceWorkerGlobalScope>() {
            worker.tell_manager(ToManager::MessageToClient {
                worker: worker.worker_id(),
                client: self.id,
                data,
            });
        }
        Ok(())
    }
}

impl ClientMethods<crate::DomTypeHolder> for Client {
    /// <https://w3c.github.io/ServiceWorker/#dom-client-postmessage>
    fn PostMessage(
        &self,
        cx: &mut JSContext,
        message: HandleValue,
        transfer: CustomAutoRooterGuard<Vec<*mut JSObject>>,
    ) -> ErrorResult {
        self.post_message_impl(cx, message, transfer)
    }

    /// <https://w3c.github.io/ServiceWorker/#dom-client-postmessage-message-options>
    fn PostMessage_(
        &self,
        cx: &mut JSContext,
        message: HandleValue,
        options: &StructuredSerializeOptions,
    ) -> ErrorResult {
        auto_root!(&in(cx) let guard =
            options
                .transfer
                .iter()
                .map(|js| js.get())
                .collect::<Vec<_>>());
        self.post_message_impl(cx, message, guard)
    }

    /// <https://w3c.github.io/ServiceWorker/#client-url-attribute>
    fn Url(&self) -> USVString {
        USVString(self.url.as_str().to_owned())
    }

    /// <https://w3c.github.io/ServiceWorker/#client-frametype>
    fn FrameType(&self) -> FrameType {
        if self.is_top_level {
            FrameType::Top_level
        } else {
            FrameType::Nested
        }
    }

    /// <https://w3c.github.io/ServiceWorker/#client-id>
    fn Id(&self) -> DOMString {
        self.id.to_string().into()
    }

    /// <https://w3c.github.io/ServiceWorker/#client-type>
    fn Type(&self) -> ClientType {
        ClientType::Window
    }
}

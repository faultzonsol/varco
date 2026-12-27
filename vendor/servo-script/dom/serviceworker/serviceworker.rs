/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::cell::Cell;

use dom_struct::dom_struct;
use js::context::JSContext;
use js::jsapi::JSObject;
use js::rust::{CustomAutoRooterGuard, HandleValue};
use script_bindings::cell::DomRefCell;
use script_bindings::reflector::reflect_dom_object;
use servo_base::id::ServiceWorkerId;
use servo_constellation_traits::{
    DOMMessage, ScriptToConstellationMessage, ServiceWorkerInfo,
    ServiceWorkerState as ConstellationServiceWorkerState,
};
use servo_url::ServoUrl;

use crate::dom::abstractworker::SimpleWorkerErrorHandler;
use crate::dom::bindings::codegen::Bindings::MessagePortBinding::StructuredSerializeOptions;
use crate::dom::bindings::codegen::Bindings::ServiceWorkerBinding::{
    ServiceWorkerMethods, ServiceWorkerState,
};
use crate::dom::bindings::error::{Error, ErrorResult};
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::refcounted::Trusted;
use crate::dom::bindings::reflector::DomGlobal;
use crate::dom::bindings::root::DomRoot;
use crate::dom::bindings::str::USVString;
use crate::dom::bindings::structuredclone;
use crate::dom::eventtarget::EventTarget;
use crate::dom::globalscope::GlobalScope;
use crate::tasks::task::TaskOnce;

pub(crate) type TrustedServiceWorkerAddress = Trusted<ServiceWorker>;

#[dom_struct]
pub(crate) struct ServiceWorker {
    eventtarget: EventTarget,
    script_url: DomRefCell<String>,
    #[no_trace]
    scope_url: ServoUrl,
    state: Cell<ServiceWorkerState>,
    #[no_trace]
    worker_id: ServiceWorkerId,
}

fn state_of(state: &ConstellationServiceWorkerState) -> ServiceWorkerState {
    match state {
        // (No page is told of a worker before it is being installed.)
        ConstellationServiceWorkerState::Parsed | ConstellationServiceWorkerState::Installing => {
            ServiceWorkerState::Installing
        },
        ConstellationServiceWorkerState::Installed => ServiceWorkerState::Installed,
        ConstellationServiceWorkerState::Activating => ServiceWorkerState::Activating,
        ConstellationServiceWorkerState::Activated => ServiceWorkerState::Activated,
        ConstellationServiceWorkerState::Redundant => ServiceWorkerState::Redundant,
    }
}

impl ServiceWorker {
    fn new_inherited(info: &ServiceWorkerInfo, scope_url: ServoUrl) -> ServiceWorker {
        ServiceWorker {
            eventtarget: EventTarget::new_inherited(),
            script_url: DomRefCell::new(info.script_url.as_str().to_owned()),
            state: Cell::new(state_of(&info.state)),
            scope_url,
            worker_id: info.id,
        }
    }

    pub(crate) fn new(
        cx: &mut js::context::JSContext,
        global: &GlobalScope,
        info: &ServiceWorkerInfo,
        scope_url: ServoUrl,
    ) -> DomRoot<ServiceWorker> {
        reflect_dom_object(
            cx,
            Box::new(ServiceWorker::new_inherited(info, scope_url)),
            global,
        )
    }

    pub(crate) fn dispatch_simple_error(cx: &mut JSContext, address: TrustedServiceWorkerAddress) {
        let service_worker = address.root();
        service_worker.upcast().fire_event(cx, atom!("error"));
    }

    pub(crate) fn get_script_url(&self) -> ServoUrl {
        ServoUrl::parse(&self.script_url.borrow().clone()).unwrap()
    }

    /// <https://w3c.github.io/ServiceWorker/#update-worker-state>
    pub(crate) fn set_state(&self, cx: &mut JSContext, state: &ConstellationServiceWorkerState) {
        let state = state_of(state);
        if self.state.replace(state) != state {
            self.upcast::<EventTarget>()
                .fire_event(cx, atom!("statechange"));
        }
    }

    /// <https://w3c.github.io/ServiceWorker/#service-worker-postmessage>
    fn post_message_impl(
        &self,
        cx: &mut JSContext,
        message: HandleValue,
        transfer: CustomAutoRooterGuard<Vec<*mut JSObject>>,
    ) -> ErrorResult {
        // Step 1
        if let ServiceWorkerState::Redundant = self.state.get() {
            return Err(Error::InvalidState(None));
        }
        // Step 7
        let data = structuredclone::write(cx, message, Some(transfer))?;
        let incumbent = GlobalScope::incumbent().expect("no incumbent global?");
        let pipeline_id = incumbent.pipeline_id();
        let msg_vec = DOMMessage {
            origin: incumbent.origin().immutable().clone(),
            pipeline_id,
            data,
        };
        let _ = self.global().script_to_constellation_chan().send(
            ScriptToConstellationMessage::ForwardDOMMessage(
                msg_vec,
                self.scope_url.clone(),
                self.worker_id,
            ),
        );
        Ok(())
    }
}

impl ServiceWorkerMethods<crate::DomTypeHolder> for ServiceWorker {
    /// <https://w3c.github.io/ServiceWorker/#service-worker-state-attribute>
    fn State(&self) -> ServiceWorkerState {
        self.state.get()
    }

    /// <https://w3c.github.io/ServiceWorker/#service-worker-url-attribute>
    fn ScriptURL(&self) -> USVString {
        USVString(self.script_url.borrow().clone())
    }

    /// <https://w3c.github.io/ServiceWorker/#service-worker-postmessage>
    fn PostMessage(
        &self,
        cx: &mut JSContext,
        message: HandleValue,
        transfer: CustomAutoRooterGuard<Vec<*mut JSObject>>,
    ) -> ErrorResult {
        self.post_message_impl(cx, message, transfer)
    }

    /// <https://w3c.github.io/ServiceWorker/#service-worker-postmessage>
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

    // https://w3c.github.io/ServiceWorker/#service-worker-container-onerror-attribute
    event_handler!(error, GetOnerror, SetOnerror);

    // https://w3c.github.io/ServiceWorker/#ref-for-service-worker-onstatechange-attribute-1
    event_handler!(statechange, GetOnstatechange, SetOnstatechange);
}

impl TaskOnce for SimpleWorkerErrorHandler<ServiceWorker> {
    #[cfg_attr(crown, expect(crown::unrooted_must_root))]
    fn run_once(self, cx: &mut JSContext) {
        ServiceWorker::dispatch_simple_error(cx, self.addr);
    }
}

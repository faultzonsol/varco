/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: the pages of a service worker's origin, as it sees them.

use dom_struct::dom_struct;
use js::context::JSContext;
use script_bindings::reflector::{Reflector, reflect_dom_object};

use super::serviceworker_manager::{ClientInfo, ToManager};
use crate::dom::bindings::codegen::Bindings::ClientBinding::ClientType;
use crate::dom::bindings::codegen::Bindings::ClientsBinding::{ClientQueryOptions, ClientsMethods};
use crate::dom::bindings::error::Error;
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::reflector::DomGlobal;
use crate::dom::bindings::root::DomRoot;
use crate::dom::bindings::str::{DOMString, USVString};
use crate::dom::client::Client;
use crate::dom::promise::{Promise, RootedPromise};
use crate::dom::serviceworkerglobalscope::ServiceWorkerGlobalScope;

/// <https://w3c.github.io/ServiceWorker/#clients-interface>
#[dom_struct]
pub(crate) struct Clients {
    reflector_: Reflector,
}

impl Clients {
    pub(crate) fn new(cx: &mut JSContext, worker: &ServiceWorkerGlobalScope) -> DomRoot<Clients> {
        reflect_dom_object(
            cx,
            Box::new(Clients {
                reflector_: Reflector::new(),
            }),
            worker,
        )
    }

    fn worker(&self) -> DomRoot<ServiceWorkerGlobalScope> {
        DomRoot::downcast(self.global()).expect("Only service workers have clients")
    }

    fn all(&self) -> Vec<ClientInfo> {
        self.worker()
            .ask_manager(ToManager::Clients)
            .unwrap_or_default()
    }
}

impl ClientsMethods<crate::DomTypeHolder> for Clients {
    /// <https://w3c.github.io/ServiceWorker/#clients-get>
    fn Get(&self, cx: &mut JSContext, id: DOMString) -> RootedPromise {
        let promise = Promise::new(cx, &self.global());
        let id = id.str().to_owned();
        match self.all().into_iter().find(|info| info.id.to_string() == id) {
            Some(info) => {
                let client = Client::of(cx, &self.worker(), info);
                promise.resolve_native(cx, &client);
            },
            None => promise.resolve_native(cx, &()),
        }
        promise
    }

    /// <https://w3c.github.io/ServiceWorker/#clients-matchall>
    fn MatchAll(&self, cx: &mut JSContext, options: &ClientQueryOptions) -> RootedPromise {
        let promise = Promise::new(cx, &self.global());
        let worker = self.worker();
        // Workers are not clients of their own yet.
        let is_of_windows = matches!(options.type_, ClientType::Window | ClientType::All);
        let clients: Vec<_> = self
            .all()
            .into_iter()
            .filter(|info| is_of_windows && (info.is_controlled || options.includeUncontrolled))
            .map(|info| Client::of(cx, &worker, info))
            .collect();
        promise.resolve_native(cx, &clients);
        promise
    }

    /// <https://w3c.github.io/ServiceWorker/#clients-openwindow>
    fn OpenWindow(&self, cx: &mut JSContext, _url: USVString) -> RootedPromise {
        // Step 4. A window opens only for something the person did, and no such event gets here.
        let promise = Promise::new(cx, &self.global());
        promise.reject_error(cx, Error::InvalidAccess(None));
        promise
    }

    /// <https://w3c.github.io/ServiceWorker/#clients-claim>
    fn Claim(&self, cx: &mut JSContext) -> RootedPromise {
        let promise = Promise::new(cx, &self.global());
        if self.worker().ask_manager(ToManager::Claim) == Some(true) {
            promise.resolve_native(cx, &());
        } else {
            promise.reject_error(cx, Error::InvalidState(None));
        }
        promise
    }
}

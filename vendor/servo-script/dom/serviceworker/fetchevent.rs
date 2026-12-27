/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */


//! local patch: a request that a service worker may answer.

use std::cell::{Cell, RefCell};

use dom_struct::dom_struct;
use js::context::JSContext;
use js::realm::CurrentRealm;
use js::rust::{HandleObject, HandleValue};
use net_traits::response::ResponseType as NetResponseType;
use net_traits::{CustomResponse, CustomResponseHead, CustomResponseMediator};
use script_bindings::conversions::root_from_handlevalue;
use script_bindings::domstring::TracedDOMString;
use script_bindings::reflector::reflect_dom_object_with_proto;
use servo_base::generic_channel::GenericCallback;
use stylo_atoms::Atom;
use uuid::Uuid;

use crate::dom::bindings::codegen::Bindings::EventBinding::EventMethods;
use crate::dom::bindings::codegen::Bindings::ExtendableEventBinding::ExtendableEventMethods;
use crate::dom::bindings::codegen::Bindings::FetchEventBinding::{FetchEventInit, FetchEventMethods};
use crate::dom::bindings::codegen::Bindings::ResponseBinding::{
    ResponseMethods, ResponseType as DOMResponseType,
};
use crate::dom::bindings::error::{Error, ErrorResult, Fallible};
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::refcounted::Trusted;
use crate::dom::bindings::reflector::DomGlobal;
use crate::dom::bindings::root::{Dom, DomRoot};
use crate::dom::bindings::str::DOMString;
use crate::dom::event::Event;
use crate::dom::extendableevent::ExtendableEvent;
use crate::dom::globalscope::GlobalScope;
use crate::dom::promise::{Promise, RootedPromise, TracedPromise};
use crate::dom::promisenativehandler::{Callback, PromiseNativeHandler};
use crate::dom::request::Request;
use crate::dom::response::Response;
use crate::dom::serviceworkerglobalscope::{ServiceWorkerEvent, ServiceWorkerGlobalScope};
use crate::dom::stream::readablestream::{
    ReadableStream, get_read_promise_bytes, get_read_promise_done,
};
use crate::fetch::body::BodyMixin;
use crate::realms::enter_auto_realm;

type Network = GenericCallback<CustomResponse>;

/// <https://w3c.github.io/ServiceWorker/#fetchevent>
#[dom_struct]
pub(crate) struct FetchEvent {
    event: ExtendableEvent,
    request: Dom<Request>,
    client_id: TracedDOMString,
    resulting_client_id: TracedDOMString,
    replaces_client_id: TracedDOMString,
    preload_response: TracedPromise,
    handled: TracedPromise,
    /// <https://w3c.github.io/ServiceWorker/#fetchevent-respond-with-entered-flag>
    has_answer: Cell<bool>,
    /// Where the answer goes: nowhere when the event is of the worker's own making.
    #[no_trace]
    #[ignore_malloc_size_of = "Belongs to the network"]
    network: RefCell<Option<Network>>,
}

impl FetchEvent {
    fn new(
        cx: &mut JSContext,
        worker: &ServiceWorkerGlobalScope,
        proto: Option<HandleObject>,
        type_: Atom,
        (bubbles, cancelable): (bool, bool),
        request: &Request,
        [client_id, resulting_client_id, replaces_client_id]: [DOMString; 3],
    ) -> DomRoot<FetchEvent> {
        let global = worker.upcast::<GlobalScope>();
        let preload_response = Promise::new_resolved(cx, global, ());
        let handled = Promise::new(cx, global);
        let event = reflect_dom_object_with_proto(
            cx,
            Box::new(FetchEvent {
                event: ExtendableEvent::new_inherited(),
                request: Dom::from_ref(request),
                client_id: client_id.traced(),
                resulting_client_id: resulting_client_id.traced(),
                replaces_client_id: replaces_client_id.traced(),
                preload_response: preload_response.to_traced(),
                handled: handled.to_traced(),
                has_answer: Cell::new(false),
                network: RefCell::new(None),
            }),
            worker,
            proto,
        );
        event
            .upcast::<Event>()
            .init_event(type_, bubbles, cancelable);
        event
    }

    /// The part of <https://w3c.github.io/ServiceWorker/#handle-fetch> that is the worker's.
    pub(crate) fn ask(
        cx: &mut JSContext,
        worker: &ServiceWorkerGlobalScope,
        mediator: CustomResponseMediator,
        client: Option<Uuid>,
    ) {
        let request = Request::for_service_worker(
            cx,
            worker.upcast(),
            mediator.request.build(),
            mediator.body,
        );
        let client = DOMString::from(client.map(|id| id.to_string()).unwrap_or_default());
        let ids = if mediator.is_navigation {
            [DOMString::new(), client, DOMString::new()]
        } else {
            [client, DOMString::new(), DOMString::new()]
        };
        let event = FetchEvent::new(
            cx,
            worker,
            None,
            atom!("fetch"),
            (false, true),
            &request,
            ids,
        );
        *event.network.borrow_mut() = Some(mediator.response_chan);
        let extendable = event.upcast::<ExtendableEvent>();
        // The worker stays until the network has all of the answer.
        extendable.wait();
        extendable.fire(cx, worker, ServiceWorkerEvent::Other);
        if !event.has_answer.get() {
            if event.upcast::<Event>().DefaultPrevented() {
                event.fail(cx);
            } else {
                event.tell(CustomResponse::NotHandled);
                event.handled.root(cx).resolve_native(cx, &());
                extendable.done(true);
            }
        }
    }

    fn tell(&self, answer: CustomResponse) {
        if let Some(network) = self.network.borrow_mut().take() {
            let _ = network.send(answer);
        }
    }

    fn fail(&self, cx: &mut JSContext) {
        self.tell(CustomResponse::Error);
        let handled = self.handled.root(cx);
        handled.reject_error(cx, Error::Network(None));
        handled.set_promise_is_handled(cx);
        self.upcast::<ExtendableEvent>().done(true);
    }

    /// What `respondWith()` was promised.
    fn answer(&self, cx: &mut JSContext, value: HandleValue) {
        let Ok(response) = root_from_handlevalue::<Response>(cx, value) else {
            return self.fail(cx);
        };
        if response.Type() == DOMResponseType::Error || response.is_unusable() {
            return self.fail(cx);
        }
        let Some(network) = self.network.borrow_mut().take() else {
            return self.upcast::<ExtendableEvent>().done(true);
        };
        self.handled.root(cx).resolve_native(cx, &());

        let _ = network.send(CustomResponse::Head(Box::new(head_of(cx, &response))));
        if let Some(internal) = response.internal() {
            // The worker cannot read the body of this one, but the page can have it.
            let event = Trusted::new(self);
            internal.on_body(cx, Box::new(move |_, piece| {
                let is_last = !matches!(piece, CustomResponse::Chunk(_));
                let _ = network.send(piece);
                if is_last {
                    event.root().upcast::<ExtendableEvent>().done(true);
                }
            }));
            return;
        }
        let Some(stream) = response.body() else {
            let _ = network.send(CustomResponse::End);
            return self.upcast::<ExtendableEvent>().done(true);
        };
        if stream.acquire_default_reader(cx).is_err() {
            let _ = network.send(CustomResponse::Error);
            return self.upcast::<ExtendableEvent>().done(true);
        }
        self.send_a_chunk(cx, &stream, network);
    }

    fn send_a_chunk(&self, cx: &mut JSContext, stream: &ReadableStream, network: Network) {
        let global = self.global();
        let mut realm = enter_auto_realm(cx, &*global);
        let cx = &mut realm.current_realm();
        let promise = stream.read_a_chunk(cx);
        rooted!(&in(cx) let mut read = Some(ReadChunk {
            event: Dom::from_ref(self),
            stream: Dom::from_ref(stream),
            network: network.clone(),
            is_error: false,
        }));
        rooted!(&in(cx) let mut failed = Some(ReadChunk {
            event: Dom::from_ref(self),
            stream: Dom::from_ref(stream),
            network,
            is_error: true,
        }));
        let handler = PromiseNativeHandler::new(
            cx,
            &global,
            read.take().map(|handler| Box::new(handler) as Box<_>),
            failed.take().map(|handler| Box::new(handler) as Box<_>),
        );
        promise.append_native_handler(cx, &handler);
    }
}

pub(super) fn head_of(cx: &mut JSContext, response: &Response) -> CustomResponseHead {
    let response_type = match response.Type() {
        DOMResponseType::Basic => NetResponseType::Basic,
        DOMResponseType::Cors => NetResponseType::Cors,
        DOMResponseType::Opaque => NetResponseType::Opaque,
        DOMResponseType::Opaqueredirect => NetResponseType::OpaqueRedirect,
        _ => NetResponseType::Default,
    };
    if let Some(internal) = response.internal() {
        return internal.head(response_type);
    }
    CustomResponseHead {
        response_type,
        url: response.final_url(),
        redirected: response.Redirected(),
        status: response.http_status(),
        headers: response.Headers(cx).get_headers_list(),
    }
}

/// A piece of the body of the worker's response, on its way to the network.
#[derive(JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
struct ReadChunk {
    event: Dom<FetchEvent>,
    stream: Dom<ReadableStream>,
    #[no_trace]
    #[ignore_malloc_size_of = "Belongs to the network"]
    network: Network,
    is_error: bool,
}

impl js::gc::Rootable for ReadChunk {}

impl Callback for ReadChunk {
    fn callback(&self, cx: &mut CurrentRealm, value: HandleValue) {
        let is_done = !self.is_error && matches!(get_read_promise_done(cx, &value), Ok(true));
        if !self.is_error &&
            !is_done &&
            let Ok(chunk) = get_read_promise_bytes(cx, &value) &&
            self.network.send(CustomResponse::Chunk(chunk)).is_ok()
        {
            self.event
                .send_a_chunk(cx, &self.stream, self.network.clone());
            return;
        }
        let _ = self.network.send(if is_done {
            CustomResponse::End
        } else {
            CustomResponse::Error
        });
        self.stream.stop_reading(cx);
        self.event.upcast::<ExtendableEvent>().done(true);
    }
}

/// What becomes of the promise given to `respondWith()`.
#[derive(JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
struct Answer {
    event: Dom<FetchEvent>,
    is_fulfilled: bool,
}

impl js::gc::Rootable for Answer {}

impl Callback for Answer {
    fn callback(&self, cx: &mut CurrentRealm, value: HandleValue) {
        if self.is_fulfilled {
            self.event.answer(cx, value);
        } else {
            self.event.fail(cx);
        }
    }
}

impl FetchEventMethods<crate::DomTypeHolder> for FetchEvent {
    /// <https://w3c.github.io/ServiceWorker/#fetchevent>
    fn Constructor(
        cx: &mut JSContext,
        worker: &ServiceWorkerGlobalScope,
        proto: Option<HandleObject>,
        type_: DOMString,
        init: &FetchEventInit,
    ) -> Fallible<DomRoot<FetchEvent>> {
        Ok(FetchEvent::new(
            cx,
            worker,
            proto,
            Atom::from(type_),
            (init.parent.parent.bubbles, init.parent.parent.cancelable),
            &init.request,
            [
                init.clientId.clone(),
                init.resultingClientId.clone(),
                init.replacesClientId.clone(),
            ],
        ))
    }

    /// <https://w3c.github.io/ServiceWorker/#fetch-event-request>
    fn Request(&self) -> DomRoot<Request> {
        DomRoot::from_ref(&*self.request)
    }

    /// <https://w3c.github.io/ServiceWorker/#fetch-event-preloadresponse>
    fn PreloadResponse(&self, cx: &JSContext) -> RootedPromise {
        self.preload_response.root(cx)
    }

    /// <https://w3c.github.io/ServiceWorker/#fetch-event-clientid>
    fn ClientId(&self) -> DOMString {
        self.client_id.clone().root()
    }

    /// <https://w3c.github.io/ServiceWorker/#fetch-event-resultingclientid>
    fn ResultingClientId(&self) -> DOMString {
        self.resulting_client_id.clone().root()
    }

    /// <https://w3c.github.io/ServiceWorker/#fetch-event-replacesclientid>
    fn ReplacesClientId(&self) -> DOMString {
        self.replaces_client_id.clone().root()
    }

    /// <https://w3c.github.io/ServiceWorker/#fetch-event-handled>
    fn Handled(&self, cx: &JSContext) -> RootedPromise {
        self.handled.root(cx)
    }

    /// <https://w3c.github.io/ServiceWorker/#fetch-event-respondwith>
    fn RespondWith(&self, cx: &mut JSContext, value: HandleValue) -> ErrorResult {
        // Step 2 and 3.
        let extendable = self.upcast::<ExtendableEvent>();
        if !extendable.is_dispatched() || self.has_answer.get() {
            return Err(Error::InvalidState(None));
        }
        // Step 4. Add lifetime promise r to event.
        extendable.add_lifetime_promise(cx, value)?;
        // Step 5 to 7.
        self.upcast::<Event>().StopImmediatePropagation();
        self.has_answer.set(true);

        let global = self.global();
        let promise = Promise::resolve_or_wrap_promise(cx, value, &global);
        let mut realm = enter_auto_realm(cx, &*global);
        let cx = &mut realm.current_realm();
        rooted!(&in(cx) let mut fulfilled = Some(Answer {
            event: Dom::from_ref(self),
            is_fulfilled: true,
        }));
        rooted!(&in(cx) let mut rejected = Some(Answer {
            event: Dom::from_ref(self),
            is_fulfilled: false,
        }));
        let handler = PromiseNativeHandler::new(
            cx,
            &global,
            fulfilled.take().map(|handler| Box::new(handler) as Box<_>),
            rejected.take().map(|handler| Box::new(handler) as Box<_>),
        );
        promise.append_native_handler(cx, &handler);
        Ok(())
    }

    /// <https://dom.spec.whatwg.org/#dom-event-istrusted>
    fn IsTrusted(&self) -> bool {
        self.event.IsTrusted()
    }
}

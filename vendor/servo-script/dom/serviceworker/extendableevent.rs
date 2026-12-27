/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */


use std::cell::Cell;

use dom_struct::dom_struct;
use js::context::JSContext;
use js::jsval::UndefinedValue;
use js::realm::CurrentRealm;
use js::rust::{HandleObject, HandleValue};
use script_bindings::reflector::reflect_dom_object_with_proto;
use stylo_atoms::Atom;

use crate::dom::bindings::codegen::Bindings::EventBinding::EventMethods;
use crate::dom::bindings::codegen::Bindings::ExtendableEventBinding;
use crate::dom::bindings::codegen::Bindings::ExtendableEventBinding::ExtendableEventMethods;
use crate::dom::bindings::error::{Error, ErrorResult, Fallible};
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::reflector::DomGlobal;
use crate::dom::bindings::root::{Dom, DomRoot};
use crate::dom::bindings::str::DOMString;
use crate::dom::event::Event;
use crate::dom::promise::Promise;
use crate::dom::promisenativehandler::{Callback, PromiseNativeHandler};
use crate::dom::serviceworkerglobalscope::{ServiceWorkerEvent, ServiceWorkerGlobalScope};
use crate::realms::enter_auto_realm;

// https://w3c.github.io/ServiceWorker/#extendable-event
#[dom_struct]
pub(crate) struct ExtendableEvent {
    event: Event,
    is_dispatched: Cell<bool>,
    /// <https://w3c.github.io/ServiceWorker/#extendableevent-pending-promises-count>
    pending_promises: Cell<usize>,
    has_failed: Cell<bool>,
    /// What the manager waits for the end of. Of an event that the worker's own code makes it
    /// waits for nothing.
    #[no_trace]
    waited_for: Cell<Option<ServiceWorkerEvent>>,
}

impl ExtendableEvent {
    pub(crate) fn new_inherited() -> ExtendableEvent {
        ExtendableEvent {
            event: Event::new_inherited(),
            is_dispatched: Cell::new(false),
            pending_promises: Cell::new(0),
            has_failed: Cell::new(false),
            waited_for: Cell::new(None),
        }
    }

    pub(crate) fn new(
        cx: &mut JSContext,
        worker: &ServiceWorkerGlobalScope,
        type_: Atom,
        bubbles: bool,
        cancelable: bool,
    ) -> DomRoot<ExtendableEvent> {
        Self::new_with_proto(cx, worker, None, type_, bubbles, cancelable)
    }

    fn new_with_proto(
        cx: &mut JSContext,
        worker: &ServiceWorkerGlobalScope,
        proto: Option<HandleObject>,
        type_: Atom,
        bubbles: bool,
        cancelable: bool,
    ) -> DomRoot<ExtendableEvent> {
        let ev = reflect_dom_object_with_proto(
            cx,
            Box::new(ExtendableEvent::new_inherited()),
            worker,
            proto,
        );
        {
            let event = ev.upcast::<Event>();
            event.init_event(type_, bubbles, cancelable);
        }
        ev
    }

    /// Fires the event at the worker. The manager is told when it is over: when all the promises
    /// given to `waitUntil()` are settled.
    pub(crate) fn fire(
        &self,
        cx: &mut JSContext,
        worker: &ServiceWorkerGlobalScope,
        kind: ServiceWorkerEvent,
    ) {
        self.waited_for.set(Some(kind));
        self.is_dispatched.set(true);
        self.upcast::<Event>().fire(cx, worker.upcast());
        self.is_dispatched.set(false);
        self.end_if_done();
    }

    pub(crate) fn is_dispatched(&self) -> bool {
        self.is_dispatched.get()
    }

    /// Something else to wait for, until `done()`.
    pub(crate) fn wait(&self) {
        self.pending_promises.set(self.pending_promises.get() + 1);
    }

    pub(crate) fn done(&self, ok: bool) {
        if !ok {
            self.has_failed.set(true);
        }
        self.pending_promises
            .set(self.pending_promises.get().saturating_sub(1));
        self.end_if_done();
    }

    fn end_if_done(&self) {
        if self.is_dispatched.get() || self.pending_promises.get() > 0 {
            return;
        }
        if let Some(kind) = self.waited_for.take() &&
            let Some(worker) = self.global().downcast::<ServiceWorkerGlobalScope>()
        {
            worker.event_is_over(kind, !self.has_failed.get());
        }
    }

    /// <https://w3c.github.io/ServiceWorker/#extendableevent-add-lifetime-promise>
    pub(crate) fn add_lifetime_promise(
        &self,
        cx: &mut JSContext,
        value: HandleValue,
    ) -> ErrorResult {
        // Step 1 and 2.
        if !self.upcast::<Event>().IsTrusted() ||
            (!self.is_dispatched.get() && self.pending_promises.get() == 0)
        {
            return Err(Error::InvalidState(None));
        }
        self.wait();
        let promise = Promise::resolve_or_wrap_promise(cx, value, &self.global());
        self.when_settled(cx, &promise, None);
        Ok(())
    }

    fn when_settled(&self, cx: &mut JSContext, promise: &Promise, settled: Option<bool>) {
        let global = self.global();
        let mut realm = enter_auto_realm(cx, &*global);
        let cx = &mut realm.current_realm();
        rooted!(&in(cx) let mut fulfilled = Some(LifetimePromise {
            event: Dom::from_ref(self),
            is_fulfilled: true,
            settled,
        }));
        rooted!(&in(cx) let mut rejected = Some(LifetimePromise {
            event: Dom::from_ref(self),
            is_fulfilled: false,
            settled,
        }));
        let handler = PromiseNativeHandler::new(
            cx,
            &global,
            fulfilled.take().map(|handler| Box::new(handler) as Box<_>),
            rejected.take().map(|handler| Box::new(handler) as Box<_>),
        );
        promise.append_native_handler(cx, &handler);
    }
}

#[derive(JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
struct LifetimePromise {
    event: Dom<ExtendableEvent>,
    is_fulfilled: bool,
    /// How the promise was settled, one microtask later.
    settled: Option<bool>,
}

impl js::gc::Rootable for LifetimePromise {}

impl Callback for LifetimePromise {
    fn callback(&self, cx: &mut CurrentRealm, _value: HandleValue) {
        if let Some(ok) = self.settled {
            self.event.done(ok);
            return;
        }
        // Step 5.1. Queue a microtask: what the page does when its promise is settled may add
        // another one.
        let global = self.event.global();
        let promise = Promise::new_resolved(cx, &global, UndefinedValue());
        self.event
            .when_settled(cx, &promise, Some(self.is_fulfilled));
    }
}

impl ExtendableEventMethods<crate::DomTypeHolder> for ExtendableEvent {
    /// <https://w3c.github.io/ServiceWorker/#dom-extendableevent-extendableevent>
    fn Constructor(
        cx: &mut JSContext,
        worker: &ServiceWorkerGlobalScope,
        proto: Option<HandleObject>,
        type_: DOMString,
        init: &ExtendableEventBinding::ExtendableEventInit,
    ) -> Fallible<DomRoot<ExtendableEvent>> {
        Ok(ExtendableEvent::new_with_proto(
            cx,
            worker,
            proto,
            Atom::from(type_),
            init.parent.bubbles,
            init.parent.cancelable,
        ))
    }

    /// <https://w3c.github.io/ServiceWorker/#wait-until-method>
    fn WaitUntil(&self, cx: &mut JSContext, value: HandleValue) -> ErrorResult {
        self.add_lifetime_promise(cx, value)
    }

    /// <https://dom.spec.whatwg.org/#dom-event-istrusted>
    fn IsTrusted(&self) -> bool {
        self.event.IsTrusted()
    }
}

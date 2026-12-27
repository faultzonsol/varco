/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::sync::atomic::{AtomicU64, Ordering};

use dom_struct::dom_struct;
use js::context::JSContext;
use js::jsval::UndefinedValue;
use js::realm::CurrentRealm;
use js::rust::HandleValue;
use script_bindings::callback::{ExceptionHandling, RootedCallback, TracedCallback};
use script_bindings::cell::DomRefCell;
use script_bindings::inheritance::Castable;
use script_bindings::js::JS_IsExceptionPending;
use script_bindings::reflector::{Reflector, reflect_dom_object};
use script_traits::kept::{Keeper, LockAnswer as Answer, LockClient as Client, LockInfo as Info};

use crate::dom::abortsignal::AbortAlgorithm;
use crate::dom::bindings::codegen::Bindings::AbortSignalBinding::AbortSignalMethods;
use crate::dom::bindings::codegen::Bindings::LockManagerBinding::{
    LockGrantedCallback, LockInfo, LockManagerMethods, LockManagerSnapshot, LockMode, LockOptions,
};
use crate::dom::bindings::codegen::Bindings::WindowBinding::WindowMethods;
use crate::dom::bindings::error::Error;
use crate::dom::bindings::refcounted::Trusted;
use crate::dom::bindings::reflector::DomGlobal;
use crate::dom::bindings::root::{Dom, DomRoot};
use crate::dom::bindings::str::DOMString;
use crate::dom::globalscope::GlobalScope;
use crate::dom::lock::Lock;
use crate::dom::lockqueue;
use crate::dom::serviceworker::cache::keeper;
use crate::dom::promise::{Promise, RootedPromise, TracedPromise};
use crate::dom::promisenativehandler::{Callback, PromiseNativeHandler};
use crate::dom::window::Window;
use crate::dom::workerglobalscope::WorkerGlobalScope;
use crate::realms::enter_auto_realm;

/// A lock asked for here, until it is given back.
#[derive(JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
struct LockRequest {
    id: u64,
    name: String,
    mode: LockMode,
    callback: TracedCallback<LockGrantedCallback>,
    /// <https://w3c.github.io/web-locks/#lock-concept-released-promise>
    released: TracedPromise,
    granted: bool,
}

/// <https://w3c.github.io/web-locks/#lockmanager>
#[dom_struct]
pub(crate) struct LockManager {
    reflector_: Reflector,
    requests: DomRefCell<Vec<LockRequest>>,
}

/// The locks of a page that is gone, or sleeps, or of a worker that ends.
pub(crate) fn give_back_all(global: &GlobalScope) {
    lockqueue::client_gone(client(global));
}

fn client(global: &GlobalScope) -> Client {
    Client {
        pipeline: global.pipeline_id(),
        worker: global
            .downcast::<WorkerGlobalScope>()
            .map(|worker| worker.worker_id()),
    }
}

impl LockManager {
    pub(crate) fn new(cx: &mut JSContext, global: &GlobalScope) -> DomRoot<LockManager> {
        let manager = LockManager {
            reflector_: Reflector::new(),
            requests: Default::default(),
        };
        reflect_dom_object(cx, Box::new(manager), global)
    }

    /// The origin whose locks these are, for a page that may have them.
    fn origin(&self) -> Result<Keeper, Error> {
        let global = self.global();
        if let Some(window) = global.downcast::<Window>() &&
            !window.Document().is_fully_active()
        {
            return Err(Error::InvalidState(None));
        }
        let keeper = keeper(&global);
        if !keeper.1.is_tuple() {
            return Err(Error::Security(None));
        }
        Ok(keeper)
    }

    fn take(&self, id: u64) -> Option<LockRequest> {
        let mut requests = self.requests.borrow_mut();
        let at = requests.iter().position(|request| request.id == id)?;
        Some(requests.remove(at))
    }

    fn release(&self, request: &LockRequest) {
        lockqueue::release(keeper(&self.global()), request.name.clone(), request.id);
    }

    /// <https://w3c.github.io/web-locks/#request-a-lock>
    fn request(
        &self,
        cx: &mut JSContext,
        name: DOMString,
        options: &LockOptions,
        callback: RootedCallback<LockGrantedCallback>,
        promise: &RootedPromise,
    ) -> Result<(), Error> {
        let origin = self.origin()?;
        let name = String::from(name);
        let wrong = if name.starts_with('-') {
            Some("A lock's name cannot start with '-'.")
        } else if options.steal && options.ifAvailable {
            Some("'steal' and 'ifAvailable' cannot go together.")
        } else if options.steal && options.mode != LockMode::Exclusive {
            Some("'steal' is only for exclusive locks.")
        } else if options.signal.is_some() && (options.steal || options.ifAvailable) {
            Some("'signal' cannot go with 'steal' or 'ifAvailable'.")
        } else {
            None
        };
        if let Some(wrong) = wrong {
            return Err(Error::NotSupported(Some(wrong.into())));
        }

        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        if let Some(signal) = &options.signal {
            if signal.aborted() {
                rooted!(&in(cx) let mut reason = UndefinedValue());
                signal.Reason(reason.handle_mut());
                promise.reject(cx, reason.handle());
                return Ok(());
            }
            signal.add(&AbortAlgorithm::LockRequest(Dom::from_ref(self), id));
        }

        self.requests.borrow_mut().push(LockRequest {
            id,
            name: name.clone(),
            mode: options.mode,
            callback: callback.to_traced(),
            released: promise.to_traced(),
            granted: false,
        });

        let global = self.global();
        let task_source = global
            .task_manager()
            .dom_manipulation_task_source()
            .to_sendable();
        let manager = Trusted::new(self);
        let request = lockqueue::Request {
            name,
            id,
            client: client(&global),
            is_shared: options.mode == LockMode::Shared,
            if_available: options.ifAvailable,
            steal: options.steal,
        };
        let answer = move |answer| {
            let manager = manager.clone();
            task_source.queue(task!(web_lock_answer: move |cx| {
                manager.root().answered(cx, id, answer);
            }));
        };
        lockqueue::request(origin, request, Box::new(answer));
        Ok(())
    }

    fn answered(&self, cx: &mut JSContext, id: u64, answer: Answer) {
        let global = self.global();
        if let Answer::Stolen = answer {
            if let Some(request) = self.take(id) {
                let error = Error::Abort(Some("The lock was stolen.".into()));
                request.released.root(cx).reject_error(cx, error);
            }
            return;
        }

        // None: aborted meanwhile, and given back then.
        let Some((callback, released, name, mode)) = self
            .requests
            .borrow_mut()
            .iter_mut()
            .find(|request| request.id == id)
            .map(|request| {
                request.granted = true;
                (
                    request.callback.root(cx),
                    request.released.root(cx),
                    request.name.clone(),
                    request.mode,
                )
            })
        else {
            return;
        };

        let granted = matches!(answer, Answer::Granted);
        let lock = granted.then(|| Lock::new(cx, &global, name, mode));
        let waiting = match callback.Call__(cx, lock.as_deref(), ExceptionHandling::Rethrow) {
            Ok(promise) => promise,
            // `terminate()` stopped the worker right in the callback: there is no exception, and
            // the locks are given back as it ends.
            Err(Error::JSFailed) if !JS_IsExceptionPending(cx) => return,
            Err(error) => {
                let promise = Promise::new(cx, &global);
                promise.reject_error(cx, error);
                promise
            },
        };
        if !granted {
            self.take(id);
            released.resolve_native(cx, &waiting);
            return;
        }

        let settled = |fulfilled| -> Option<Box<dyn Callback>> {
            Some(Box::new(WaitingPromiseSettled {
                manager: Dom::from_ref(self),
                id,
                fulfilled,
            }))
        };
        let handler = PromiseNativeHandler::new(cx, &global, settled(true), settled(false));
        let mut realm = enter_auto_realm(cx, &*global);
        let cx = &mut realm.current_realm();
        waiting.append_native_handler(cx, &handler);
    }

    /// <https://w3c.github.io/web-locks/#signal-to-abort-the-request>
    pub(crate) fn abort(&self, cx: &mut JSContext, id: u64, reason: HandleValue) {
        let waits = |request: &LockRequest| request.id == id && !request.granted;
        if !self.requests.borrow().iter().any(waits) {
            return;
        }
        if let Some(request) = self.take(id) {
            self.release(&request);
            request.released.root(cx).reject(cx, reason);
        }
    }
}

/// What the page does with the lock is over: it is given back.
#[derive(JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
struct WaitingPromiseSettled {
    manager: Dom<LockManager>,
    id: u64,
    fulfilled: bool,
}

impl Callback for WaitingPromiseSettled {
    fn callback(&self, cx: &mut CurrentRealm, value: HandleValue) {
        // None: stolen.
        let Some(request) = self.manager.take(self.id) else {
            return;
        };
        self.manager.release(&request);
        let released = request.released.root(cx);
        if self.fulfilled {
            released.resolve(cx, value);
        } else {
            released.reject(cx, value);
        }
    }
}

impl LockManagerMethods<crate::DomTypeHolder> for LockManager {
    /// <https://w3c.github.io/web-locks/#dom-lockmanager-request>
    fn Request(
        &self,
        cx: &mut JSContext,
        name: DOMString,
        callback: RootedCallback<LockGrantedCallback>,
    ) -> RootedPromise {
        self.Request_(cx, name, &LockOptions::empty(), callback)
    }

    /// <https://w3c.github.io/web-locks/#dom-lockmanager-request>
    fn Request_(
        &self,
        cx: &mut JSContext,
        name: DOMString,
        options: &LockOptions,
        callback: RootedCallback<LockGrantedCallback>,
    ) -> RootedPromise {
        let promise = Promise::new(cx, &self.global());
        if let Err(error) = self.request(cx, name, options, callback, &promise) {
            promise.reject_error(cx, error);
        }
        promise
    }

    /// <https://w3c.github.io/web-locks/#dom-lockmanager-query>
    fn Query(&self, cx: &mut JSContext) -> RootedPromise {
        let promise = Promise::new(cx, &self.global());
        match self.origin() {
            Ok(origin) => {
                let (held, pending) = lockqueue::snapshot(origin);
                let snapshot = LockManagerSnapshot {
                    held: Some(held.into_iter().map(lock_info).collect()),
                    pending: Some(pending.into_iter().map(lock_info).collect()),
                };
                promise.resolve_native(cx, &snapshot);
            },
            Err(error) => promise.reject_error(cx, error),
        }
        promise
    }
}

fn lock_info(lock: Info) -> LockInfo {
    let Client { pipeline, worker } = lock.client;
    let client = match worker {
        Some(worker) => format!("{pipeline}/{worker}"),
        None => pipeline.to_string(),
    };
    LockInfo {
        name: Some(lock.name.into()),
        mode: Some(if lock.is_shared {
            LockMode::Shared
        } else {
            LockMode::Exclusive
        }),
        clientId: Some(client.into()),
    }
}

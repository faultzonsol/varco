/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::cell::Cell;
use std::collections::VecDeque;

use dom_struct::dom_struct;
use js::context::JSContext;
use js::jsval::UndefinedValue;
use js::realm::CurrentRealm;
use script_bindings::callback::RootedCallback;
use script_bindings::cell::DomRefCell;
use script_bindings::inheritance::Castable;
use script_bindings::reflector::reflect_dom_object;
use servo_base::generic_channel::{self, GenericCallback};
use servo_constellation_traits::{
    Job, JobError, JobResult, JobResultValue, JobType, ScriptToConstellationMessage,
    ServiceWorkerAlgorithm, ServiceWorkerAlgorithmResult, ServiceWorkerInfo,
    ServiceWorkerRegistrationInfo, StructuredSerializedData, UpdateViaCache,
};
use servo_url::{ImmutableOrigin, ServoUrl};

use crate::dom::bindings::codegen::Bindings::EventHandlerBinding::EventHandlerNonNull;
use crate::dom::bindings::codegen::Bindings::ServiceWorkerContainerBinding::{
    RegistrationOptions, ServiceWorkerContainerMethods,
};
use crate::dom::bindings::codegen::Bindings::ServiceWorkerRegistrationBinding::ServiceWorkerUpdateViaCache;
use crate::dom::bindings::codegen::Bindings::WindowBinding::WindowMethods;
use crate::dom::bindings::codegen::Bindings::WorkerBinding::WorkerType;
use crate::dom::bindings::codegen::UnionTypes::WindowProxyOrMessagePortOrServiceWorker;
use crate::dom::bindings::error::Error;
use crate::dom::bindings::refcounted::{Trusted, TrustedPromise};
use crate::dom::bindings::reflector::DomGlobal;
use crate::dom::bindings::root::{DomRoot, MutNullableDom};
use crate::dom::bindings::str::{DOMString, USVString};
use crate::dom::bindings::structuredclone;
use crate::dom::event::Event;
use crate::dom::eventtarget::EventTarget;
use crate::dom::globalscope::GlobalScope;
use crate::dom::promise::Promise;
use crate::dom::serviceworker::ServiceWorker;
use crate::dom::types::MessageEvent;
use crate::dom::window::Window;
use crate::dom::{RootedPromise, TracedPromise};

/// A message of a worker that the page is not ready for.
#[derive(MallocSizeOf)]
struct WorkerMessage {
    data: StructuredSerializedData,
    source: ServiceWorkerInfo,
    scope_url: ServoUrl,
    origin: ImmutableOrigin,
}

/// <https://w3c.github.io/ServiceWorker/#serviceworkercontainer>
#[dom_struct]
pub(crate) struct ServiceWorkerContainer {
    eventtarget: EventTarget,
    controller: MutNullableDom<ServiceWorker>,

    /// <https://w3c.github.io/ServiceWorker/#dom-serviceworkercontainer-ready>
    ready: DomRefCell<Option<TracedPromise>>,

    /// <https://w3c.github.io/ServiceWorker/#dfn-client-message-queue>
    takes_messages: Cell<bool>,
    #[no_trace]
    messages: DomRefCell<VecDeque<WorkerMessage>>,
}

/// Asks the manager of the origin's service workers. It answers the promise.
pub(super) fn ask(
    cx: &mut JSContext,
    global: &GlobalScope,
    promise: &RootedPromise,
    question: impl FnOnce(
        ImmutableOrigin,
        GenericCallback<ServiceWorkerAlgorithmResult>,
    ) -> ServiceWorkerAlgorithm,
) {
    let Some(storage_key) = global.obtain_storage_key() else {
        promise.reject_error(cx, Error::Security(None));
        return;
    };
    let task_source = global
        .task_manager()
        .dom_manipulation_task_source()
        .to_sendable();
    let trusted_global = Trusted::new(global);
    let mut trusted_promise = Some(TrustedPromise::new(promise));
    let callback = GenericCallback::new(move |answer| {
        let (Ok(answer), Some(promise)) = (answer, trusted_promise.take()) else {
            return;
        };
        let global = trusted_global.clone();
        task_source.queue(task!(service_worker_answer: move |cx| {
            settle(cx, &global.root(), &promise.root(cx), answer);
        }));
    })
    .expect("Could not create callback");
    let _ = global.script_to_constellation_chan().send(
        ScriptToConstellationMessage::ServiceWorkerAlgorithm(question(storage_key, callback)),
    );
}

fn settle(
    cx: &mut JSContext,
    global: &GlobalScope,
    promise: &RootedPromise,
    answer: ServiceWorkerAlgorithmResult,
) {
    match answer {
        // <https://w3c.github.io/ServiceWorker/#reject-job-promise>
        ServiceWorkerAlgorithmResult::Job(JobResult::RejectPromise(JobError::TypeError)) => {
            promise.reject_error(
                cx,
                Error::Type(c"The service worker could not be installed".to_owned()),
            );
        },
        ServiceWorkerAlgorithmResult::Job(JobResult::RejectPromise(JobError::SecurityError)) => {
            promise.reject_error(cx, Error::Security(None));
        },
        // <https://w3c.github.io/ServiceWorker/#resolve-job-promise>
        ServiceWorkerAlgorithmResult::Job(JobResult::ResolvePromise(
            JobResultValue::Unregister(done),
        )) => promise.resolve_native(cx, &done),
        ServiceWorkerAlgorithmResult::Job(JobResult::ResolvePromise(
            JobResultValue::Register(info),
        )) => {
            let registration = global.get_serviceworker_registration(cx, &info);
            promise.resolve_native(cx, &registration);
        },
        // <https://w3c.github.io/ServiceWorker/#dom-serviceworkercontainer-getregistration>
        ServiceWorkerAlgorithmResult::MatchServiceWorkerRegistration(info) => match info {
            Some(info) => {
                let registration = global.get_serviceworker_registration(cx, &info);
                promise.resolve_native(cx, &registration);
            },
            None => promise.resolve_native(cx, &()),
        },
        ServiceWorkerAlgorithmResult::Registrations(all) => {
            let registrations: Vec<_> = all
                .iter()
                .map(|info| global.get_serviceworker_registration(cx, info))
                .collect();
            promise.resolve_native(cx, &registrations);
        },
        _ => {},
    }
}

impl ServiceWorkerContainer {
    pub(crate) fn new(cx: &mut JSContext, global: &GlobalScope) -> DomRoot<ServiceWorkerContainer> {
        let window = global.downcast::<Window>();
        let container = reflect_dom_object(
            cx,
            Box::new(ServiceWorkerContainer {
                eventtarget: EventTarget::new_inherited(),
                controller: Default::default(),
                ready: Default::default(),
                takes_messages: Cell::new(
                    window.is_none_or(|window| window.Document().has_loaded_dom_content()),
                ),
                messages: Default::default(),
            }),
            global,
        );
        if let Some(window) = window {
            container.attach(cx, window);
        }
        container
    }

    /// From now on the manager tells the page what happens. The first thing is who controls it.
    fn attach(&self, cx: &mut JSContext, window: &Window) {
        let global = self.global();
        let Some(storage_key) = global.obtain_storage_key() else {
            return;
        };
        let task_source = global
            .task_manager()
            .dom_manipulation_task_source()
            .to_sendable();
        let container = Trusted::new(self);
        let result_handler = GenericCallback::new(move |news| {
            let Ok(news) = news else {
                return;
            };
            let container = container.clone();
            task_source.queue(task!(service_worker_news: move |cx| {
                container.root().hear(cx, news);
            }));
        })
        .expect("Could not create callback");
        let Some((controller, receiver)) = generic_channel::channel() else {
            return;
        };
        let mut client_url = global.creation_url();
        client_url.set_fragment(None);
        let is_sent = global
            .script_to_constellation_chan()
            .send(ScriptToConstellationMessage::ServiceWorkerAlgorithm(
                ServiceWorkerAlgorithm::Attach {
                    storage_key,
                    client: global.pipeline_id(),
                    client_url,
                    is_top_level: window.is_top_level(),
                    result_handler,
                    controller,
                },
            ))
            .is_ok();
        if is_sent && let Ok(info) = receiver.recv() {
            self.set_controller(cx, info);
        }
    }

    fn set_controller(&self, cx: &mut JSContext, registration: Option<ServiceWorkerRegistrationInfo>) {
        let worker = registration.and_then(|registration| {
            let worker = registration.active_worker.as_ref()?;
            Some(
                self.global()
                    .get_serviceworker(cx, worker, &registration.scope_url),
            )
        });
        self.controller.set(worker.as_deref());
    }

    fn hear(&self, cx: &mut JSContext, news: ServiceWorkerAlgorithmResult) {
        let global = self.global();
        match news {
            ServiceWorkerAlgorithmResult::Ready(info) => {
                let ready = self
                    .ready
                    .borrow()
                    .as_ref()
                    .map(|promise| promise.root(cx));
                if let Some(ready) = ready {
                    let registration = global.get_serviceworker_registration(cx, &info);
                    ready.resolve_native(cx, &registration);
                }
            },
            ServiceWorkerAlgorithmResult::RegistrationChanged {
                registration,
                update_found,
            } => global.service_worker_registration_changed(cx, &registration, update_found),
            ServiceWorkerAlgorithmResult::WorkerChanged(id, state) => {
                global.service_worker_changed(cx, id, state);
            },
            // <https://w3c.github.io/ServiceWorker/#notify-controller-change-algorithm>
            ServiceWorkerAlgorithmResult::ControllerChanged(registration) => {
                self.set_controller(cx, registration);
                self.upcast::<EventTarget>()
                    .fire_event(cx, atom!("controllerchange"));
            },
            ServiceWorkerAlgorithmResult::MessageFromWorker {
                message,
                source,
                scope_url,
                origin,
            } => {
                self.messages.borrow_mut().push_back(WorkerMessage {
                    data: message,
                    source,
                    scope_url,
                    origin,
                });
                self.deliver_messages(cx);
            },
            _ => {},
        }
    }

    /// Enables the client message queue: `startMessages()`, `onmessage`, and `DOMContentLoaded`.
    pub(crate) fn take_messages(&self, cx: &mut JSContext) {
        if self.takes_messages.replace(true) {
            return;
        }
        // The page that asked for it is still running: each message is a task of its own.
        let container = Trusted::new(self);
        self.global()
            .task_manager()
            .dom_manipulation_task_source()
            .queue(task!(service_worker_messages: move |cx| {
                container.root().deliver_messages(cx);
            }));
    }

    /// The last steps of <https://w3c.github.io/ServiceWorker/#dom-client-postmessage-options>
    fn deliver_messages(&self, cx: &mut JSContext) {
        if !self.takes_messages.get() {
            return;
        }
        let global = self.global();
        loop {
            let Some(message) = self.messages.borrow_mut().pop_front() else {
                return;
            };
            let source = global.get_serviceworker(cx, &message.source, &message.scope_url);
            rooted!(&in(cx) let mut data = UndefinedValue());
            let Ok(ports) = structuredclone::read(cx, &global, message.data, data.handle_mut())
            else {
                MessageEvent::dispatch_error(cx, self.upcast(), &global);
                continue;
            };
            let event = MessageEvent::new(
                cx,
                &global,
                atom!("message"),
                false,
                false,
                data.handle(),
                DOMString::from(message.origin.ascii_serialization().into_owned()),
                Some(&WindowProxyOrMessagePortOrServiceWorker::ServiceWorker(
                    source,
                )),
                DOMString::new(),
                ports,
            );
            event.upcast::<Event>().fire(cx, self.upcast());
        }
    }
}

/// The first steps of <https://w3c.github.io/ServiceWorker/#start-register>, for the script and
/// for the scope.
fn check_url(url: &ServoUrl) -> Result<(), Error> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err(Error::Type(
            c"A service worker is of an http or https address".to_owned(),
        ));
    }
    let path = url.path().to_ascii_lowercase();
    if path.contains("%2f") || path.contains("%5c") {
        return Err(Error::Type(
            c"A service worker's address has no escaped slashes".to_owned(),
        ));
    }
    Ok(())
}

impl ServiceWorkerContainerMethods<crate::DomTypeHolder> for ServiceWorkerContainer {
    /// <https://w3c.github.io/ServiceWorker/#service-worker-container-controller-attribute>
    fn GetController(&self) -> Option<DomRoot<ServiceWorker>> {
        self.controller.get()
    }

    /// <https://w3c.github.io/ServiceWorker/#dom-serviceworkercontainer-ready>
    fn Ready(&self, cx: &mut JSContext) -> RootedPromise {
        if let Some(ready) = self.ready.borrow().as_ref() {
            return ready.root(cx);
        }
        let global = self.global();
        let promise = Promise::new(cx, &global);
        *self.ready.borrow_mut() = Some(promise.to_traced());
        if let Some(storage_key) = global.obtain_storage_key() {
            let _ = global.script_to_constellation_chan().send(
                ScriptToConstellationMessage::ServiceWorkerAlgorithm(
                    ServiceWorkerAlgorithm::Ready {
                        storage_key,
                        client: global.pipeline_id(),
                    },
                ),
            );
        }
        promise
    }

    /// <https://w3c.github.io/ServiceWorker/#dom-serviceworkercontainer-register>
    fn Register(
        &self,
        realm: &mut CurrentRealm,
        script_url: USVString,
        options: &RegistrationOptions,
    ) -> RootedPromise {
        let global = self.global();
        let promise = Promise::new_in_realm(realm);
        let base = global.api_base_url();
        let urls = || {
            let parse = |url: &str| {
                let mut url = base
                    .join(url)
                    .map_err(|_| Error::Type(c"This is not an address".to_owned()))?;
                url.set_fragment(None);
                Ok(url)
            };
            let script_url = parse(&script_url.0)?;
            check_url(&script_url)?;
            let scope = match &options.scope {
                Some(scope) => parse(&scope.0)?,
                None => script_url
                    .join("./")
                    .map_err(|_| Error::Type(c"This is not an address".to_owned()))?,
            };
            check_url(&scope)?;
            // TODO: module workers.
            if options.type_ == WorkerType::Module {
                return Err(Error::Type(
                    c"Service workers of type \"module\" are not supported".to_owned(),
                ));
            }
            Ok((script_url, scope))
        };
        let (script_url, scope) = match urls() {
            Ok(urls) => urls,
            Err(error) => {
                promise.reject_error(realm, error);
                return promise;
            },
        };
        let update_via_cache = match options.updateViaCache {
            ServiceWorkerUpdateViaCache::Imports => UpdateViaCache::Imports,
            ServiceWorkerUpdateViaCache::All => UpdateViaCache::All,
            ServiceWorkerUpdateViaCache::None => UpdateViaCache::None,
        };
        let referrer = global.creation_url();
        ask(realm, &global, &promise, |storage_key, result_handler| {
            ServiceWorkerAlgorithm::StartRegister(Job::create_job(
                JobType::Register,
                scope,
                script_url,
                result_handler,
                referrer,
                update_via_cache,
                storage_key,
            ))
        });
        promise
    }

    /// <https://w3c.github.io/ServiceWorker/#navigator-service-worker-getRegistration>
    fn GetRegistration(&self, realm: &mut CurrentRealm, client_url: USVString) -> RootedPromise {
        let global = self.global();
        let promise = Promise::new_in_realm(realm);

        // Step 3 and 4.
        let Ok(mut client_url) = global.api_base_url().join(&client_url.0) else {
            promise.reject_error(realm, Error::Type(c"This is not an address".to_owned()));
            return promise;
        };
        // Step 5.
        client_url.set_fragment(None);
        // Step 6.
        if &client_url.origin() != global.origin().immutable() {
            promise.reject_error(realm, Error::Security(None));
            return promise;
        }
        ask(realm, &global, &promise, |storage_key, result_handler| {
            ServiceWorkerAlgorithm::MatchServiceWorkerRegistration {
                storage_key,
                client_url,
                result_handler,
            }
        });
        promise
    }

    /// <https://w3c.github.io/ServiceWorker/#navigator-service-worker-getRegistrations>
    fn GetRegistrations(&self, realm: &mut CurrentRealm) -> RootedPromise {
        let promise = Promise::new_in_realm(realm);
        ask(
            realm,
            &self.global(),
            &promise,
            |storage_key, result_handler| ServiceWorkerAlgorithm::GetRegistrations {
                storage_key,
                result_handler,
            },
        );
        promise
    }

    /// <https://w3c.github.io/ServiceWorker/#dom-serviceworkercontainer-startmessages>
    fn StartMessages(&self, cx: &mut JSContext) {
        self.take_messages(cx);
    }

    // https://w3c.github.io/ServiceWorker/#dom-serviceworkercontainer-oncontrollerchange
    event_handler!(
        controllerchange,
        GetOncontrollerchange,
        SetOncontrollerchange
    );

    /// <https://w3c.github.io/ServiceWorker/#dom-serviceworkercontainer-onmessage>
    fn GetOnmessage(&self, cx: &mut JSContext) -> Option<RootedCallback<EventHandlerNonNull>> {
        self.upcast::<EventTarget>()
            .get_event_handler_common(cx, "message")
    }

    /// <https://w3c.github.io/ServiceWorker/#dom-serviceworkercontainer-onmessage>
    fn SetOnmessage(&self, cx: &mut JSContext, listener: Option<RootedCallback<EventHandlerNonNull>>) {
        self.upcast::<EventTarget>()
            .set_event_handler_common(cx, "message", listener);
        self.take_messages(cx);
    }

    // <https://w3c.github.io/ServiceWorker/#dom-serviceworkercontainer-onmessageerror>
    event_handler!(messageerror, GetOnmessageerror, SetOnmessageerror);
}

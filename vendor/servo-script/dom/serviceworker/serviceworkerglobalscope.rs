/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The global of a service worker. local patch: it runs the scripts that the manager gives it,
//! and tells it when each event is over.

use std::borrow::Cow;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::thread::{self, JoinHandle};

use crossbeam_channel::{Receiver, Sender};
#[cfg(feature = "devtools")]
use devtools_traits::DevtoolScriptControlMsg;
use dom_struct::dom_struct;
use fonts::FontContext;
use js::context::{JSContext, RawJSContext};
use js::jsapi::JS_AddInterruptCallback;
use js::jsval::UndefinedValue;
use js::realm::CurrentRealm;
use net_traits::CustomResponseMediator;
use net_traits::request::InsecureRequestsPolicy;
use parking_lot::Mutex;
use rand::random;
use script_bindings::cell::DomRefCell;
use script_bindings::interfaces::HasOrigin;
use servo_base::id::{PipelineId, ServiceWorkerId};
use servo_constellation_traits::{
    DOMMessage, ServiceWorkerInfo, ServiceWorkerRegistrationInfo, ServiceWorkerState,
    WorkerGlobalScopeInit,
};
use servo_url::{MutableOrigin, ServoUrl};
use style::thread_state::{self, ThreadState};
use uuid::Uuid;

use super::scripts::{ImportedScript, Scripts};
use super::serviceworker_manager::{ClientInfo, ToManager};
use crate::dom::abstractworker::WorkerScriptMsg;
use crate::dom::abstractworkerglobalscope::{WorkerEventLoopMethods, run_worker_event_loop};
use crate::dom::bindings::codegen::Bindings::ServiceWorkerGlobalScopeBinding;
use crate::dom::bindings::codegen::Bindings::ServiceWorkerGlobalScopeBinding::ServiceWorkerGlobalScopeMethods;
use crate::dom::bindings::codegen::Bindings::WorkerBinding::WorkerType;
use crate::dom::bindings::codegen::UnionTypes::ClientOrServiceWorkerOrMessagePort;
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::root::{DomRoot, MutNullableDom};
use crate::dom::bindings::str::DOMString;
use crate::dom::bindings::structuredclone;
use crate::dom::bindings::trace::CustomTraceable;
use crate::dom::bindings::utils::define_all_exposed_interfaces;
use crate::dom::client::Client;
use crate::dom::clients::Clients;
use crate::dom::dedicatedworkerglobalscope::AutoWorkerReset;
use crate::dom::eventtarget::EventTarget;
use crate::dom::extendableevent::ExtendableEvent;
use crate::dom::extendablemessageevent::ExtendableMessageEvent;
use crate::dom::fetchevent::FetchEvent;
use crate::dom::globalscope::GlobalScope;
use crate::dom::promise::{Promise, RootedPromise};
use crate::dom::serviceworker::ServiceWorker;
use crate::dom::serviceworkerregistration::ServiceWorkerRegistration;
#[cfg(feature = "webgpu")]
use crate::dom::webgpu::identityhub::IdentityHub;
use crate::dom::worker::TrustedWorkerAddress;
use crate::dom::workerglobalscope::WorkerGlobalScope;
use crate::messaging::{CommonScriptMsg, ScriptEventLoopSender};
use crate::realms::enter_auto_realm;
use crate::runtime::script_runtime::{IntroductionType, Runtime, ThreadSafeJSContext};
use crate::scripting::fetching_options::ScriptFetchOptions;
use crate::scripting::script_execution::{RethrowErrors, ScriptOptions};
use crate::tasks::task_queue::{QueuedTask, QueuedTaskConversion, TaskQueue};

/// An event of a worker, as the manager waits for its end.
#[derive(Clone, Copy, Debug, MallocSizeOf, PartialEq)]
pub(crate) enum ServiceWorkerEvent {
    Install,
    Activate,
    Other,
}

/// Messages used to control service worker event loop
#[derive(MallocSizeOf)]
pub(crate) enum ServiceWorkerScriptMsg {
    /// Message common to all workers
    CommonWorker(WorkerScriptMsg),
    /// `Install` or `Activate`.
    Event(ServiceWorkerEvent),
    /// A page's `postMessage()`, and the page.
    Message(#[ignore_malloc_size_of = "Short-lived"] Box<(DOMMessage, Option<ClientInfo>)>),
    /// A request that the worker may answer, and the page it is of.
    Request(#[ignore_malloc_size_of = "Short-lived"] Box<(CustomResponseMediator, Option<Uuid>)>),
    RegistrationChanged(#[ignore_malloc_size_of = "Short-lived"] Box<ServiceWorkerRegistrationInfo>),
    /// Wake-up call from the task queue.
    WakeUp,
    /// Message to set online state on service worker
    SetNetworkOnlineState(bool),
}

impl QueuedTaskConversion for ServiceWorkerScriptMsg {
    fn pipeline_id(&self) -> Option<PipelineId> {
        // Workers always return None, since the pipeline_id is only used to check for document activity,
        // and this check does not apply to worker event-loops.
        None
    }

    fn into_queued_task(self) -> Option<QueuedTask> {
        let script_msg = match self {
            ServiceWorkerScriptMsg::CommonWorker(WorkerScriptMsg::Common(script_msg)) => script_msg,
            _ => return None,
        };
        let (event_category, task, pipeline_id, task_source) = match script_msg {
            CommonScriptMsg::Task(category, boxed, pipeline_id, task_source) => {
                (category, boxed, pipeline_id, task_source)
            },
            _ => return None,
        };
        Some(QueuedTask {
            worker: None,
            event_category,
            task,
            pipeline_id,
            task_source,
        })
    }

    fn from_queued_task(queued_task: QueuedTask) -> Self {
        let script_msg = CommonScriptMsg::Task(
            queued_task.event_category,
            queued_task.task,
            queued_task.pipeline_id,
            queued_task.task_source,
        );
        ServiceWorkerScriptMsg::CommonWorker(WorkerScriptMsg::Common(script_msg))
    }

    fn inactive_msg() -> Self {
        // Inactive is only relevant in the context of a browsing-context event-loop.
        panic!("Workers should never receive messages marked as inactive");
    }

    fn wake_up_msg() -> Self {
        ServiceWorkerScriptMsg::WakeUp
    }

    fn is_wake_up(&self) -> bool {
        matches!(self, ServiceWorkerScriptMsg::WakeUp)
    }
}

/// Messages sent from the manager.
pub(crate) enum ServiceWorkerControlMsg {
    /// Shutdown.
    Exit,
}

pub(crate) enum MixedMessage {
    ServiceWorker(ServiceWorkerScriptMsg),
    #[cfg(feature = "devtools")]
    Devtools(DevtoolScriptControlMsg),
    Control(ServiceWorkerControlMsg),
    Timer,
}

/// What a worker is started with.
pub(crate) struct ServiceWorkerStart {
    pub(crate) init: WorkerGlobalScopeInit,
    pub(crate) script_url: ServoUrl,
    pub(crate) scripts: Arc<Mutex<Scripts>>,
    pub(crate) registration: ServiceWorkerRegistrationInfo,
    pub(crate) worker: ServiceWorkerInfo,
    pub(crate) own_sender: Sender<ServiceWorkerScriptMsg>,
    pub(crate) receiver: Receiver<ServiceWorkerScriptMsg>,
    pub(crate) manager: Sender<ToManager>,
    pub(crate) control_receiver: Receiver<ServiceWorkerControlMsg>,
    pub(crate) context_sender: Sender<ThreadSafeJSContext>,
    pub(crate) closing: Arc<AtomicBool>,
    pub(crate) font_context: Arc<FontContext>,
}

#[dom_struct]
pub(crate) struct ServiceWorkerGlobalScope {
    workerglobalscope: WorkerGlobalScope,

    #[no_trace]
    task_queue: TaskQueue<ServiceWorkerScriptMsg>,

    own_sender: Sender<ServiceWorkerScriptMsg>,

    #[no_trace]
    #[ignore_malloc_size_of = "Channels are hard"]
    manager: Sender<ToManager>,

    /// A receiver of control messages,
    /// currently only used to signal shutdown.
    #[no_trace]
    control_receiver: Receiver<ServiceWorkerControlMsg>,

    /// <https://w3c.github.io/ServiceWorker/#dfn-script-resource-map>
    #[no_trace]
    #[ignore_malloc_size_of = "Belongs to the manager"]
    scripts: Arc<Mutex<Scripts>>,

    #[no_trace]
    worker: DomRefCell<ServiceWorkerInfo>,

    /// As the manager last told of it.
    #[no_trace]
    registration: DomRefCell<ServiceWorkerRegistrationInfo>,

    clients: MutNullableDom<Clients>,
}

impl WorkerEventLoopMethods for ServiceWorkerGlobalScope {
    type WorkerMsg = ServiceWorkerScriptMsg;
    type ControlMsg = ServiceWorkerControlMsg;
    type Event = MixedMessage;

    fn task_queue(&self) -> &TaskQueue<ServiceWorkerScriptMsg> {
        &self.task_queue
    }

    fn handle_event(&self, event: MixedMessage, cx: &mut JSContext) -> bool {
        self.handle_mixed_message(event, cx)
    }

    fn handle_worker_post_event(
        &self,
        _worker: &TrustedWorkerAddress,
    ) -> Option<AutoWorkerReset<'_>> {
        None
    }

    fn from_control_msg(msg: ServiceWorkerControlMsg) -> MixedMessage {
        MixedMessage::Control(msg)
    }

    fn from_worker_msg(msg: ServiceWorkerScriptMsg) -> MixedMessage {
        MixedMessage::ServiceWorker(msg)
    }

    #[cfg(feature = "devtools")]
    fn from_devtools_msg(msg: DevtoolScriptControlMsg) -> MixedMessage {
        MixedMessage::Devtools(msg)
    }

    fn from_timer_msg() -> MixedMessage {
        MixedMessage::Timer
    }

    fn control_receiver(&self) -> &Receiver<ServiceWorkerControlMsg> {
        &self.control_receiver
    }
}

impl ServiceWorkerGlobalScope {
    fn new(
        start: ServiceWorkerStart,
        runtime: Runtime,
        cx: &mut JSContext,
    ) -> DomRoot<ServiceWorkerGlobalScope> {
        let scope = Box::new(ServiceWorkerGlobalScope {
            workerglobalscope: WorkerGlobalScope::new_inherited(
                start.init,
                DOMString::new(),
                WorkerType::Classic,
                start.script_url,
                runtime,
                None,
                start.closing,
                #[cfg(feature = "webgpu")]
                Arc::new(IdentityHub::default()),
                InsecureRequestsPolicy::DoNotUpgrade,
                start.font_context,
                Some(ScriptEventLoopSender::ServiceWorker(
                    start.own_sender.clone(),
                )),
            ),
            task_queue: TaskQueue::new(start.receiver),
            own_sender: start.own_sender,
            manager: start.manager,
            control_receiver: start.control_receiver,
            scripts: start.scripts,
            worker: DomRefCell::new(start.worker),
            registration: DomRefCell::new(start.registration),
            clients: Default::default(),
        });
        ServiceWorkerGlobalScopeBinding::Wrap::<crate::DomTypeHolder>(cx, &scope.origin(), scope)
    }

    /// <https://w3c.github.io/ServiceWorker/#run-service-worker-algorithm>
    #[expect(unsafe_code)]
    pub(crate) fn run_serviceworker_scope(start: ServiceWorkerStart) -> JoinHandle<()> {
        thread::Builder::new()
            .name(format!("SW:{}", start.script_url.debug_compact()))
            .spawn(move || {
                thread_state::initialize(ThreadState::SCRIPT | ThreadState::IN_WORKER);
                let runtime = Runtime::new(None);
                // SAFETY: We are in a new thread, so this first cx.
                // It is OK to have it separated of runtime here,
                // because it will never outlive it (runtime destruction happens at the end of this function
                let mut cx = unsafe { runtime.cx() };
                let cx = &mut cx;
                let context_for_interrupt = runtime.thread_safe_js_context();
                let _ = start.context_sender.send(context_for_interrupt);

                let url = start.script_url.clone();
                let service_worker = ServiceWorkerGlobalScope::new(start, runtime, cx);
                let worker_global_scope = service_worker.upcast::<WorkerGlobalScope>();
                let global_scope = service_worker.upcast::<GlobalScope>();

                unsafe {
                    // Handle interrupt requests
                    JS_AddInterruptCallback(cx.raw_cx(), Some(interrupt_callback));
                }
                service_worker.run_script(cx, url);

                let reporter_name = format!("service-worker-reporter-{}", random::<u64>());
                global_scope.mem_profiler_chan().run_with_memory_reporting(
                    || {
                        while !worker_global_scope.is_closing() {
                            run_worker_event_loop(&*service_worker, None, cx);
                        }
                    },
                    reporter_name,
                    service_worker.event_loop_sender(),
                    CommonScriptMsg::CollectReports,
                );

                global_scope.tear_down();
                worker_global_scope.clear_js_runtime();
            })
            .expect("Thread spawning failed")
    }

    fn run_script(&self, cx: &mut JSContext, url: ServoUrl) {
        let worker = self.upcast::<WorkerGlobalScope>();
        let global = self.upcast::<GlobalScope>();
        let (source, policy_container) = {
            let scripts = self.scripts.lock();
            (scripts.source.clone(), scripts.policy_container())
        };
        worker.set_policy_container(policy_container);

        let mut realm = enter_auto_realm(cx, worker);
        let cx = &mut realm.current_realm();
        define_all_exposed_interfaces(cx, global);
        let script = global.create_a_classic_script(
            cx,
            Cow::Owned(source),
            url,
            ScriptOptions::External,
            ScriptFetchOptions::default_classic_script(),
            Some(IntroductionType::WORKER),
            1,
        );
        let ok = global
            .run_a_classic_script(cx, script, RethrowErrors::No, None)
            .is_ok();
        self.tell_manager(ToManager::Ran {
            worker: self.worker_id(),
            ok,
            handles_fetch: self
                .upcast::<EventTarget>()
                .has_listeners_for(&atom!("fetch")),
        });
    }

    pub(crate) fn worker_id(&self) -> ServiceWorkerId {
        self.worker.borrow().id
    }

    pub(crate) fn is_installing(&self) -> bool {
        matches!(
            self.worker.borrow().state,
            ServiceWorkerState::Parsed | ServiceWorkerState::Installing
        )
    }

    pub(crate) fn tell_manager(&self, message: ToManager) {
        let _ = self.manager.send(message);
    }

    /// Asks the manager, which never waits for a worker.
    pub(crate) fn ask_manager<T>(
        &self,
        question: impl FnOnce(ServiceWorkerId, Sender<T>) -> ToManager,
    ) -> Option<T> {
        let (sender, receiver) = crossbeam_channel::bounded(1);
        self.tell_manager(question(self.worker_id(), sender));
        receiver.recv().ok()
    }

    pub(crate) fn event_is_over(&self, event: ServiceWorkerEvent, ok: bool) {
        self.tell_manager(ToManager::EventDone {
            worker: self.worker_id(),
            event,
            ok,
        });
    }

    /// A script that `importScripts()` asks for: `None` is for the network to fetch, which only
    /// a worker that is not installed yet may use.
    pub(crate) fn imported_script(&self, url: &ServoUrl) -> Result<Option<ImportedScript>, ()> {
        let scripts = self.scripts.lock();
        match scripts.imported.get(url) {
            Some(script) => Ok(Some(script.clone())),
            None if scripts.is_complete => Err(()),
            None => Ok(None),
        }
    }

    pub(crate) fn keep_imported_script(&self, url: ServoUrl, script: ImportedScript) {
        self.scripts.lock().imported.insert(url, script);
    }

    fn handle_mixed_message(&self, msg: MixedMessage, cx: &mut JSContext) -> bool {
        match msg {
            #[cfg(feature = "devtools")]
            MixedMessage::Devtools(msg) => self
                .upcast::<WorkerGlobalScope>()
                .handle_devtools_message(msg, cx),
            MixedMessage::ServiceWorker(msg) => {
                self.handle_script_event(msg, cx);
            },
            MixedMessage::Control(ServiceWorkerControlMsg::Exit) => {
                return false;
            },
            MixedMessage::Timer => {},
        }
        true
    }

    fn handle_script_event(&self, msg: ServiceWorkerScriptMsg, cx: &mut JSContext) {
        match msg {
            ServiceWorkerScriptMsg::CommonWorker(WorkerScriptMsg::DOMMessage(_)) => {},
            ServiceWorkerScriptMsg::CommonWorker(WorkerScriptMsg::Common(msg)) => {
                self.upcast::<WorkerGlobalScope>().process_event(msg, cx);
            },
            ServiceWorkerScriptMsg::Event(kind) => {
                let name = match kind {
                    ServiceWorkerEvent::Install => atom!("install"),
                    _ => atom!("activate"),
                };
                let mut realm = enter_auto_realm(cx, self);
                let cx = &mut realm.current_realm();
                let event = ExtendableEvent::new(cx, self, name, false, false);
                event.fire(cx, self, kind);
            },
            ServiceWorkerScriptMsg::Message(message) => {
                let (message, source) = *message;
                self.handle_message(cx, message, source);
            },
            ServiceWorkerScriptMsg::Request(request) => {
                let (mediator, client) = *request;
                let mut realm = enter_auto_realm(cx, self);
                let cx = &mut realm.current_realm();
                FetchEvent::ask(cx, self, mediator, client);
            },
            ServiceWorkerScriptMsg::RegistrationChanged(info) => {
                let own = [
                    &info.installing_worker,
                    &info.waiting_worker,
                    &info.active_worker,
                ]
                .into_iter()
                .flatten()
                .find(|worker| worker.id == self.worker_id());
                self.worker.borrow_mut().state = own
                    .map(|worker| worker.state.clone())
                    .unwrap_or(ServiceWorkerState::Redundant);
                let worker = self.worker.borrow().clone();
                *self.registration.borrow_mut() = (*info).clone();
                let mut realm = enter_auto_realm(cx, self);
                let cx = &mut realm.current_realm();
                let global = self.upcast::<GlobalScope>();
                global.service_worker_registration_changed(cx, &info, false);
                global.service_worker_changed(cx, worker.id, worker.state);
                for worker in [
                    info.installing_worker,
                    info.waiting_worker,
                    info.active_worker,
                ]
                .into_iter()
                .flatten()
                {
                    global.service_worker_changed(cx, worker.id, worker.state);
                }
            },
            ServiceWorkerScriptMsg::WakeUp => {},
            ServiceWorkerScriptMsg::SetNetworkOnlineState(online) => {
                self.upcast::<WorkerGlobalScope>()
                    .set_network_online_state(online);
            },
        }
    }

    /// <https://w3c.github.io/ServiceWorker/#service-worker-postmessage-options>
    fn handle_message(
        &self,
        cx: &mut JSContext,
        message: DOMMessage,
        source: Option<ClientInfo>,
    ) {
        let global = self.upcast::<GlobalScope>();
        let mut realm = enter_auto_realm(cx, self);
        let cx = &mut realm.current_realm();
        rooted!(&in(cx) let mut data = UndefinedValue());
        let source = source.map(|client| {
            ClientOrServiceWorkerOrMessagePort::Client(Client::of(cx, self, client))
        });
        let ports = structuredclone::read(cx, global, message.data, data.handle_mut()).ok();
        ExtendableMessageEvent::fire_at(
            cx,
            self,
            data.handle(),
            DOMString::from(message.origin.ascii_serialization().into_owned()),
            source.as_ref(),
            ports,
        );
    }

    pub(crate) fn event_loop_sender(&self) -> ScriptEventLoopSender {
        ScriptEventLoopSender::ServiceWorker(self.own_sender.clone())
    }
}

#[expect(unsafe_code)]
unsafe extern "C" fn interrupt_callback(cx: *mut RawJSContext) -> bool {
    // SAFETY: it is safe to construct a JSContext from engine hook.
    let mut cx = unsafe { JSContext::from_ptr(std::ptr::NonNull::new(cx).unwrap()) };
    let mut realm = CurrentRealm::assert(&mut cx);

    let global = GlobalScope::from_current_realm(&mut realm);
    let worker =
        DomRoot::downcast::<WorkerGlobalScope>(global).expect("global is not a worker scope");
    assert!(worker.is::<ServiceWorkerGlobalScope>());

    // A false response causes the script to terminate
    !worker.is_closing()
}

impl ServiceWorkerGlobalScopeMethods<crate::DomTypeHolder> for ServiceWorkerGlobalScope {
    /// <https://w3c.github.io/ServiceWorker/#dom-serviceworkerglobalscope-clients>
    fn Clients(&self, cx: &mut JSContext) -> DomRoot<Clients> {
        self.clients.or_init(|| Clients::new(cx, self))
    }

    /// <https://w3c.github.io/ServiceWorker/#dom-serviceworkerglobalscope-registration>
    fn Registration(&self, cx: &mut JSContext) -> DomRoot<ServiceWorkerRegistration> {
        let info = self.registration.borrow().clone();
        self.upcast::<GlobalScope>()
            .get_serviceworker_registration(cx, &info)
    }

    /// <https://w3c.github.io/ServiceWorker/#dom-serviceworkerglobalscope-serviceworker>
    fn ServiceWorker(&self, cx: &mut JSContext) -> DomRoot<ServiceWorker> {
        let info = self.worker.borrow().clone();
        let scope = self.registration.borrow().scope_url.clone();
        self.upcast::<GlobalScope>()
            .get_serviceworker(cx, &info, &scope)
    }

    /// <https://w3c.github.io/ServiceWorker/#dom-serviceworkerglobalscope-skipwaiting>
    fn SkipWaiting(&self, cx: &mut JSContext) -> RootedPromise {
        self.tell_manager(ToManager::SkipWaiting(self.worker_id()));
        Promise::new_resolved(cx, self.upcast(), ())
    }

    // https://w3c.github.io/ServiceWorker/#dom-serviceworkerglobalscope-oninstall
    event_handler!(install, GetOninstall, SetOninstall);

    // https://w3c.github.io/ServiceWorker/#dom-serviceworkerglobalscope-onactivate
    event_handler!(activate, GetOnactivate, SetOnactivate);

    // https://w3c.github.io/ServiceWorker/#dom-serviceworkerglobalscope-onfetch
    event_handler!(fetch, GetOnfetch, SetOnfetch);

    // https://w3c.github.io/ServiceWorker/#dom-serviceworkerglobalscope-onmessage
    event_handler!(message, GetOnmessage, SetOnmessage);

    // https://w3c.github.io/ServiceWorker/#dom-serviceworkerglobalscope-onmessageerror
    event_handler!(messageerror, GetOnmessageerror, SetOnmessageerror);
}

impl HasOrigin for ServiceWorkerGlobalScope {
    fn origin(&self) -> MutableOrigin {
        self.upcast::<WorkerGlobalScope>().origin()
    }
}

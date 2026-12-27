/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */


//! The service worker manager of an origin has its registrations and its workers. It starts a
//! worker when there is an event for it, and stops it when it has had nothing to do for a while.
//! local patch: upstream's keeps one worker for each registration and never activates it.

use std::cell::OnceCell;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, select, unbounded};
use fonts::{FontContext, SystemFontServiceProxy};
use fonts_traits::SystemFontServiceProxySender;
use net_traits::{CoreResourceMsg, CustomResponse, CustomResponseMediator};
use paint_api::CrossProcessPaintApi;
use parking_lot::Mutex;
use percent_encoding::{NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use serde::{Deserialize, Serialize};
use servo_base::generic_channel::{self, GenericCallback, RoutedReceiver};
use servo_base::id::{
    PipelineId, PipelineNamespace, ServiceWorkerId, ServiceWorkerRegistrationId, WorkerId,
};
use servo_config::{opts, pref};
use servo_constellation_traits::{
    DOMMessage, Job, JobError, JobResult, JobResultValue, JobType, SWManagerSenders,
    ServiceWorkerAlgorithm, ServiceWorkerAlgorithmResult, ServiceWorkerInfo,
    ServiceWorkerManagerFactory, ServiceWorkerMsg, ServiceWorkerRegistrationInfo,
    ServiceWorkerState, StructuredSerializedData, UpdateViaCache, WorkerGlobalScopeInit,
};
use servo_url::{ImmutableOrigin, ServoUrl};
use uuid::Uuid;

use super::scripts::{Scripts, fetch_scripts};
use crate::dom::serviceworkerglobalscope::{
    ServiceWorkerControlMsg, ServiceWorkerEvent, ServiceWorkerGlobalScope, ServiceWorkerScriptMsg,
    ServiceWorkerStart,
};
use crate::runtime::script_runtime::ThreadSafeJSContext;

/// How long a worker stays there with nothing to do.
const IDLE: Duration = Duration::from_secs(30);

/// How often, at most, pages that open make a registration look for a new script.
const BETWEEN_UPDATES: Duration = Duration::from_secs(60);

/// What the workers, and the thread that fetches their scripts, tell the manager.
pub(crate) enum ToManager {
    /// The script of a worker that was just started ran to its end, or not.
    Ran {
        worker: ServiceWorkerId,
        ok: bool,
        handles_fetch: bool,
    },
    EventDone {
        worker: ServiceWorkerId,
        event: ServiceWorkerEvent,
        ok: bool,
    },
    SkipWaiting(ServiceWorkerId),
    Claim(ServiceWorkerId, Sender<bool>),
    Clients(ServiceWorkerId, Sender<Vec<ClientInfo>>),
    MessageToClient {
        worker: ServiceWorkerId,
        client: Uuid,
        data: StructuredSerializedData,
    },
    Fetched {
        scope: ServoUrl,
        scripts: Result<Scripts, JobError>,
    },
    /// The person deletes what the sites keep.
    Forget,
}

/// <https://w3c.github.io/ServiceWorker/#client>, as a worker sees it.
#[derive(Clone, Debug)]
pub(crate) struct ClientInfo {
    pub(crate) id: Uuid,
    pub(crate) url: ServoUrl,
    pub(crate) is_top_level: bool,
    pub(crate) is_controlled: bool,
}

struct Client {
    id: Uuid,
    url: ServoUrl,
    is_top_level: bool,
    /// <https://w3c.github.io/ServiceWorker/#dfn-control>
    controller: Option<ServiceWorkerRegistrationId>,
    /// The page's `navigator.serviceWorker`, once it has used it, and what it missed before.
    page: Option<GenericCallback<ServiceWorkerAlgorithmResult>>,
    missed: Vec<ServiceWorkerAlgorithmResult>,
    waits_for_ready: bool,
    /// It is only kept for when the person goes back to it. No worker waits for it or sees it.
    is_away: bool,
}

impl Client {
    fn new(url: ServoUrl, is_top_level: bool) -> Self {
        Client {
            id: Uuid::new_v4(),
            url,
            is_top_level,
            controller: None,
            page: None,
            missed: vec![],
            waits_for_ready: false,
            is_away: false,
        }
    }
}

/// A worker that runs, on a thread of its own.
struct Running {
    sender: Sender<ServiceWorkerScriptMsg>,
    control: Sender<ServiceWorkerControlMsg>,
    thread: JoinHandle<()>,
    context: ThreadSafeJSContext,
    closing: Arc<AtomicBool>,
    /// The events it was given and has not finished with.
    busy: usize,
    last_used: Instant,
}

impl Running {
    /// <https://w3c.github.io/ServiceWorker/#terminate-service-worker>
    fn stop(self) -> JoinHandle<()> {
        self.closing.store(true, Ordering::SeqCst);
        let _ = self.control.send(ServiceWorkerControlMsg::Exit);
        self.context.request_interrupt_callback();
        self.thread
    }
}

/// <https://w3c.github.io/ServiceWorker/#dfn-service-worker>
struct ServiceWorker {
    id: ServiceWorkerId,
    script_url: ServoUrl,
    scripts: Arc<Mutex<Scripts>>,
    state: ServiceWorkerState,
    handles_fetch: bool,
    skips_waiting: bool,
    registration: ServiceWorkerRegistrationId,
    running: Option<Running>,
    /// The requests that wait for it to be activated.
    waiting_requests: Vec<CustomResponseMediator>,
}

impl ServiceWorker {
    fn new(
        script_url: ServoUrl,
        scripts: Scripts,
        registration: ServiceWorkerRegistrationId,
    ) -> Self {
        ServiceWorker {
            id: ServiceWorkerId::new(),
            script_url,
            scripts: Arc::new(Mutex::new(scripts)),
            state: ServiceWorkerState::Parsed,
            handles_fetch: false,
            skips_waiting: false,
            registration,
            running: None,
            waiting_requests: vec![],
        }
    }

    fn info(&self) -> ServiceWorkerInfo {
        ServiceWorkerInfo {
            id: self.id,
            script_url: self.script_url.clone(),
            state: self.state.clone(),
        }
    }
}

/// <https://w3c.github.io/ServiceWorker/#service-worker-registration-concept>
struct ServiceWorkerRegistration {
    scope: ServoUrl,
    update_via_cache: UpdateViaCache,
    installing: Option<ServiceWorkerId>,
    waiting: Option<ServiceWorkerId>,
    active: Option<ServiceWorkerId>,
    last_update: Option<Instant>,
    /// Unregistered: it goes away with the last page that it controls.
    is_removed: bool,
}

impl ServiceWorkerRegistration {
    /// <https://w3c.github.io/ServiceWorker/#get-newest-worker>
    fn newest(&self) -> Option<ServiceWorkerId> {
        self.installing.or(self.waiting).or(self.active)
    }
}

/// A registration as it is on the disk.
#[derive(Deserialize, Serialize)]
struct KeptRegistration {
    scope: ServoUrl,
    script_url: ServoUrl,
    update_via_cache: UpdateViaCache,
    scripts: Scripts,
    handles_fetch: bool,
    is_activated: bool,
}

/// A job of a scope: <https://w3c.github.io/ServiceWorker/#dfn-job>
struct ScopeJob {
    job_type: JobType,
    script_url: Option<ServoUrl>,
    update_via_cache: UpdateViaCache,
    referrer: Option<ServoUrl>,
    client: Option<GenericCallback<ServiceWorkerAlgorithmResult>>,
    /// The worker that is being started or installed for it.
    worker: Option<ServiceWorkerId>,
}

impl ScopeJob {
    fn update() -> Self {
        ScopeJob {
            job_type: JobType::Update,
            script_url: None,
            update_via_cache: UpdateViaCache::Imports,
            referrer: None,
            client: None,
            worker: None,
        }
    }

    /// <https://w3c.github.io/ServiceWorker/#resolve-job-promise>, or the rejection of it.
    fn settle(&mut self, result: JobResult) {
        if let Some(client) = self.client.take() {
            let _ = client.send(ServiceWorkerAlgorithmResult::Job(result));
        }
    }
}

/// The managers that run, for when the person deletes what the sites keep.
static MANAGERS: Mutex<Vec<Sender<ToManager>>> = Mutex::new(vec![]);

/// A folder of the browser's, when it has one.
pub(super) fn folder(name: &str) -> Option<PathBuf> {
    let options = opts::get();
    if options.temporary_storage {
        return None;
    }
    Some(options.config_dir.as_ref()?.join(name))
}

/// The name of an origin's file or folder.
pub(super) fn name_of(origin: &ImmutableOrigin) -> String {
    utf8_percent_encode(&origin.ascii_serialization(), NON_ALPHANUMERIC).to_string()
}

fn file_of(origin: &ImmutableOrigin) -> Option<PathBuf> {
    Some(folder("service_workers")?.join(name_of(origin)))
}

/// Deletes the service workers of every origin.
pub fn forget_service_workers() {
    if let Some(folder) = folder("service_workers") {
        let _ = std::fs::remove_dir_all(folder);
    }
    MANAGERS
        .lock()
        .retain(|manager| manager.send(ToManager::Forget).is_ok());
}

/// A structure managing all registrations and workers for a given origin.
pub struct ServiceWorkerManager {
    origin: ImmutableOrigin,
    registrations: HashMap<ServiceWorkerRegistrationId, ServiceWorkerRegistration>,
    /// <https://w3c.github.io/ServiceWorker/#dfn-scope-to-registration-map>
    scopes: HashMap<ServoUrl, ServiceWorkerRegistrationId>,
    workers: HashMap<ServiceWorkerId, ServiceWorker>,
    clients: HashMap<PipelineId, Client>,
    /// <https://w3c.github.io/ServiceWorker/#dfn-scope-to-job-queue-map>
    jobs: HashMap<ServoUrl, VecDeque<ScopeJob>>,
    own_sender: Sender<ToManager>,
    init: WorkerGlobalScopeInit,
    system_fonts: SystemFontServiceProxySender,
    paint_api: CrossProcessPaintApi,
    /// Shared by the workers.
    font_context: OnceCell<Arc<FontContext>>,
}

impl ServiceWorkerManager {
    fn run(
        mut self,
        from_constellation: RoutedReceiver<ServiceWorkerMsg>,
        from_network: RoutedReceiver<CustomResponseMediator>,
        from_workers: Receiver<ToManager>,
    ) {
        PipelineNamespace::auto_install();
        self.read_kept();
        loop {
            // Without a worker that runs there is nothing to look after.
            let pause = if self.workers.values().any(|worker| worker.running.is_some()) {
                crossbeam_channel::after(Duration::from_secs(5))
            } else {
                crossbeam_channel::never()
            };
            select! {
                recv(from_constellation) -> message => {
                    let Ok(Ok(message)) = message else { break };
                    if !self.handle_message_from_constellation(message) {
                        break;
                    }
                },
                recv(from_network) -> message => {
                    let Ok(Ok(mediator)) = message else { break };
                    self.handle_request(mediator);
                },
                recv(from_workers) -> message => {
                    if let Ok(message) = message {
                        self.handle_message_from_worker(message);
                    }
                },
                recv(pause) -> _ => self.stop_idle_workers(),
            }
        }

        // The workers' runtimes go before the engine's, unless one does not stop.
        let threads: Vec<_> = self
            .workers
            .into_values()
            .filter_map(|worker| worker.running.map(Running::stop))
            .collect();
        let deadline = Instant::now() + Duration::from_secs(2);
        while threads.iter().any(|thread| !thread.is_finished()) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
    }

    // What is on the disk.

    fn read_kept(&mut self) {
        let kept: Vec<KeptRegistration> = file_of(&self.origin)
            .and_then(|file| std::fs::read(file).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        for kept in kept {
            if kept.scope.origin() != self.origin || kept.script_url.origin() != self.origin {
                continue;
            }
            let id = ServiceWorkerRegistrationId::new();
            let mut worker = ServiceWorker::new(kept.script_url, kept.scripts, id);
            worker.scripts.lock().is_complete = true;
            worker.handles_fetch = kept.handles_fetch;
            let mut registration = ServiceWorkerRegistration {
                scope: kept.scope.clone(),
                update_via_cache: kept.update_via_cache,
                installing: None,
                waiting: None,
                active: None,
                last_update: None,
                is_removed: false,
            };
            if kept.is_activated {
                worker.state = ServiceWorkerState::Activated;
                registration.active = Some(worker.id);
            } else {
                worker.state = ServiceWorkerState::Installed;
                registration.waiting = Some(worker.id);
            }
            self.workers.insert(worker.id, worker);
            self.registrations.insert(id, registration);
            self.scopes.insert(kept.scope, id);
            self.try_activate(id);
        }
    }

    fn keep(&self) {
        let Some(file) = file_of(&self.origin) else {
            return;
        };
        let kept: Vec<_> = self
            .scopes
            .values()
            .filter_map(|id| {
                let registration = self.registrations.get(id)?;
                let worker = self
                    .workers
                    .get(&registration.waiting.or(registration.active)?)?;
                Some(KeptRegistration {
                    scope: registration.scope.clone(),
                    script_url: worker.script_url.clone(),
                    update_via_cache: registration.update_via_cache,
                    scripts: worker.scripts.lock().clone(),
                    handles_fetch: worker.handles_fetch,
                    is_activated: matches!(worker.state, ServiceWorkerState::Activated),
                })
            })
            .collect();
        if kept.is_empty() {
            let _ = std::fs::remove_file(file);
            return;
        }
        // Written next to it first: a file cut in half would lose them all.
        let half = file.with_extension("new");
        let written = file
            .parent()
            .ok_or(std::io::ErrorKind::NotFound.into())
            .and_then(std::fs::create_dir_all)
            .and_then(|_| std::fs::write(&half, serde_json::to_vec(&kept)?))
            .and_then(|_| std::fs::rename(&half, &file));
        if let Err(error) = written {
            warn!("The service workers were not saved: {error}");
        }
    }

    // What the pages are told.

    fn info(&self, id: ServiceWorkerRegistrationId) -> Option<ServiceWorkerRegistrationInfo> {
        let registration = self.registrations.get(&id)?;
        let worker = |id: Option<ServiceWorkerId>| Some(self.workers.get(&id?)?.info());
        Some(ServiceWorkerRegistrationInfo {
            id,
            installing_worker: worker(registration.installing),
            waiting_worker: worker(registration.waiting),
            active_worker: worker(registration.active),
            scope_url: registration.scope.clone(),
            update_via_cache: registration.update_via_cache,
        })
    }

    fn tell_all(&self, message: impl Fn() -> ServiceWorkerAlgorithmResult) {
        for page in self.clients.values().filter_map(|client| client.page.as_ref()) {
            let _ = page.send(message());
        }
    }

    /// <https://w3c.github.io/ServiceWorker/#update-registration-state>
    fn tell_registration(&self, id: ServiceWorkerRegistrationId, update_found: bool) {
        let Some(info) = self.info(id) else {
            return;
        };
        self.tell_all(|| ServiceWorkerAlgorithmResult::RegistrationChanged {
            registration: info.clone(),
            update_found,
        });
        for worker in self.workers.values() {
            if worker.registration == id &&
                let Some(running) = &worker.running
            {
                let _ = running
                    .sender
                    .send(ServiceWorkerScriptMsg::RegistrationChanged(Box::new(
                        info.clone(),
                    )));
            }
        }
    }

    /// <https://w3c.github.io/ServiceWorker/#update-worker-state>
    fn set_state(&mut self, id: ServiceWorkerId, state: ServiceWorkerState) {
        if let Some(worker) = self.workers.get_mut(&id) {
            worker.state = state;
        }
    }

    fn tell_state(&self, id: ServiceWorkerId) {
        if let Some(worker) = self.workers.get(&id) {
            self.tell_all(|| {
                ServiceWorkerAlgorithmResult::WorkerChanged(id, worker.state.clone())
            });
        }
    }

    fn tell_controller(&self, client: &Client) {
        if let Some(page) = &client.page {
            let _ = page.send(ServiceWorkerAlgorithmResult::ControllerChanged(
                client.controller.and_then(|id| self.info(id)),
            ));
        }
    }

    /// The pages whose `ready` waits for a registration that has an active worker now.
    fn tell_ready(&mut self) {
        let waiting: Vec<_> = self
            .clients
            .iter()
            .filter(|(_, client)| client.waits_for_ready)
            .filter_map(|(pipeline, client)| {
                let id = self.matching(&client.url)?;
                self.registrations.get(&id)?.active?;
                Some((*pipeline, self.info(id)?))
            })
            .collect();
        for (pipeline, info) in waiting {
            if let Some(client) = self.clients.get_mut(&pipeline) {
                client.waits_for_ready = false;
                if let Some(page) = &client.page {
                    let _ = page.send(ServiceWorkerAlgorithmResult::Ready(info));
                }
            }
        }
    }

    /// <https://w3c.github.io/ServiceWorker/#match-service-worker-registration>
    fn matching(&self, url: &ServoUrl) -> Option<ServiceWorkerRegistrationId> {
        if url.origin() != self.origin {
            return None;
        }
        self.scopes
            .iter()
            .filter(|(scope, _)| url.as_str().starts_with(scope.as_str()))
            .max_by_key(|(scope, _)| scope.as_str().len())
            .map(|(_, id)| *id)
    }

    fn is_in_use(&self, id: ServiceWorkerRegistrationId) -> bool {
        self.clients
            .values()
            .any(|client| client.controller == Some(id) && !client.is_away)
    }

    // The workers.

    /// <https://w3c.github.io/ServiceWorker/#run-service-worker>
    fn start(&mut self, id: ServiceWorkerId) {
        let font_context = self
            .font_context
            .get_or_init(|| {
                Arc::new(FontContext::new(
                    SystemFontServiceProxy::new(&self.system_fonts),
                    self.paint_api.clone(),
                    self.init.resource_threads.clone(),
                ))
            })
            .clone();
        let Some(worker) = self.workers.get(&id) else {
            return;
        };
        let Some(registration) = self.info(worker.registration) else {
            return;
        };
        let mut init = self.init.clone();
        init.worker_id = WorkerId(Uuid::new_v4());
        let (sender, receiver) = unbounded();
        let (control, control_receiver) = unbounded();
        let (context_sender, context_receiver) = unbounded();
        let closing = Arc::new(AtomicBool::new(false));
        let thread = ServiceWorkerGlobalScope::run_serviceworker_scope(ServiceWorkerStart {
            init,
            script_url: worker.script_url.clone(),
            scripts: worker.scripts.clone(),
            registration,
            worker: worker.info(),
            own_sender: sender.clone(),
            receiver,
            manager: self.own_sender.clone(),
            control_receiver,
            context_sender,
            closing: closing.clone(),
            font_context,
        });
        let Ok(context) = context_receiver.recv() else {
            return;
        };
        if let Some(worker) = self.workers.get_mut(&id) {
            worker.running = Some(Running {
                sender,
                control,
                thread,
                context,
                closing,
                busy: 0,
                last_used: Instant::now(),
            });
        }
    }

    /// Gives an event to a worker, which is started if it has to be.
    fn send(&mut self, id: ServiceWorkerId, message: ServiceWorkerScriptMsg) {
        let is_running = self.workers.get(&id).is_some_and(|worker| {
            worker
                .running
                .as_ref()
                .is_some_and(|running| !running.thread.is_finished())
        });
        if !is_running {
            self.start(id);
        }
        if let Some(running) = self
            .workers
            .get_mut(&id)
            .and_then(|worker| worker.running.as_mut())
        {
            running.busy += 1;
            running.last_used = Instant::now();
            let _ = running.sender.send(message);
        }
    }

    fn stop_idle_workers(&mut self) {
        for worker in self.workers.values_mut() {
            if worker
                .running
                .as_ref()
                .is_some_and(|running| running.busy == 0 && running.last_used.elapsed() > IDLE) &&
                let Some(running) = worker.running.take()
            {
                running.stop();
            }
        }
    }

    /// A worker that is no use any more. It ends what it is doing first.
    fn discard(&mut self, id: ServiceWorkerId) {
        self.set_state(id, ServiceWorkerState::Redundant);
        self.tell_state(id);
        self.remove_if_done(id);
    }

    fn remove_if_done(&mut self, id: ServiceWorkerId) {
        let is_done = self.workers.get(&id).is_some_and(|worker| {
            matches!(worker.state, ServiceWorkerState::Redundant) &&
                worker.running.as_ref().is_none_or(|running| running.busy == 0)
        });
        if is_done && let Some(running) = self.workers.remove(&id).and_then(|w| w.running) {
            running.stop();
        }
    }

    // The registrations.

    /// <https://w3c.github.io/ServiceWorker/#clear-registration>
    fn clear(&mut self, id: ServiceWorkerRegistrationId) {
        let Some(registration) = self.registrations.get_mut(&id) else {
            return;
        };
        let workers = [
            registration.installing.take(),
            registration.waiting.take(),
            registration.active.take(),
        ];
        if self.scopes.get(&registration.scope) == Some(&id) {
            let scope = registration.scope.clone();
            self.scopes.remove(&scope);
        }
        self.tell_registration(id, false);
        self.registrations.remove(&id);
        for worker in workers.into_iter().flatten() {
            self.discard(worker);
        }
    }

    /// <https://w3c.github.io/ServiceWorker/#unregister>
    fn unregister(&mut self, scope: &ServoUrl) -> bool {
        let Some(id) = self.scopes.remove(scope) else {
            return false;
        };
        self.keep();
        if self.is_in_use(id) {
            if let Some(registration) = self.registrations.get_mut(&id) {
                registration.is_removed = true;
            }
        } else {
            self.clear(id);
        }
        true
    }

    /// <https://w3c.github.io/ServiceWorker/#try-activate>, and the
    /// <https://w3c.github.io/ServiceWorker/#activate> that follows.
    fn try_activate(&mut self, id: ServiceWorkerRegistrationId) {
        let Some(registration) = self.registrations.get(&id) else {
            return;
        };
        let Some(waiting) = registration.waiting else {
            return;
        };
        let state_of_active = registration
            .active
            .and_then(|active| self.workers.get(&active))
            .map(|worker| worker.state.clone());
        let skips_waiting = self
            .workers
            .get(&waiting)
            .is_some_and(|worker| worker.skips_waiting);
        match state_of_active {
            None => {},
            // Its turn comes when that one is done.
            Some(ServiceWorkerState::Activating) => return,
            Some(_) if !skips_waiting && self.is_in_use(id) => return,
            Some(_) => {},
        }

        let old = {
            let registration = self.registrations.get_mut(&id).expect("Just seen");
            registration.waiting = None;
            registration.active.replace(waiting)
        };
        self.set_state(waiting, ServiceWorkerState::Activating);
        self.tell_registration(id, false);
        if let Some(old) = old {
            self.discard(old);
        }
        self.tell_state(waiting);
        for client in self.clients.values() {
            if client.controller == Some(id) {
                self.tell_controller(client);
            }
        }
        self.tell_ready();
        self.send(
            waiting,
            ServiceWorkerScriptMsg::Event(ServiceWorkerEvent::Activate),
        );
    }

    fn activated(&mut self, id: ServiceWorkerId) {
        let Some(worker) = self.workers.get_mut(&id) else {
            return;
        };
        if !matches!(worker.state, ServiceWorkerState::Activating) {
            return;
        }
        worker.state = ServiceWorkerState::Activated;
        let registration = worker.registration;
        let requests = std::mem::take(&mut worker.waiting_requests);
        self.tell_registration(registration, false);
        self.tell_state(id);
        self.keep();
        for request in requests {
            self.ask_worker(id, request);
        }
        self.try_activate(registration);
    }

    // The jobs.

    /// <https://w3c.github.io/ServiceWorker/#schedule-job>
    fn schedule(&mut self, scope: ServoUrl, job: ScopeJob) {
        let queue = self.jobs.entry(scope.clone()).or_default();
        queue.push_back(job);
        if queue.len() == 1 {
            self.run_job(&scope);
        }
    }

    /// <https://w3c.github.io/ServiceWorker/#finish-job>
    fn finish_job(&mut self, scope: &ServoUrl) {
        let Some(queue) = self.jobs.get_mut(scope) else {
            return;
        };
        queue.pop_front();
        if queue.is_empty() {
            self.jobs.remove(scope);
        } else {
            self.run_job(scope);
        }
    }

    fn settle_job(&mut self, scope: &ServoUrl, result: JobResult) {
        if let Some(job) = self.jobs.get_mut(scope).and_then(|jobs| jobs.front_mut()) {
            job.settle(result);
        }
    }

    fn resolve_job(&mut self, scope: &ServoUrl) {
        let result = match self.scopes.get(scope).and_then(|id| self.info(*id)) {
            Some(info) => JobResult::ResolvePromise(JobResultValue::Register(info)),
            None => JobResult::RejectPromise(JobError::TypeError),
        };
        self.settle_job(scope, result);
    }

    /// The job comes to nothing, and so does a registration that has no worker.
    fn fail_job(&mut self, scope: &ServoUrl, error: JobError) {
        self.settle_job(scope, JobResult::RejectPromise(error));
        if let Some(id) = self.scopes.get(scope).copied() &&
            self.registrations
                .get(&id)
                .is_some_and(|registration| registration.newest().is_none())
        {
            self.clear(id);
        }
        self.finish_job(scope);
    }

    fn run_job(&mut self, scope: &ServoUrl) {
        let Some(job) = self.jobs.get(scope).and_then(|jobs| jobs.front()) else {
            return;
        };
        match job.job_type {
            JobType::Unregister => {
                let done = self.unregister(scope);
                self.settle_job(
                    scope,
                    JobResult::ResolvePromise(JobResultValue::Unregister(done)),
                );
                self.finish_job(scope);
            },
            // <https://w3c.github.io/ServiceWorker/#register-algorithm>
            JobType::Register => {
                let update_via_cache = job.update_via_cache;
                let script_url = job.script_url.clone();
                if let Some(id) = self.scopes.get(scope).copied() {
                    if self.has_this_script(id, script_url.as_ref(), update_via_cache) {
                        self.resolve_job(scope);
                        self.finish_job(scope);
                        return;
                    }
                    if let Some(registration) = self.registrations.get_mut(&id) {
                        registration.update_via_cache = update_via_cache;
                    }
                } else {
                    let id = ServiceWorkerRegistrationId::new();
                    self.registrations.insert(
                        id,
                        ServiceWorkerRegistration {
                            scope: scope.clone(),
                            update_via_cache,
                            installing: None,
                            waiting: None,
                            active: None,
                            last_update: None,
                            is_removed: false,
                        },
                    );
                    self.scopes.insert(scope.clone(), id);
                }
                self.fetch_scripts(scope);
            },
            JobType::Update => self.fetch_scripts(scope),
        }
    }

    fn has_this_script(
        &self,
        id: ServiceWorkerRegistrationId,
        script_url: Option<&ServoUrl>,
        update_via_cache: UpdateViaCache,
    ) -> bool {
        self.registrations.get(&id).is_some_and(|registration| {
            registration.update_via_cache == update_via_cache &&
                registration
                    .newest()
                    .and_then(|worker| self.workers.get(&worker))
                    .is_some_and(|worker| Some(&worker.script_url) == script_url)
        })
    }

    /// The first steps of <https://w3c.github.io/ServiceWorker/#update>, on a thread of their
    /// own: the network takes its time.
    fn fetch_scripts(&mut self, scope: &ServoUrl) {
        let newest = self
            .scopes
            .get(scope)
            .and_then(|id| self.registrations.get_mut(id))
            .map(|registration| {
                registration.last_update = Some(Instant::now());
                (registration.newest(), registration.update_via_cache)
            });
        let job = self.jobs.get(scope).and_then(|jobs| jobs.front());
        let (Some((newest, update_via_cache)), Some(job)) = (newest, job) else {
            self.fail_job(scope, JobError::TypeError);
            return;
        };
        let newest = newest.and_then(|id| self.workers.get(&id));
        let Some(script_url) = job
            .script_url
            .clone()
            .or_else(|| newest.map(|worker| worker.script_url.clone()))
        else {
            self.fail_job(scope, JobError::TypeError);
            return;
        };
        let referrer = job.referrer.clone().unwrap_or_else(|| script_url.clone());
        // Those of a script of another address are not this one's.
        let known = newest
            .filter(|worker| worker.script_url == script_url)
            .map(|worker| worker.scripts.lock().clone());
        let resource_threads = self.init.resource_threads.clone();
        let pipeline = self.init.pipeline_id;
        let sender = self.own_sender.clone();
        let scope_of_job = scope.clone();
        let started = thread::Builder::new()
            .name("SvcWorkerUpdate".to_owned())
            .spawn(move || {
                let scripts = fetch_scripts(
                    &resource_threads,
                    pipeline,
                    &script_url,
                    &scope_of_job,
                    referrer,
                    update_via_cache,
                    known.as_ref(),
                );
                let _ = sender.send(ToManager::Fetched {
                    scope: scope_of_job,
                    scripts,
                });
            });
        if started.is_err() {
            self.fail_job(scope, JobError::TypeError);
        }
    }

    fn fetched(&mut self, scope: ServoUrl, scripts: Result<Scripts, JobError>) {
        let scripts = match scripts {
            Ok(scripts) => scripts,
            Err(error) => return self.fail_job(&scope, error),
        };
        let Some(id) = self.scopes.get(&scope).copied() else {
            return self.fail_job(&scope, JobError::TypeError);
        };
        let newest = self.registrations[&id]
            .newest()
            .and_then(|worker| self.workers.get(&worker));
        let Some(job) = self.jobs.get_mut(&scope).and_then(|jobs| jobs.front_mut()) else {
            return;
        };
        let script_url = job
            .script_url
            .clone()
            .or_else(|| newest.map(|worker| worker.script_url.clone()));
        let Some(script_url) = script_url else {
            return self.fail_job(&scope, JobError::TypeError);
        };
        if newest.is_some_and(|worker| {
            worker.script_url == script_url && worker.scripts.lock().are_the_same(&scripts)
        }) {
            self.resolve_job(&scope);
            self.keep();
            self.finish_job(&scope);
            return;
        }
        // What the old one imported it imports by itself, from the network.
        let mut scripts = scripts;
        scripts.imported.clear();
        let worker = ServiceWorker::new(script_url, scripts, id);
        let worker_id = worker.id;
        job.worker = Some(worker_id);
        self.workers.insert(worker_id, worker);
        self.start(worker_id);
    }

    fn job_of_worker(&self, worker: ServiceWorkerId) -> Option<ServoUrl> {
        self.jobs
            .iter()
            .find(|(_, jobs)| jobs.front().is_some_and(|job| job.worker == Some(worker)))
            .map(|(scope, _)| scope.clone())
    }

    /// The first steps of <https://w3c.github.io/ServiceWorker/#install>.
    fn ran(&mut self, id: ServiceWorkerId, ok: bool, handles_fetch: bool) {
        let Some(worker) = self.workers.get_mut(&id) else {
            return;
        };
        if !matches!(worker.state, ServiceWorkerState::Parsed) {
            return;
        }
        worker.handles_fetch = handles_fetch;
        let registration_id = worker.registration;
        let Some(scope) = self.job_of_worker(id) else {
            return;
        };
        let registration = self
            .registrations
            .get_mut(&registration_id)
            .filter(|registration| !registration.is_removed);
        let Some(registration) = registration.filter(|_| ok) else {
            self.discard(id);
            return self.fail_job(&scope, JobError::TypeError);
        };
        registration.installing = Some(id);
        self.set_state(id, ServiceWorkerState::Installing);
        self.resolve_job(&scope);
        self.tell_registration(registration_id, true);
        self.send(
            id,
            ServiceWorkerScriptMsg::Event(ServiceWorkerEvent::Install),
        );
    }

    /// The rest of <https://w3c.github.io/ServiceWorker/#install>.
    fn installed(&mut self, id: ServiceWorkerId, ok: bool) {
        let Some(worker) = self.workers.get(&id) else {
            return;
        };
        let registration_id = worker.registration;
        let scope = self.job_of_worker(id);
        let Some(registration) = self
            .registrations
            .get_mut(&registration_id)
            .filter(|registration| registration.installing == Some(id))
        else {
            if let Some(scope) = scope {
                self.finish_job(&scope);
            }
            return;
        };
        registration.installing = None;
        if !ok {
            self.tell_registration(registration_id, false);
            self.discard(id);
            if let Some(scope) = scope {
                self.fail_job(&scope, JobError::TypeError);
            }
            return;
        }
        let old = registration.waiting.replace(id);
        worker.scripts.lock().is_complete = true;
        self.set_state(id, ServiceWorkerState::Installed);
        self.tell_registration(registration_id, false);
        if let Some(old) = old {
            self.discard(old);
        }
        self.tell_state(id);
        self.keep();
        self.try_activate(registration_id);
        if let Some(scope) = scope {
            self.finish_job(&scope);
        }
    }

    // The messages.

    fn handle_message_from_worker(&mut self, message: ToManager) {
        match message {
            ToManager::Ran {
                worker,
                ok,
                handles_fetch,
            } => self.ran(worker, ok, handles_fetch),
            ToManager::EventDone { worker, event, ok } => {
                if let Some(running) = self
                    .workers
                    .get_mut(&worker)
                    .and_then(|worker| worker.running.as_mut())
                {
                    running.busy = running.busy.saturating_sub(1);
                    running.last_used = Instant::now();
                }
                match event {
                    ServiceWorkerEvent::Install => self.installed(worker, ok),
                    ServiceWorkerEvent::Activate => self.activated(worker),
                    ServiceWorkerEvent::Other => {},
                }
                self.remove_if_done(worker);
            },
            ToManager::SkipWaiting(id) => {
                if let Some(worker) = self.workers.get_mut(&id) {
                    worker.skips_waiting = true;
                    let registration = worker.registration;
                    self.try_activate(registration);
                }
            },
            ToManager::Claim(id, sender) => {
                let _ = sender.send(self.claim(id));
            },
            ToManager::Clients(id, sender) => {
                let registration = self.workers.get(&id).map(|worker| worker.registration);
                let clients = self
                    .clients
                    .values()
                    .filter(|client| !client.is_away)
                    .map(|client| ClientInfo {
                        id: client.id,
                        url: client.url.clone(),
                        is_top_level: client.is_top_level,
                        is_controlled: registration.is_some() &&
                            client.controller == registration,
                    })
                    .collect();
                let _ = sender.send(clients);
            },
            ToManager::MessageToClient {
                worker,
                client,
                data,
            } => {
                let Some(worker) = self.workers.get(&worker) else {
                    return;
                };
                let Some(registration) = self.registrations.get(&worker.registration) else {
                    return;
                };
                let message = ServiceWorkerAlgorithmResult::MessageFromWorker {
                    message: data,
                    source: worker.info(),
                    scope_url: registration.scope.clone(),
                    origin: self.origin.clone(),
                };
                if let Some(client) = self.clients.values_mut().find(|c| c.id == client) {
                    match &client.page {
                        Some(page) => {
                            let _ = page.send(message);
                        },
                        None => client.missed.push(message),
                    }
                }
            },
            ToManager::Fetched { scope, scripts } => self.fetched(scope, scripts),
            ToManager::Forget => {
                for client in self.clients.values_mut() {
                    client.controller = None;
                }
                let ids: Vec<_> = self.registrations.keys().copied().collect();
                for id in ids {
                    self.clear(id);
                }
                self.keep();
                for client in self.clients.values() {
                    self.tell_controller(client);
                }
            },
        }
    }

    /// <https://w3c.github.io/ServiceWorker/#clients-claim>
    fn claim(&mut self, id: ServiceWorkerId) -> bool {
        let Some(registration) = self.workers.get(&id).map(|worker| worker.registration) else {
            return false;
        };
        if self
            .registrations
            .get(&registration)
            .is_none_or(|registration| registration.active != Some(id))
        {
            return false;
        }
        let claimed: Vec<_> = self
            .clients
            .iter()
            .filter(|(_, client)| {
                client.controller != Some(registration) &&
                    self.matching(&client.url) == Some(registration)
            })
            .map(|(pipeline, _)| *pipeline)
            .collect();
        for pipeline in claimed {
            let old = self
                .clients
                .get_mut(&pipeline)
                .and_then(|client| client.controller.replace(registration));
            self.tell_controller(&self.clients[&pipeline]);
            if let Some(old) = old {
                self.left_by_a_client(old);
            }
        }
        true
    }

    fn left_by_a_client(&mut self, id: ServiceWorkerRegistrationId) {
        if self.is_in_use(id) {
            return;
        }
        if self
            .registrations
            .get(&id)
            .is_some_and(|registration| registration.is_removed)
        {
            self.clear(id);
        } else {
            self.try_activate(id);
        }
    }

    fn handle_message_from_constellation(&mut self, message: ServiceWorkerMsg) -> bool {
        match message {
            ServiceWorkerMsg::ForwardDOMMessage(message, worker) => {
                self.forward_dom_message(worker, message);
            },
            ServiceWorkerMsg::HandleAlgorithm(algorithm) => self.handle_algorithm(algorithm),
            ServiceWorkerMsg::ClientGone(pipeline) => {
                if let Some(id) = self
                    .clients
                    .remove(&pipeline)
                    .and_then(|client| client.controller)
                {
                    self.left_by_a_client(id);
                }
            },
            ServiceWorkerMsg::ClientIsOpen(pipeline, is_open) => {
                let Some(client) = self.clients.get_mut(&pipeline) else {
                    return true;
                };
                let was_away = std::mem::replace(&mut client.is_away, !is_open);
                let Some(id) = client.controller else {
                    return true;
                };
                if !is_open && !was_away {
                    self.left_by_a_client(id);
                } else if is_open && was_away && !self.registrations.contains_key(&id) {
                    client.controller = None;
                    self.tell_controller(&self.clients[&pipeline]);
                }
            },
            ServiceWorkerMsg::SetNetworkOnlineState(online) => {
                self.init.online = online;
                for running in self.workers.values().filter_map(|w| w.running.as_ref()) {
                    let _ = running
                        .sender
                        .send(ServiceWorkerScriptMsg::SetNetworkOnlineState(online));
                }
            },
            ServiceWorkerMsg::Exit => return false,
        }
        true
    }

    fn forward_dom_message(&mut self, id: ServiceWorkerId, message: DOMMessage) {
        let Some(registration) = self.workers.get(&id).map(|worker| worker.registration) else {
            return;
        };
        let source = self.clients.get(&message.pipeline_id).map(|client| ClientInfo {
            id: client.id,
            url: client.url.clone(),
            is_top_level: client.is_top_level,
            is_controlled: client.controller == Some(registration),
        });
        self.send(
            id,
            ServiceWorkerScriptMsg::Message(Box::new((message, source))),
        );
    }

    fn handle_algorithm(&mut self, algorithm: ServiceWorkerAlgorithm) {
        match algorithm {
            ServiceWorkerAlgorithm::StartRegister(job) => self.start_register(job),
            ServiceWorkerAlgorithm::Unregister(job) | ServiceWorkerAlgorithm::Update(job) => {
                self.schedule(
                    job.scope_url,
                    ScopeJob {
                        job_type: job.job_type,
                        client: Some(job.client),
                        ..ScopeJob::update()
                    },
                );
            },
            ServiceWorkerAlgorithm::MatchServiceWorkerRegistration {
                client_url,
                result_handler,
                ..
            } => {
                let info = self.matching(&client_url).and_then(|id| self.info(id));
                let _ = result_handler.send(
                    ServiceWorkerAlgorithmResult::MatchServiceWorkerRegistration(info),
                );
            },
            ServiceWorkerAlgorithm::GetRegistrations { result_handler, .. } => {
                let all = self
                    .scopes
                    .values()
                    .filter_map(|id| self.info(*id))
                    .collect();
                let _ = result_handler.send(ServiceWorkerAlgorithmResult::Registrations(all));
            },
            ServiceWorkerAlgorithm::Attach {
                client,
                client_url,
                is_top_level,
                result_handler,
                controller,
                ..
            } => {
                let client = self
                    .clients
                    .entry(client)
                    .or_insert_with(|| Client::new(client_url, is_top_level));
                for message in client.missed.drain(..) {
                    let _ = result_handler.send(message);
                }
                client.page = Some(result_handler);
                let id = client.controller;
                let _ = controller.send(id.and_then(|id| self.info(id)));
            },
            ServiceWorkerAlgorithm::Ready { client, .. } => {
                if let Some(client) = self.clients.get_mut(&client) {
                    client.waits_for_ready = true;
                    self.tell_ready();
                }
            },
        }
    }

    /// <https://w3c.github.io/ServiceWorker/#register-algorithm>
    fn start_register(&mut self, job: Job) {
        // Step 1 to 3.
        if !job.script_url.origin().is_potentially_trustworthy() ||
            job.script_url.origin() != self.origin ||
            job.scope_url.origin() != self.origin
        {
            let _ = job
                .client
                .send(ServiceWorkerAlgorithmResult::Job(JobResult::RejectPromise(
                    JobError::SecurityError,
                )));
            return;
        }
        // One that is there already does not wait for the others' turn.
        if let Some(id) = self.scopes.get(&job.scope_url).copied() &&
            self.has_this_script(id, Some(&job.script_url), job.update_via_cache) &&
            let Some(info) = self.info(id)
        {
            let _ = job
                .client
                .send(ServiceWorkerAlgorithmResult::Job(
                    JobResult::ResolvePromise(JobResultValue::Register(info)),
                ));
            return;
        }
        self.schedule(
            job.scope_url,
            ScopeJob {
                job_type: JobType::Register,
                script_url: Some(job.script_url),
                update_via_cache: job.update_via_cache,
                referrer: Some(job.referrer),
                client: Some(job.client),
                worker: None,
            },
        );
    }

    /// <https://w3c.github.io/ServiceWorker/#handle-fetch>
    fn handle_request(&mut self, mediator: CustomResponseMediator) {
        let registration = if mediator.is_navigation {
            let url = mediator.request.url.url();
            let registration = self.matching(&url).filter(|id| {
                self.registrations
                    .get(id)
                    .is_some_and(|registration| registration.active.is_some())
            });
            let is_top_level =
                mediator.request.destination == net_traits::request::Destination::Document;
            let mut client = Client::new(url, is_top_level);
            client.controller = registration;
            self.clients.insert(mediator.client, client);
            registration
        } else {
            self.clients
                .get(&mediator.client)
                .and_then(|client| client.controller)
        };
        let worker = registration
            .and_then(|id| self.registrations.get(&id))
            .and_then(|registration| registration.active)
            .and_then(|id| self.workers.get_mut(&id));
        match worker {
            Some(worker) if worker.handles_fetch => {
                if mediator.only_whether {
                    let _ = mediator.response_chan.send(CustomResponse::WouldHandle);
                } else if matches!(worker.state, ServiceWorkerState::Activating) {
                    worker.waiting_requests.push(mediator);
                } else {
                    let id = worker.id;
                    self.ask_worker(id, mediator);
                }
            },
            _ => {
                let _ = mediator.response_chan.send(CustomResponse::NotHandled);
            },
        }
        if let Some(registration) = registration.and_then(|id| self.registrations.get(&id)) &&
            !registration.is_removed &&
            registration
                .last_update
                .is_none_or(|last| last.elapsed() > BETWEEN_UPDATES)
        {
            // <https://w3c.github.io/ServiceWorker/#soft-update>
            let scope = registration.scope.clone();
            if !self.jobs.contains_key(&scope) {
                self.schedule(scope, ScopeJob::update());
            }
        }
    }

    fn ask_worker(&mut self, id: ServiceWorkerId, mediator: CustomResponseMediator) {
        let client = self.clients.get(&mediator.client).map(|client| client.id);
        self.send(
            id,
            ServiceWorkerScriptMsg::Request(Box::new((mediator, client))),
        );
    }
}

impl ServiceWorkerManagerFactory for ServiceWorkerManager {
    fn create(sw_senders: SWManagerSenders, origin: ImmutableOrigin) {
        let (resource_chan, resource_port) = generic_channel::channel().unwrap();
        let SWManagerSenders {
            init,
            receiver,
            system_font_service_sender,
            paint_api,
        } = sw_senders;

        let from_constellation = receiver.route_preserving_errors();
        let from_network = resource_port.route_preserving_errors();
        let _ = init
            .resource_threads
            .core_thread
            .send(CoreResourceMsg::NetworkMediator(
                resource_chan,
                origin.clone(),
            ));

        let (own_sender, from_workers) = unbounded();
        MANAGERS.lock().push(own_sender.clone());
        let started = thread::Builder::new()
            .name("SvcWorkerManager".to_owned())
            .spawn(move || {
                ServiceWorkerManager {
                    origin,
                    registrations: Default::default(),
                    scopes: Default::default(),
                    workers: Default::default(),
                    clients: Default::default(),
                    jobs: Default::default(),
                    own_sender,
                    init,
                    system_fonts: system_font_service_sender,
                    paint_api,
                    font_context: OnceCell::new(),
                }
                .run(from_constellation, from_network, from_workers)
            });
        if started.is_err() {
            warn!("ServiceWorkerManager thread spawning failed");
        }
    }

    fn kept_origins() -> Vec<ImmutableOrigin> {
        if !pref!(dom_serviceworker_enabled) {
            return vec![];
        }
        let Some(files) = folder("service_workers").and_then(|folder| std::fs::read_dir(folder).ok())
        else {
            return vec![];
        };
        files
            .filter_map(|file| {
                let name = file.ok()?.file_name();
                // (One with a dot was being written.)
                let name = name.to_str().filter(|name| !name.contains('.'))?;
                let origin = percent_decode_str(name).decode_utf8().ok()?;
                let origin = ServoUrl::parse(&origin).ok()?.origin();
                origin.is_tuple().then_some(origin)
            })
            .collect()
    }
}

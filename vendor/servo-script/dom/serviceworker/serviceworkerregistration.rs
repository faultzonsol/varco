/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::cell::Cell;

use dom_struct::dom_struct;
use js::context::JSContext;
use script_bindings::cell::DomRefCell;
use script_bindings::reflector::reflect_dom_object;
use servo_constellation_traits::{
    Job, JobType, ServiceWorkerAlgorithm, ServiceWorkerInfo, ServiceWorkerRegistrationInfo,
    UpdateViaCache,
};
use servo_url::ServoUrl;

use super::serviceworkercontainer::ask;
use crate::dom::RootedPromise;
use crate::dom::bindings::codegen::Bindings::ServiceWorkerRegistrationBinding::{
    ServiceWorkerRegistrationMethods, ServiceWorkerUpdateViaCache,
};
use crate::dom::bindings::error::Error;
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::reflector::DomGlobal;
use crate::dom::bindings::root::{DomRoot, MutNullableDom};
use crate::dom::bindings::str::{ByteString, USVString};
use crate::dom::cookiestoremanager::CookieStoreManager;
use crate::dom::eventtarget::EventTarget;
use crate::dom::globalscope::GlobalScope;
use crate::dom::navigationpreloadmanager::NavigationPreloadManager;
use crate::dom::promise::Promise;
use crate::dom::serviceworker::ServiceWorker;
use crate::dom::serviceworkerglobalscope::ServiceWorkerGlobalScope;

#[dom_struct]
pub(crate) struct ServiceWorkerRegistration {
    eventtarget: EventTarget,
    active: MutNullableDom<ServiceWorker>,
    installing: MutNullableDom<ServiceWorker>,
    waiting: MutNullableDom<ServiceWorker>,
    navigation_preload: MutNullableDom<NavigationPreloadManager>,
    // Each ServiceWorkerRegistration has an associated CookieStoreManager object.
    // https://cookiestore.spec.whatwg.org/#dom-serviceworkerregistration-cookies
    cookie_manager: MutNullableDom<CookieStoreManager>,
    #[no_trace]
    scope: ServoUrl,
    /// <https://w3c.github.io/ServiceWorker/#service-worker-registration-navigation-preload-enabled>
    navigation_preload_enabled: Cell<bool>,
    /// <https://w3c.github.io/ServiceWorker/#service-worker-registration-navigation-preload-header-value>
    navigation_preload_header_value: DomRefCell<ByteString>,
    update_via_cache: Cell<ServiceWorkerUpdateViaCache>,
}

impl ServiceWorkerRegistration {
    fn new_inherited(
        scope: ServoUrl,
    ) -> ServiceWorkerRegistration {
        ServiceWorkerRegistration {
            eventtarget: EventTarget::new_inherited(),
            active: MutNullableDom::new(None),
            installing: MutNullableDom::new(None),
            waiting: MutNullableDom::new(None),
            navigation_preload: MutNullableDom::new(None),
            cookie_manager: MutNullableDom::new(None),
            scope,
            // https://w3c.github.io/ServiceWorker/#service-worker-registration-navigation-preload-enabled
            // A service worker registration has an associated navigation preload enabled,
            // which is a boolean. It is initially set to false.
            navigation_preload_enabled: Cell::new(false),
            // https://w3c.github.io/ServiceWorker/#service-worker-registration-navigation-preload-header-value
            // A service worker registration has an associated navigation preload header value,
            // which is a byte sequence. It is initially set to `true`.
            navigation_preload_header_value: DomRefCell::new(ByteString::new(b"true".to_vec())),
            update_via_cache: Cell::new(ServiceWorkerUpdateViaCache::Imports),
        }
    }

    pub(crate) fn new(
        cx: &mut JSContext,
        global: &GlobalScope,
        scope: ServoUrl,
    ) -> DomRoot<ServiceWorkerRegistration> {
        reflect_dom_object(
            cx,
            Box::new(ServiceWorkerRegistration::new_inherited(scope)),
            global,
        )
    }

    /// <https://cookiestore.spec.whatwg.org/#subscribe>
    pub(crate) fn scope_url(&self) -> &ServoUrl {
        // Let url be registration's scope URL.
        &self.scope
    }

    /// Does this registration have an active worker?
    pub(crate) fn is_active(&self) -> bool {
        self.active.get().is_some()
    }

    /// <https://w3c.github.io/ServiceWorker/#update-registration-state>
    pub(crate) fn update_from(&self, cx: &mut JSContext, info: &ServiceWorkerRegistrationInfo) {
        let global = self.global();
        let mut set = |slot: &MutNullableDom<ServiceWorker>, worker: &Option<ServiceWorkerInfo>| {
            let worker = worker
                .as_ref()
                .map(|worker| global.get_serviceworker(cx, worker, &info.scope_url));
            slot.set(worker.as_deref());
        };
        set(&self.installing, &info.installing_worker);
        set(&self.waiting, &info.waiting_worker);
        set(&self.active, &info.active_worker);
        self.update_via_cache.set(match info.update_via_cache {
            UpdateViaCache::Imports => ServiceWorkerUpdateViaCache::Imports,
            UpdateViaCache::All => ServiceWorkerUpdateViaCache::All,
            UpdateViaCache::None => ServiceWorkerUpdateViaCache::None,
        });
    }

    fn ask(
        &self,
        cx: &mut JSContext,
        promise: &RootedPromise,
        job_type: JobType,
        script_url: ServoUrl,
    ) {
        let global = self.global();
        let referrer = global.creation_url();
        let scope = self.scope.clone();
        ask(cx, &global, promise, |storage_key, result_handler| {
            let is_update = job_type == JobType::Update;
            let job = Job::create_job(
                job_type,
                scope,
                script_url,
                result_handler,
                referrer,
                Default::default(),
                storage_key,
            );
            if is_update {
                ServiceWorkerAlgorithm::Update(job)
            } else {
                ServiceWorkerAlgorithm::Unregister(job)
            }
        });
    }

    pub(crate) fn get_navigation_preload_header_value(&self) -> ByteString {
        self.navigation_preload_header_value.borrow().clone()
    }

    pub(crate) fn set_navigation_preload_header_value(&self, value: ByteString) {
        let mut header_value = self.navigation_preload_header_value.borrow_mut();
        *header_value = value;
    }

    pub(crate) fn get_navigation_preload_enabled(&self) -> bool {
        self.navigation_preload_enabled.get()
    }

    pub(crate) fn set_navigation_preload_enabled(&self, flag: bool) {
        self.navigation_preload_enabled.set(flag)
    }

    /// <https://w3c.github.io/ServiceWorker/#get-newest-worker-algorithm>
    pub(crate) fn get_newest_worker(&self) -> Option<DomRoot<ServiceWorker>> {
        self.installing
            .get()
            .or_else(|| self.waiting.get())
            .or_else(|| self.active.get())
    }
}

pub(crate) fn longest_prefix_match(stored_scope: &ServoUrl, potential_match: &ServoUrl) -> bool {
    if stored_scope.origin() != potential_match.origin() {
        return false;
    }
    let scope_chars = stored_scope.path().chars();
    let matching_chars = potential_match.path().chars();
    if scope_chars.count() > matching_chars.count() {
        return false;
    }

    stored_scope
        .path()
        .chars()
        .zip(potential_match.path().chars())
        .all(|(scope, matched)| scope == matched)
}

impl ServiceWorkerRegistrationMethods<crate::DomTypeHolder> for ServiceWorkerRegistration {
    /// <https://w3c.github.io/ServiceWorker/#service-worker-registration-installing-attribute>
    fn GetInstalling(&self) -> Option<DomRoot<ServiceWorker>> {
        self.installing.get()
    }

    /// <https://w3c.github.io/ServiceWorker/#dom-serviceworkerregistration-update>
    fn Update(&self, cx: &mut JSContext) -> RootedPromise {
        let global = self.global();
        let promise = Promise::new(cx, &global);
        // Step 2 to 4.
        let installs_itself = global
            .downcast::<ServiceWorkerGlobalScope>()
            .is_some_and(|worker| worker.is_installing());
        let newest = self.get_newest_worker().filter(|_| !installs_itself);
        let Some(newest) = newest else {
            promise.reject_error(cx, Error::InvalidState(None));
            return promise;
        };
        self.ask(cx, &promise, JobType::Update, newest.get_script_url());
        promise
    }

    /// <https://w3c.github.io/ServiceWorker/#dom-serviceworkerregistration-unregister>
    fn Unregister(&self, cx: &mut JSContext) -> RootedPromise {
        let promise = Promise::new(cx, &self.global());
        self.ask(cx, &promise, JobType::Unregister, self.scope.clone());
        promise
    }

    /// <https://w3c.github.io/ServiceWorker/#service-worker-registration-active-attribute>
    fn GetActive(&self) -> Option<DomRoot<ServiceWorker>> {
        self.active.get()
    }

    /// <https://w3c.github.io/ServiceWorker/#service-worker-registration-waiting-attribute>
    fn GetWaiting(&self) -> Option<DomRoot<ServiceWorker>> {
        self.waiting.get()
    }

    // https://w3c.github.io/ServiceWorker/#dom-serviceworkerregistration-onupdatefound
    event_handler!(updatefound, GetOnupdatefound, SetOnupdatefound);

    /// <https://w3c.github.io/ServiceWorker/#service-worker-registration-scope-attribute>
    fn Scope(&self) -> USVString {
        USVString(self.scope.as_str().to_owned())
    }

    /// <https://w3c.github.io/ServiceWorker/#service-worker-registration-updateviacache>
    fn UpdateViaCache(&self) -> ServiceWorkerUpdateViaCache {
        self.update_via_cache.get()
    }

    /// <https://w3c.github.io/ServiceWorker/#service-worker-registration-navigationpreload>
    fn NavigationPreload(&self, cx: &mut JSContext) -> DomRoot<NavigationPreloadManager> {
        self.navigation_preload
            .or_init(|| NavigationPreloadManager::new(cx, &self.global(), self))
    }

    /// <https://cookiestore.spec.whatwg.org/#dom-serviceworkerregistration-cookies>
    fn Cookies(&self, cx: &mut JSContext) -> DomRoot<CookieStoreManager> {
        // The cookies getter steps are to return this's associated
        // CookieStoreManager object.
        self.cookie_manager
            .or_init(|| CookieStoreManager::new(cx, &self.global(), self))
    }
}

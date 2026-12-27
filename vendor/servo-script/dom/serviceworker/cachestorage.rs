/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use dom_struct::dom_struct;
use js::context::JSContext;
use script_bindings::reflector::{Reflector, reflect_dom_object};
use script_traits::kept::AskCaches;

use crate::dom::bindings::codegen::Bindings::CacheStorageBinding::{
    CacheStorageMethods, MultiCacheQueryOptions,
};
use crate::dom::bindings::codegen::Bindings::RequestBinding::RequestInfo;
use crate::dom::bindings::reflector::DomGlobal;
use crate::dom::bindings::root::DomRoot;
use crate::dom::bindings::str::DOMString;
use crate::dom::globalscope::GlobalScope;
use crate::dom::promise::RootedPromise;
use crate::dom::serviceworker::cache::{
    Cache, ask_caches, query_of, request_from_info, response_of, settled,
};

/// <https://w3c.github.io/ServiceWorker/#cachestorage>
///
/// local patch: see `cache.rs`.
#[dom_struct]
pub(crate) struct CacheStorage {
    reflector_: Reflector,
}

impl CacheStorage {
    pub(crate) fn new(cx: &mut JSContext, global: &GlobalScope) -> DomRoot<CacheStorage> {
        reflect_dom_object(
            cx,
            Box::new(CacheStorage {
                reflector_: Reflector::new(),
            }),
            global,
        )
    }
}

impl CacheStorageMethods<crate::DomTypeHolder> for CacheStorage {
    /// <https://w3c.github.io/ServiceWorker/#dom-cachestorage-match>
    fn Match(
        &self,
        cx: &mut JSContext,
        request: RequestInfo,
        options: &MultiCacheQueryOptions,
    ) -> RootedPromise {
        let global = self.global();
        let only = options.cacheName.as_ref().map(|name| name.to_string());
        let item = request_from_info(cx, &global, request).and_then(|request| {
            let query = query_of(cx, &request, &options.parent);
            ask_caches(&global, |to| AskCaches::Find(only, query, to))
        });
        match item {
            Ok(Some(item)) => {
                let response = response_of(cx, &global, item);
                settled(cx, &global, Ok(response))
            },
            other => settled(cx, &global, other.map(|_| ())),
        }
    }

    /// <https://w3c.github.io/ServiceWorker/#dom-cachestorage-has>
    fn Has(&self, cx: &mut JSContext, cache_name: DOMString) -> RootedPromise {
        let global = self.global();
        let cache_name = cache_name.to_string();
        let has = ask_caches(&global, AskCaches::Names).map(|names| names.contains(&cache_name));
        settled(cx, &global, has)
    }

    /// <https://w3c.github.io/ServiceWorker/#dom-cachestorage-open>
    fn Open(&self, cx: &mut JSContext, cache_name: DOMString) -> RootedPromise {
        let global = self.global();
        let number = ask_caches(&global, |to| AskCaches::Open(cache_name.to_string(), to));
        let cache = number.map(|number| Cache::new(cx, &global, number));
        settled(cx, &global, cache)
    }

    /// <https://w3c.github.io/ServiceWorker/#dom-cachestorage-delete>
    fn Delete(&self, cx: &mut JSContext, cache_name: DOMString) -> RootedPromise {
        let global = self.global();
        let deleted = ask_caches(&global, |to| AskCaches::Delete(cache_name.to_string(), to));
        settled(cx, &global, deleted)
    }

    /// <https://w3c.github.io/ServiceWorker/#dom-cachestorage-keys>
    fn Keys(&self, cx: &mut JSContext) -> RootedPromise {
        let global = self.global();
        let names = ask_caches(&global, AskCaches::Names)
            .map(|names| names.into_iter().map(DOMString::from).collect::<Vec<_>>());
        settled(cx, &global, names)
    }
}

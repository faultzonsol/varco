/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::sync::Arc;

use dom_struct::dom_struct;
use js::context::JSContext;
use script_bindings::reflector::{Reflector, reflect_dom_object};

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
    Cache, CachedItems, Query, keeper, new_cache, request_from_info, settled, with_caches,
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
            let query = Query::new(cx, &request, &options.parent);
            with_caches(&global, |caches| {
                caches
                    .iter()
                    .filter(|(name, _)| only.as_ref().is_none_or(|only| only == name))
                    .find_map(|(_, items)| items.lock().items.iter().find(|item| query.matches(item)).cloned())
            })
        });
        match item {
            Ok(Some(item)) => {
                let response = item.response(cx, &global);
                settled(cx, &global, Ok(response))
            },
            other => settled(cx, &global, other.map(|_| ())),
        }
    }

    /// <https://w3c.github.io/ServiceWorker/#dom-cachestorage-has>
    fn Has(&self, cx: &mut JSContext, cache_name: DOMString) -> RootedPromise {
        let global = self.global();
        let cache_name = cache_name.to_string();
        let has = with_caches(&global, |caches| {
            caches.iter().any(|(name, _)| *name == cache_name)
        });
        settled(cx, &global, has)
    }

    /// <https://w3c.github.io/ServiceWorker/#dom-cachestorage-open>
    fn Open(&self, cx: &mut JSContext, cache_name: DOMString) -> RootedPromise {
        let global = self.global();
        let name = cache_name.to_string();
        let keeper = keeper(&global);
        let items = with_caches(&global, |caches| {
            if let Some((_, items)) = caches.iter().find(|(known, _)| *known == name) {
                return items.clone();
            }
            let items = new_cache(&keeper, &name);
            caches.push((name, items.clone()));
            items
        });
        let cache = items.map(|items| Cache::new(cx, &global, items));
        settled(cx, &global, cache)
    }

    /// <https://w3c.github.io/ServiceWorker/#dom-cachestorage-delete>
    fn Delete(&self, cx: &mut JSContext, cache_name: DOMString) -> RootedPromise {
        let global = self.global();
        let cache_name = cache_name.to_string();
        let deleted = with_caches(&global, |caches| {
            let index = caches.iter().position(|(name, _)| *name == cache_name);
            if let Some(index) = index {
                let (_, items) = caches.remove(index);
                let is_open = Arc::strong_count(&items) > 1;
                items.lock().leave_the_disk(is_open);
            }
            index.is_some()
        });
        settled(cx, &global, deleted)
    }

    /// <https://w3c.github.io/ServiceWorker/#dom-cachestorage-keys>
    fn Keys(&self, cx: &mut JSContext) -> RootedPromise {
        let global = self.global();
        let names = with_caches(&global, |caches| {
            caches
                .iter()
                .map(|(name, _)| DOMString::from(name.clone()))
                .collect::<Vec<_>>()
        });
        settled(cx, &global, names)
    }
}

/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: the whole Cache API. Upstream's knows the names of the caches and
//! nothing of what is in them, so a page (Telegram's) that keeps its files there stops.
//! What pages store is in the browser's folder, one file for each response. Of private pages,
//! and of a browser without a folder, it stays in this process until it ends.

use std::cell::RefCell;
use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, LazyLock};

use bytes::Bytes;
use dom_struct::dom_struct;
use http::Method;
use http::header::{HeaderMap, VARY};
use js::context::JSContext;
use js::conversions::ToJSValConvertible;
use js::realm::CurrentRealm;
use js::rust::HandleValue;
use net_traits::response::ResponseType as NetResponseType;
use net_traits::{CustomResponse, CustomResponseHead};
use parking_lot::Mutex;
use rustc_hash::FxHashMap;
use script_bindings::reflector::{Reflector, reflect_dom_object};
use serde::{Deserialize, Serialize};
use servo_url::{ImmutableOrigin, ServoUrl};
use url::Position;
use uuid::Uuid;

use super::fetchevent::head_of;
use super::serviceworker_manager::{folder, name_of};
use crate::dom::bindings::codegen::Bindings::CacheBinding::{CacheMethods, CacheQueryOptions};
use crate::dom::bindings::codegen::Bindings::RequestBinding::{RequestInfo, RequestInit, RequestMethods};
use crate::dom::bindings::codegen::Bindings::ResponseBinding::{ResponseMethods, ResponseType};
use crate::dom::bindings::conversions::root_from_handlevalue;
use crate::dom::bindings::error::{Error, Fallible};
use crate::dom::bindings::refcounted::TrustedPromise;
use crate::dom::bindings::reflector::DomGlobal;
use crate::dom::bindings::root::{Dom, DomRoot};
use crate::dom::fetch::internal_response::InternalResponse;
use crate::dom::fetch::request::Request;
use crate::dom::fetch::response::Response;
use crate::dom::globalscope::GlobalScope;
use crate::dom::headers::Guard;
use crate::dom::promise::{Promise, RootedPromise, TracedPromise, wait_for_all_promise};
use crate::dom::promisenativehandler::{Callback, PromiseNativeHandler};
use crate::fetch::body::BodyMixin;
use crate::fetch::fetch::Fetch;
use crate::realms::enter_auto_realm;

/// How much an origin can keep.
const QUOTA_IN_BYTES: usize = 256 * 1024 * 1024;

#[derive(Clone)]
enum Body {
    Here(Bytes),
    /// In the file of the item, after its description.
    OnDisk(usize),
}

/// An item of a <https://w3c.github.io/ServiceWorker/#dfn-request-response-list>
#[derive(Clone)]
pub(super) struct CachedItem {
    /// Of a GET request, and without its fragment.
    url: ServoUrl,
    request_headers: HeaderMap,
    /// All of it, even when the page may not see it.
    head: CustomResponseHead,
    body: Option<Body>,
    file: Option<PathBuf>,
}

/// The description of an item, as it is on the disk: one line, before the body.
#[derive(Deserialize, Serialize)]
struct KeptItem {
    url: ServoUrl,
    #[serde(
        deserialize_with = "::hyper_serde::deserialize",
        serialize_with = "::hyper_serde::serialize"
    )]
    request_headers: HeaderMap,
    head: CustomResponseHead,
    has_body: bool,
}

/// A cache, with the folder it is in.
#[derive(Default)]
pub(super) struct CacheContents {
    pub(super) items: Vec<CachedItem>,
    folder: Option<PathBuf>,
}

pub(super) type CachedItems = Arc<Mutex<CacheContents>>;

/// <https://w3c.github.io/ServiceWorker/#dfn-name-to-cache-map>
type NameToCacheMap = Vec<(String, CachedItems)>;

impl CachedItem {
    fn size(&self) -> usize {
        match &self.body {
            Some(Body::Here(body)) => body.len(),
            Some(Body::OnDisk(size)) => *size,
            None => 0,
        }
    }

    /// Nothing when the file is gone.
    fn read(&self) -> Option<Bytes> {
        match self.body.as_ref()? {
            Body::Here(body) => Some(body.clone()),
            Body::OnDisk(size) => {
                let mut bytes = Bytes::from(std::fs::read(self.file.as_ref()?).ok()?);
                let start = bytes.len().checked_sub(*size)?;
                Some(bytes.split_off(start))
            },
        }
    }

    /// Puts the item in the folder of its cache. It stays here if that fails.
    fn write(&mut self, folder: &Path) {
        let kept = KeptItem {
            url: self.url.clone(),
            request_headers: self.request_headers.clone(),
            head: self.head.clone(),
            has_body: self.body.is_some(),
        };
        let file = folder.join(new_name());
        let half = file.with_extension("new");
        let written = File::create(&half).and_then(|mut writer| {
            writer.write_all(&serde_json::to_vec(&kept)?)?;
            writer.write_all(b"\n")?;
            if let Some(Body::Here(body)) = &self.body {
                writer.write_all(body)?;
            }
            drop(writer);
            std::fs::rename(&half, &file)
        });
        if let Err(error) = written {
            warn!("A response was not saved: {error}");
            let _ = std::fs::remove_file(half);
            return;
        }
        self.body = self.body.as_ref().map(|_| Body::OnDisk(self.size()));
        self.file = Some(file);
    }

    fn from_file(file: PathBuf) -> Option<Self> {
        let mut reader = BufReader::new(File::open(&file).ok()?);
        let whole = reader.get_ref().metadata().ok()?.len() as usize;
        let mut line = vec![];
        reader.read_until(b'\n', &mut line).ok()?;
        let kept: KeptItem = serde_json::from_slice(&line).ok()?;
        Some(CachedItem {
            url: kept.url,
            request_headers: kept.request_headers,
            head: kept.head,
            body: kept.has_body.then(|| Body::OnDisk(whole - line.len())),
            file: Some(file),
        })
    }
}

impl CacheContents {
    /// Whether there were any.
    fn remove(&mut self, which: impl Fn(&CachedItem) -> bool) -> bool {
        let count = self.items.len();
        self.items.retain(|item| {
            let goes = which(item);
            if goes && let Some(file) = &item.file {
                let _ = std::fs::remove_file(file);
            }
            !goes
        });
        self.items.len() < count
    }

    /// The cache has no name any more. A page that has it open goes on with it.
    pub(super) fn leave_the_disk(&mut self, is_open: bool) {
        let Some(folder) = self.folder.take() else {
            return;
        };
        if is_open {
            for item in &mut self.items {
                item.body = item.read().map(Body::Here);
                item.file = None;
            }
        }
        let _ = std::fs::remove_dir_all(folder);
    }
}

/// Files and folders are read back in the order of their names.
fn new_name() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    format!("{:020}-{}", now.as_micros(), Uuid::new_v4())
}

fn in_order(folder: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<_> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.extension().is_none())
        .collect();
    paths.sort();
    paths
}

fn folder_of(keeper: &Keeper) -> Option<PathBuf> {
    (!keeper.0).then(|| Some(folder("caches")?.join(name_of(&keeper.1))))?
}

/// The file with the name of a cache, next to its items.
const NAME: &str = "name.txt";

fn read_caches(keeper: &Keeper) -> NameToCacheMap {
    folder_of(keeper)
        .into_iter()
        .flat_map(|folder| in_order(&folder))
        .filter_map(|folder| {
            let name = std::fs::read_to_string(folder.join(NAME)).ok()?;
            let items = in_order(&folder)
                .into_iter()
                .filter_map(CachedItem::from_file)
                .collect();
            Some((
                name,
                Arc::new(Mutex::new(CacheContents {
                    items,
                    folder: Some(folder),
                })),
            ))
        })
        .collect()
}

pub(super) fn new_cache(keeper: &Keeper, name: &str) -> CachedItems {
    let folder = folder_of(keeper).map(|folder| folder.join(new_name()));
    let folder = folder.filter(|folder| {
        std::fs::create_dir_all(folder)
            .and_then(|_| std::fs::write(folder.join(NAME), name))
            .is_ok()
    });
    Arc::new(Mutex::new(CacheContents {
        items: vec![],
        folder,
    }))
}

/// Whose something is: an origin's, on private pages (`true`) or on the others.
pub(crate) type Keeper = (bool, ImmutableOrigin);

static CACHES: LazyLock<Mutex<FxHashMap<Keeper, NameToCacheMap>>> =
    LazyLock::new(Default::default);

/// Deletes what every origin keeps, on private pages or on the others.
pub fn forget_caches(private: bool) {
    CACHES.lock().retain(|(of_private, _), caches| {
        if *of_private == private {
            for (_, items) in caches {
                items.lock().leave_the_disk(false);
                items.lock().items.clear();
            }
        }
        *of_private != private
    });
    if !private && let Some(folder) = folder("caches") {
        let _ = std::fs::remove_dir_all(folder);
    }
}

pub(crate) fn keeper(global: &GlobalScope) -> Keeper {
    let origin = global.origin().immutable().clone();
    (global.storage_threads().is_private(), origin)
}

/// Refused to an opaque origin, which has no storage.
pub(super) fn with_caches<R>(
    global: &GlobalScope,
    f: impl FnOnce(&mut NameToCacheMap) -> R,
) -> Fallible<R> {
    let keeper = keeper(global);
    if !keeper.1.is_tuple() {
        return Err(Error::Security(None));
    }
    let mut caches = CACHES.lock();
    let caches = caches
        .entry(keeper)
        .or_insert_with_key(read_caches);
    Ok(f(caches))
}

fn without_fragment(mut url: ServoUrl) -> ServoUrl {
    url.set_fragment(None);
    url
}

/// The request that the `RequestInfo` of a page's call stands for.
pub(super) fn request_from_info(
    cx: &mut JSContext,
    global: &GlobalScope,
    info: RequestInfo,
) -> Fallible<DomRoot<Request>> {
    match info {
        RequestInfo::Request(request) => Ok(request),
        info => Request::constructor(cx, global, None, info, &RequestInit::empty(), None),
    }
}

/// A promise with what came of a call.
pub(super) fn settled<T: ToJSValConvertible>(
    cx: &mut JSContext,
    global: &GlobalScope,
    result: Fallible<T>,
) -> RootedPromise {
    let promise = Promise::new(cx, global);
    match result {
        Ok(value) => promise.resolve_native(cx, &value),
        Err(error) => promise.reject_error(cx, error),
    }
    promise
}

/// What a request asks of the items.
pub(super) struct Query {
    is_get: bool,
    url: ServoUrl,
    headers: HeaderMap,
    ignore_search: bool,
    ignore_vary: bool,
}

impl Query {
    pub(super) fn new(cx: &mut JSContext, request: &Request, options: &CacheQueryOptions) -> Self {
        Query {
            is_get: options.ignoreMethod || request.request().method == Method::GET,
            url: without_fragment(request.request().url()),
            headers: request.Headers(cx).get_headers_list(),
            ignore_search: options.ignoreSearch,
            ignore_vary: options.ignoreVary,
        }
    }

    /// <https://w3c.github.io/ServiceWorker/#request-matches-cached-item>
    pub(super) fn matches(&self, item: &CachedItem) -> bool {
        let end = if self.ignore_search {
            Position::AfterPath
        } else {
            Position::AfterQuery
        };
        if !self.is_get || self.url[..end] != item.url[..end] {
            return false;
        }
        self.ignore_vary ||
            item.head
                .headers
                .get_all(VARY)
                .iter()
                .filter_map(|value| value.to_str().ok())
                .flat_map(|value| value.split(','))
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .all(|name| {
                    name != "*" &&
                        self.headers
                            .get_all(name)
                            .iter()
                            .eq(item.request_headers.get_all(name).iter())
                })
    }
}

impl CachedItem {
    pub(super) fn response(&self, cx: &mut JSContext, global: &GlobalScope) -> DomRoot<Response> {
        let response = match &self.body {
            Some(_) => Response::new_fetch_response(cx, global),
            None => Response::new(cx, global),
        };
        let response_type = dom_type(&self.head.response_type);
        response.set_type(cx, response_type);
        if matches!(
            response_type,
            ResponseType::Opaque | ResponseType::Opaqueredirect
        ) {
            response.set_internal(InternalResponse::from_cache(
                self.head.clone(),
                self.url.clone(),
                self.read().unwrap_or_default(),
            ));
        } else {
            response
                .Headers(cx)
                .set_headers(self.head.headers.clone());
            response.set_status(&self.head.status);
            response.set_redirected(self.head.redirected);
            if let Some(url) = &self.head.url {
                response.set_final_url(url.clone());
            }
        }
        response.Headers(cx).set_guard(Guard::Immutable);
        if self.body.is_some() && response.internal().is_none() {
            match self.read() {
                Some(body) => {
                    if !body.is_empty() {
                        response.stream_chunk(cx, body);
                    }
                    response.finish(cx);
                },
                None => response.error_stream(
                    cx,
                    Error::Type(c"The response is not there any more".to_owned()),
                ),
            }
        }
        response
    }
}

fn dom_type(response_type: &NetResponseType) -> ResponseType {
    match response_type {
        NetResponseType::Basic => ResponseType::Basic,
        NetResponseType::Cors => ResponseType::Cors,
        NetResponseType::Opaque => ResponseType::Opaque,
        NetResponseType::OpaqueRedirect => ResponseType::Opaqueredirect,
        _ => ResponseType::Default,
    }
}

/// <https://w3c.github.io/ServiceWorker/#cache>
#[dom_struct]
pub(crate) struct Cache {
    reflector_: Reflector,

    /// They outlive the cache's name: a page can go on with one that was deleted.
    #[no_trace]
    #[ignore_malloc_size_of = "Shared with the other pages of the origin"]
    items: CachedItems,
}

impl Cache {
    pub(super) fn new(
        cx: &mut JSContext,
        global: &GlobalScope,
        items: CachedItems,
    ) -> DomRoot<Cache> {
        reflect_dom_object(
            cx,
            Box::new(Cache {
                reflector_: Reflector::new(),
                items,
            }),
            global,
        )
    }

    /// Those a call asks for, all without a request.
    fn matching_items(
        &self,
        cx: &mut JSContext,
        request: Option<RequestInfo>,
        options: &CacheQueryOptions,
    ) -> Fallible<Vec<CachedItem>> {
        let query = match request {
            Some(request) => {
                let request = request_from_info(cx, &self.global(), request)?;
                Some(Query::new(cx, &request, options))
            },
            None => None,
        };
        Ok(self
            .items
            .lock()
            .items
            .iter()
            .filter(|item| query.as_ref().is_none_or(|query| query.matches(item)))
            .cloned()
            .collect())
    }

    /// The last steps of <https://w3c.github.io/ServiceWorker/#dom-cache-put>: they read all
    /// of the response's body, then resolve the promise.
    fn store(
        &self,
        cx: &mut JSContext,
        request: &Request,
        response: &Response,
        promise: &RootedPromise,
    ) {
        let headers = response.Headers(cx).get_headers_list();
        let varies_on_all = headers
            .get_all(VARY)
            .iter()
            .any(|value| value.as_bytes().split(|b| *b == b',').any(|v| v.trim_ascii() == b"*"));
        let url = without_fragment(request.request().url());
        let refused = if !matches!(url.scheme(), "http" | "https") ||
            request.request().method != Method::GET
        {
            Some(c"Only GET requests over HTTP can be cached".to_owned())
        } else if response.Status() == 206 {
            Some(c"A partial response cannot be cached".to_owned())
        } else if varies_on_all {
            Some(c"A response with 'Vary: *' cannot be cached".to_owned())
        } else if response.is_unusable() {
            Some(c"The body's stream is disturbed or locked".to_owned())
        } else {
            None
        };
        if let Some(why) = refused {
            promise.reject_error(cx, Error::Type(why));
            return;
        }

        let mut item = CachedItem {
            url,
            request_headers: request.Headers(cx).get_headers_list(),
            head: head_of(cx, response),
            body: None,
            file: None,
        };

        let global = self.global();
        let keeper = keeper(&global);
        let items = self.items.clone();
        if let Some(internal) = response.internal() {
            let mut promise = Some(TrustedPromise::new(promise));
            let mut body = vec![];
            internal.on_body(
                cx,
                Box::new(move |cx, piece| {
                    if let CustomResponse::Chunk(chunk) = piece {
                        body.extend(chunk);
                        return;
                    }
                    let Some(promise) = promise.take() else {
                        return;
                    };
                    let promise = promise.root(cx);
                    let mut item = item.clone();
                    item.body = Some(Body::Here(std::mem::take(&mut body).into()));
                    let saved = if matches!(piece, CustomResponse::End) {
                        save(&keeper, &items, item)
                    } else {
                        Err(Error::Network(None))
                    };
                    match saved {
                        Ok(()) => promise.resolve_native(cx, &()),
                        Err(error) => promise.reject_error(cx, error),
                    }
                }),
            );
            return;
        }
        let Some(stream) = response.body() else {
            match save(&keeper, &items, item) {
                Ok(()) => promise.resolve_native(cx, &()),
                Err(error) => promise.reject_error(cx, error),
            }
            return;
        };
        let reader = match stream.acquire_default_reader(cx) {
            Ok(reader) => reader,
            Err(error) => {
                promise.reject_error(cx, error);
                return;
            },
        };
        let success_promise = promise.clone();
        let error_promise = promise.clone();
        let item = RefCell::new(Some(item));
        reader.read_all_bytes(
            cx,
            Rc::new(move |cx, bytes| {
                let Some(mut item) = item.borrow_mut().take() else {
                    return;
                };
                item.body = Some(Body::Here(bytes.into()));
                match save(&keeper, &items, item) {
                    Ok(()) => success_promise.resolve_native(cx, &()),
                    Err(error) => success_promise.reject_error(cx, error),
                }
            }),
            Rc::new(move |cx, error| error_promise.reject(cx, error)),
        );
    }

    /// Fetches the request, then stores what comes.
    fn fetch_and_store(
        &self,
        cx: &mut CurrentRealm,
        global: &GlobalScope,
        info: RequestInfo,
    ) -> RootedPromise {
        let promise = Promise::new_in_realm(cx);
        let request = match request_from_info(cx, global, info) {
            Ok(request) => request,
            Err(error) => {
                promise.reject_error(cx, error);
                return promise;
            },
        };
        let fetched = Fetch(
            global,
            RequestInfo::Request(DomRoot::from_ref(&*request)),
            &RequestInit::empty(),
            cx,
        );
        let handler = PromiseNativeHandler::new(
            cx,
            global,
            Some(Box::new(StoreFetched {
                cache: Dom::from_ref(self),
                request: Dom::from_ref(&*request),
                promise: promise.to_traced(),
            })),
            Some(Box::new(RejectWithReason {
                promise: promise.to_traced(),
            })),
        );
        fetched.append_native_handler(cx, &handler);
        promise
    }
}

/// <https://w3c.github.io/ServiceWorker/#batch-cache-operations-algorithm>, "put".
fn save(keeper: &Keeper, items: &CachedItems, mut item: CachedItem) -> Result<(), Error> {
    let used: usize = CACHES.lock().get(keeper).map_or(0, |caches| {
        caches
            .iter()
            .map(|(_, items)| items.lock().items.iter().map(CachedItem::size).sum::<usize>())
            .sum()
    });
    if used + item.size() > QUOTA_IN_BYTES {
        return Err(Error::QuotaExceeded {
            quota: None,
            requested: None,
        });
    }
    let query = Query {
        is_get: true,
        url: item.url.clone(),
        headers: item.request_headers.clone(),
        ignore_search: false,
        ignore_vary: false,
    };
    let mut items = items.lock();
    items.remove(|known| query.matches(known));
    if let Some(folder) = &items.folder {
        item.write(folder);
    }
    items.items.push(item);
    Ok(())
}

#[derive(JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
struct StoreFetched {
    cache: Dom<Cache>,
    request: Dom<Request>,
    promise: TracedPromise,
}

impl Callback for StoreFetched {
    fn callback(&self, cx: &mut CurrentRealm, value: HandleValue) {
        let promise = self.promise.root(cx);
        match root_from_handlevalue::<Response>(cx, value) {
            Ok(response) if response.Ok() => self.cache.store(cx, &self.request, &response, &promise),
            _ => promise.reject_error(
                cx,
                Error::Type(c"The response is not a successful one".to_owned()),
            ),
        }
    }
}

#[derive(JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
struct RejectWithReason {
    promise: TracedPromise,
}

impl Callback for RejectWithReason {
    fn callback(&self, cx: &mut CurrentRealm, reason: HandleValue) {
        self.promise.root(cx).reject(cx, reason);
    }
}

#[derive(JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
struct ResolveWithNothing {
    promise: TracedPromise,
}

impl Callback for ResolveWithNothing {
    fn callback(&self, cx: &mut CurrentRealm, _: HandleValue) {
        self.promise.root(cx).resolve_native(cx, &());
    }
}

impl CacheMethods<crate::DomTypeHolder> for Cache {
    /// <https://w3c.github.io/ServiceWorker/#dom-cache-match>
    fn Match(
        &self,
        cx: &mut JSContext,
        request: RequestInfo,
        options: &CacheQueryOptions,
    ) -> RootedPromise {
        let global = self.global();
        match self.matching_items(cx, Some(request), options) {
            Ok(items) if !items.is_empty() => {
                let response = items[0].response(cx, &global);
                settled(cx, &global, Ok(response))
            },
            other => settled(cx, &global, other.map(|_| ())),
        }
    }

    /// <https://w3c.github.io/ServiceWorker/#dom-cache-matchall>
    fn MatchAll(
        &self,
        cx: &mut JSContext,
        request: Option<RequestInfo>,
        options: &CacheQueryOptions,
    ) -> RootedPromise {
        let global = self.global();
        let responses = self.matching_items(cx, request, options).map(|items| {
            items
                .iter()
                .map(|item| item.response(cx, &global))
                .collect::<Vec<_>>()
        });
        settled(cx, &global, responses)
    }

    /// <https://w3c.github.io/ServiceWorker/#dom-cache-add>
    fn Add(&self, cx: &mut JSContext, request: RequestInfo) -> RootedPromise {
        self.AddAll(cx, vec![request])
    }

    /// <https://w3c.github.io/ServiceWorker/#dom-cache-addall>
    ///
    /// Unlike there, those that came stay when another one fails.
    fn AddAll(&self, cx: &mut JSContext, requests: Vec<RequestInfo>) -> RootedPromise {
        let global = self.global();
        let mut realm = enter_auto_realm(cx, &*global);
        let cx = &mut realm.current_realm();
        let promise = Promise::new_in_realm(cx);
        let stored: Vec<_> = requests
            .into_iter()
            .map(|request| self.fetch_and_store(cx, &global, request))
            .collect();
        let all_stored = wait_for_all_promise(cx, &global, stored);
        let handler = PromiseNativeHandler::new(
            cx,
            &global,
            Some(Box::new(ResolveWithNothing {
                promise: promise.to_traced(),
            })),
            Some(Box::new(RejectWithReason {
                promise: promise.to_traced(),
            })),
        );
        all_stored.append_native_handler(cx, &handler);
        promise
    }

    /// <https://w3c.github.io/ServiceWorker/#dom-cache-put>
    fn Put(&self, cx: &mut JSContext, request: RequestInfo, response: &Response) -> RootedPromise {
        let global = self.global();
        let promise = Promise::new(cx, &global);
        match request_from_info(cx, &global, request) {
            Ok(request) => {
                let mut realm = enter_auto_realm(cx, &*global);
                self.store(&mut realm.current_realm(), &request, response, &promise);
            },
            Err(error) => promise.reject_error(cx, error),
        }
        promise
    }

    /// <https://w3c.github.io/ServiceWorker/#dom-cache-delete>
    fn Delete(
        &self,
        cx: &mut JSContext,
        request: RequestInfo,
        options: &CacheQueryOptions,
    ) -> RootedPromise {
        let global = self.global();
        let deleted = request_from_info(cx, &global, request).map(|request| {
            let query = Query::new(cx, &request, options);
            self.items.lock().remove(|item| query.matches(item))
        });
        settled(cx, &global, deleted)
    }

    /// <https://w3c.github.io/ServiceWorker/#dom-cache-keys>
    fn Keys(
        &self,
        cx: &mut JSContext,
        request: Option<RequestInfo>,
        options: &CacheQueryOptions,
    ) -> RootedPromise {
        let global = self.global();
        let requests = self.matching_items(cx, request, options).map(|items| {
            items
                .into_iter()
                .map(|item| {
                    let request = Request::new(cx, &global, None, item.url, None);
                    request.Headers(cx).set_headers(item.request_headers);
                    request.Headers(cx).set_guard(Guard::Immutable);
                    request
                })
                .collect::<Vec<_>>()
        });
        settled(cx, &global, requests)
    }
}

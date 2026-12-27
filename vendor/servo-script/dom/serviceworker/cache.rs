/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: the whole Cache API. Upstream's knows the names of the caches and nothing of what
//! is in them, so a page (Telegram's) that keeps its files there stops. What pages store is in
//! the app's process (`kept/caches.rs`), and here it is asked for.

use std::cell::RefCell;
use std::rc::Rc;

use bytes::Bytes;
use dom_struct::dom_struct;
use http::Method;
use http::header::VARY;
use js::context::JSContext;
use js::conversions::ToJSValConvertible;
use js::realm::CurrentRealm;
use js::rust::HandleValue;
use net_traits::response::ResponseType as NetResponseType;
use net_traits::CustomResponse;
use script_bindings::reflector::{Reflector, reflect_dom_object};
use script_traits::apart;
use script_traits::kept::{Ask, AskCaches, Body, Item, Keeper, Key, Query};
use serde::{Deserialize, Serialize};
use servo_base::generic_channel::{self, GenericSender, GenericSharedMemory};
use servo_url::ServoUrl;

use super::fetchevent::head_of;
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

/// Whose the things are that `global` shares with the pages of its origin.
pub(crate) fn keeper(global: &GlobalScope) -> Keeper {
    let origin = global.origin().immutable().clone();
    (global.storage_threads().is_private(), origin)
}

/// What the app answers about the caches of a page's origin. Refused to an opaque origin, which
/// has no storage.
pub(super) fn ask_caches<T>(
    global: &GlobalScope,
    ask: impl FnOnce(GenericSender<T>) -> AskCaches,
) -> Fallible<T>
where
    T: for<'de> Deserialize<'de> + Serialize,
{
    let keeper = keeper(global);
    if !keeper.1.is_tuple() {
        return Err(Error::Security(None));
    }
    apart::answer(|to| Ask::Caches(keeper, ask(to))).ok_or(Error::Operation(None))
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

pub(super) fn query_of(cx: &mut JSContext, request: &Request, options: &CacheQueryOptions) -> Query {
    Query {
        is_get: options.ignoreMethod || request.request().method == Method::GET,
        key: Key {
            url: without_fragment(request.request().url()),
            headers: request.Headers(cx).get_headers_list(),
        },
        ignore_search: options.ignoreSearch,
        ignore_vary: options.ignoreVary,
    }
}

pub(super) fn response_of(
    cx: &mut JSContext,
    global: &GlobalScope,
    item: Item,
) -> DomRoot<Response> {
    let Item { key, head, body } = item;
    let response = match body {
        Body::None => Response::new(cx, global),
        _ => Response::new_fetch_response(cx, global),
    };
    let response_type = dom_type(&head.response_type);
    response.set_type(cx, response_type);
    if matches!(
        response_type,
        ResponseType::Opaque | ResponseType::Opaqueredirect
    ) {
        let body = match &body {
            Body::Whole(body) => Bytes::copy_from_slice(body),
            Body::None | Body::Lost => Bytes::new(),
        };
        response.set_internal(InternalResponse::from_cache(head, key.url, body));
        response.Headers(cx).set_guard(Guard::Immutable);
        return response;
    }
    response.Headers(cx).set_headers(head.headers);
    response.set_status(&head.status);
    response.set_redirected(head.redirected);
    if let Some(url) = head.url {
        response.set_final_url(url);
    }
    response.Headers(cx).set_guard(Guard::Immutable);
    match body {
        Body::None => {},
        Body::Whole(body) => {
            if !body.is_empty() {
                response.stream_chunk(cx, Bytes::copy_from_slice(&body));
            }
            response.finish(cx);
        },
        Body::Lost => response.error_stream(
            cx,
            Error::Type(c"The response is not there any more".to_owned()),
        ),
    }
    response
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

    #[no_trace]
    #[ignore_malloc_size_of = "Small"]
    open: OpenCache,
}

/// A cache as the app knows it, for as long as this is here: a page can go on with one that was
/// deleted.
struct OpenCache {
    number: u64,
    keeper: Keeper,
}

impl Drop for OpenCache {
    fn drop(&mut self) {
        let close = AskCaches::Close(self.number);
        apart::ask(Ask::Caches(self.keeper.clone(), close));
    }
}

impl Cache {
    pub(super) fn new(
        cx: &mut JSContext,
        global: &GlobalScope,
        number: u64,
    ) -> DomRoot<Cache> {
        reflect_dom_object(
            cx,
            Box::new(Cache {
                reflector_: Reflector::new(),
                open: OpenCache {
                    number,
                    keeper: keeper(global),
                },
            }),
            global,
        )
    }

    fn ask<T>(&self, ask: impl FnOnce(GenericSender<T>) -> AskCaches) -> Fallible<T>
    where
        T: for<'de> Deserialize<'de> + Serialize,
    {
        apart::answer(|to| Ask::Caches(self.open.keeper.clone(), ask(to))).ok_or(Error::Operation(None))
    }

    /// The request a call may have, for those of the items it is for.
    fn query(
        &self,
        cx: &mut JSContext,
        request: Option<RequestInfo>,
        options: &CacheQueryOptions,
    ) -> Fallible<Option<Query>> {
        let Some(request) = request else {
            return Ok(None);
        };
        let request = request_from_info(cx, &self.global(), request)?;
        Ok(Some(query_of(cx, &request, options)))
    }

    /// The responses for a call, all without a request, and at most so many. They come one at a
    /// time: together they may be more than there is room for on their way.
    fn responses(
        &self,
        cx: &mut JSContext,
        request: Option<RequestInfo>,
        options: &CacheQueryOptions,
        most: usize,
    ) -> Fallible<Vec<DomRoot<Response>>> {
        let query = self.query(cx, request, options)?;
        let global = self.global();
        let (to, items) = generic_channel::channel().ok_or(Error::Operation(None))?;
        let ask = AskCaches::Items(self.open.number, query, most, to);
        apart::ask(Ask::Caches(self.open.keeper.clone(), ask));
        let mut responses = vec![];
        while let Some(item) = items.recv().map_err(|_| Error::Operation(None))? {
            responses.push(response_of(cx, &global, item));
        }
        Ok(responses)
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

        let key = Key {
            url,
            headers: request.Headers(cx).get_headers_list(),
        };
        let head = head_of(cx, response);
        let (keeper, number) = (self.open.keeper.clone(), self.open.number);
        let save = move |body: Option<&[u8]>| {
            let item = Item {
                key: key.clone(),
                head: head.clone(),
                body: body.map_or(Body::None, |body| {
                    Body::Whole(GenericSharedMemory::from_bytes(body))
                }),
            };
            match apart::answer(|to| Ask::Caches(keeper.clone(), AskCaches::Put(number, item, to))) {
                Some(true) => Ok(()),
                Some(false) => Err(Error::QuotaExceeded {
                    quota: None,
                    requested: None,
                }),
                None => Err(Error::Operation(None)),
            }
        };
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
                    let saved = if matches!(piece, CustomResponse::End) {
                        save(Some(&std::mem::take(&mut body)))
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
            match save(None) {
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
        let save = RefCell::new(Some(save));
        reader.read_all_bytes(
            cx,
            Rc::new(move |cx, bytes| {
                let Some(save) = save.borrow_mut().take() else {
                    return;
                };
                match save(Some(&bytes)) {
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
        match self.responses(cx, Some(request), options, 1) {
            Ok(mut responses) => match responses.pop() {
                Some(response) => settled(cx, &global, Ok(response)),
                None => settled(cx, &global, Ok(())),
            },
            Err(error) => settled::<()>(cx, &global, Err(error)),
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
        let responses = self.responses(cx, request, options, usize::MAX);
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
            let query = query_of(cx, &request, options);
            self.ask(|to| AskCaches::Remove(self.open.number, query, to))
        });
        let deleted = deleted.flatten();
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
        let keys = self
            .query(cx, request, options)
            .and_then(|query| self.ask(|to| AskCaches::Keys(self.open.number, query, to)));
        let requests = keys.map(|keys| {
            keys.into_iter()
                .map(|key| {
                    let request = Request::new(cx, &global, None, key.url, None);
                    request.Headers(cx).set_headers(key.headers);
                    request.Headers(cx).set_guard(Guard::Immutable);
                    request
                })
                .collect::<Vec<_>>()
        });
        settled(cx, &global, requests)
    }
}

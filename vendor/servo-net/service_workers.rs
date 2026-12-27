/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */


//! local patch: the door to the service workers. Before a request goes to the network, the
//! worker that controls its page, or the one of the address that is being opened, may answer it.

use std::sync::Arc;
use std::time::Duration;

use http::header::HeaderName;
use ipc_channel::ipc::{self, IpcReceiver, IpcSender};
use ipc_channel::router::ROUTER;
use net_traits::request::{
    BodyChunkRequest, BodyChunkResponse, BodySource, Destination, Origin, RedirectMode, Request,
    RequestBody, RequestBuilder, RequestMode,
};
use net_traits::response::{Response, ResponseBody, ResponseType};
use net_traits::{
    CustomResponse, CustomResponseHead, CustomResponseMediator, NetworkError, ResourceAttribute,
    ResourceFetchTiming,
};
use parking_lot::Mutex;
use rustc_hash::{FxHashMap, FxHashSet};
use servo_base::generic_channel::{GenericCallback, GenericSender, GenericSharedMemory};
use servo_url::ImmutableOrigin;
use tokio::sync::Notify;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::sync::oneshot;

use crate::async_runtime::spawn_task;
use crate::fetch::fetch_params::FetchParams;
use crate::fetch::methods::{Data, DoneChannel, FetchContext};

/// A worker is given the body of a request all at once. A larger one goes to the network.
const LARGEST_BODY: usize = 64 * 1024 * 1024;

/// Where the managers of the service workers are, one for each origin that has some.
#[derive(Default)]
pub struct ServiceWorkers {
    managers: Mutex<Managers>,
    changed: Notify,
}

#[derive(Default)]
struct Managers {
    running: FxHashMap<ImmutableOrigin, GenericSender<CustomResponseMediator>>,
    /// Those that are on the disk, and that no page has needed yet.
    kept: FxHashSet<ImmutableOrigin>,
    start: Option<GenericCallback<ImmutableOrigin>>,
}

impl ServiceWorkers {
    pub(crate) fn add(
        &self,
        origin: ImmutableOrigin,
        manager: GenericSender<CustomResponseMediator>,
    ) {
        let mut managers = self.managers.lock();
        managers.kept.remove(&origin);
        managers.running.insert(origin, manager);
        drop(managers);
        self.changed.notify_waiters();
    }

    pub(crate) fn keep(&self, origins: Vec<ImmutableOrigin>, start: GenericCallback<ImmutableOrigin>) {
        let mut managers = self.managers.lock();
        managers.kept.extend(origins);
        managers.start = Some(start);
    }

    async fn manager(
        &self,
        origin: &ImmutableOrigin,
    ) -> Option<GenericSender<CustomResponseMediator>> {
        loop {
            let changed = self.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            {
                let managers = self.managers.lock();
                if let Some(manager) = managers.running.get(origin) {
                    return Some(manager.clone());
                }
                if !managers.kept.contains(origin) {
                    return None;
                }
                managers.start.as_ref()?.send(origin.clone()).ok()?;
            }
            tokio::time::timeout(Duration::from_secs(5), changed)
                .await
                .ok()?;
        }
    }
}

/// The body of a request, which the page gives in pieces.
async fn read_body(body: &RequestBody) -> Option<Vec<u8>> {
    let page = body.clone_stream();
    let (sender, receiver) = ipc::channel().ok()?;
    {
        let page = page.lock();
        let page = page.as_ref()?;
        page.send(BodyChunkRequest::Connect(sender)).ok()?;
        page.send(BodyChunkRequest::Chunk).ok()?;
    }
    let (done, whole) = oneshot::channel();
    let mut done = Some(done);
    let mut bytes = vec![];
    ROUTER.add_typed_route(
        receiver,
        Box::new(move |message| match message {
            Ok(BodyChunkResponse::Chunk(chunk)) => {
                bytes.extend_from_slice(&chunk);
                if let Some(page) = page.lock().as_ref() {
                    let _ = page.send(BodyChunkRequest::Chunk);
                }
            },
            Ok(BodyChunkResponse::Done) => {
                if let Some(done) = done.take() {
                    let _ = done.send(std::mem::take(&mut bytes));
                }
            },
            // Without an answer the one who waits is told there is none.
            _ => drop(done.take()),
        }),
    );
    whole.await.ok()
}

/// A body that is here already, for a request that goes to the network after all.
fn body_of(bytes: Vec<u8>) -> Option<RequestBody> {
    fn give(receiver: IpcReceiver<BodyChunkRequest>, bytes: Arc<Vec<u8>>) {
        let mut network: Option<IpcSender<BodyChunkResponse>> = None;
        let mut given = false;
        ROUTER.add_typed_route(
            receiver,
            Box::new(move |message| match message {
                Ok(BodyChunkRequest::Connect(sender)) => {
                    network = Some(sender);
                    given = false;
                },
                Ok(BodyChunkRequest::Extract(receiver)) => give(receiver, bytes.clone()),
                Ok(BodyChunkRequest::Chunk) => {
                    if let Some(network) = &network {
                        let _ = network.send(if given {
                            BodyChunkResponse::Done
                        } else {
                            BodyChunkResponse::Chunk(GenericSharedMemory::from_vec(bytes.to_vec()))
                        });
                    }
                    given = true;
                },
                Err(_) => {},
            }),
        );
    }

    let length = bytes.len();
    let (sender, receiver) = ipc::channel().ok()?;
    give(receiver, Arc::new(bytes));
    Some(RequestBody::new(sender, BodySource::Object, Some(length)))
}

/// What the worker is told of a request: all but its body.
fn description(request: &Request) -> RequestBuilder {
    let mut builder = RequestBuilder::new(
        request.target_webview_id,
        request.current_url_with_blob_claim(),
        request.referrer.clone(),
    )
    .method(request.method.clone())
    .headers(request.headers.clone())
    .destination(request.destination)
    .mode(request.mode.clone())
    .cache_mode(request.cache_mode)
    .credentials_mode(request.credentials_mode)
    .use_url_credentials(request.use_url_credentials)
    .referrer_policy(request.referrer_policy)
    .redirect_mode(request.redirect_mode)
    .integrity_metadata(request.integrity_metadata.clone())
    .initiator(request.initiator);
    builder.keep_alive = request.keep_alive;
    builder.reload_navigation = request.reload_navigation;
    builder.history_navigation = request.history_navigation;
    builder
}

/// Step 3 of <https://fetch.spec.whatwg.org/#concept-http-fetch>: nothing, when the request goes
/// to the network.
pub(crate) async fn ask(
    fetch_params: &mut FetchParams,
    done_chan: &mut DoneChannel,
    context: &FetchContext,
) -> Option<Response> {
    let request = &mut fetch_params.request;
    let url = request.current_url();
    if !matches!(url.scheme(), "http" | "https") ||
        matches!(
            request.destination,
            Destination::Embed | Destination::Object | Destination::ServiceWorker
        )
    {
        return None;
    }
    let client = request.pipeline_id?;
    let is_navigation = request.mode == RequestMode::Navigate;
    let origin = match &request.origin {
        _ if is_navigation => url.origin(),
        Origin::Origin(origin) => origin.clone(),
        Origin::Client => return None,
    };
    let manager = context.state.service_workers.manager(&origin).await?;

    let send = |request: &Request, body: Option<Vec<u8>>, only_whether| {
        let (sender, receiver) = unbounded_channel();
        // When the worker goes away the callback goes with it, and the receiver knows.
        let response_chan = GenericCallback::new(move |piece: Result<CustomResponse, _>| {
            if let Ok(piece) = piece {
                let _ = sender.send(piece);
            }
        })
        .ok()?;
        manager
            .send(CustomResponseMediator {
                response_chan,
                request: Box::new(description(request)),
                body,
                is_navigation,
                client,
                only_whether,
            })
            .ok()?;
        Some(receiver)
    };

    let body = match &request.body {
        None => None,
        Some(body) => {
            if body.len().is_none_or(|length| length > LARGEST_BODY) || body.source_is_null() {
                return None;
            }
            let mut whether = send(request, None, true)?;
            if !matches!(whether.recv().await, Some(CustomResponse::WouldHandle)) {
                return None;
            }
            let bytes = read_body(body).await?;
            request.body = body_of(bytes.clone());
            Some(bytes)
        },
    };

    let mut pieces = send(request, body, false)?;
    let head = match pieces.recv().await {
        Some(CustomResponse::Head(head)) => head,
        None | Some(CustomResponse::NotHandled) => return None,
        Some(_) => {
            return Some(Response::network_error(NetworkError::ResourceLoadError(
                "The service worker answered with an error".to_owned(),
            )));
        },
    };
    Some(response(request, *head, is_navigation, pieces, done_chan, context))
}

fn response(
    request: &Request,
    head: CustomResponseHead,
    is_navigation: bool,
    mut pieces: UnboundedReceiver<CustomResponse>,
    done_chan: &mut DoneChannel,
    context: &FetchContext,
) -> Response {
    // Step 3.5.7
    let refused = match head.response_type {
        ResponseType::Error(_) => true,
        ResponseType::Cors => request.mode == RequestMode::SameOrigin,
        ResponseType::Opaque => request.mode != RequestMode::NoCors,
        ResponseType::OpaqueRedirect => request.redirect_mode != RedirectMode::Manual,
        _ => false,
    } || (head.redirected && request.redirect_mode != RedirectMode::Follow);
    if refused {
        return Response::network_error(NetworkError::ResourceLoadError(
            "The service worker answered with a response that the page cannot have".to_owned(),
        ));
    }

    let request_url = request.current_url();
    let url = match head.url {
        Some(url) if !is_navigation => url,
        _ => request_url.clone(),
    };
    let mut response =
        Response::new(url.clone(), ResourceFetchTiming::new(request.timing_type()));
    response.url_list = if head.redirected {
        vec![request_url, url]
    } else {
        vec![url]
    };
    response.status = head.status;
    response.headers = head.headers;
    response.referrer = request.referrer.to_url().cloned();
    response.referrer_policy = request.referrer_policy;

    let (sender, receiver) = unbounded_channel();
    *done_chan = Some((sender.clone(), receiver));
    let body = response.body.clone();
    *body.lock() = ResponseBody::Receiving(vec![]);
    let cancellation_listener = context.cancellation_listener.clone();
    let timing = response.resource_timing.clone();
    spawn_task(async move {
        let end = loop {
            if cancellation_listener.cancelled() {
                break Data::Cancelled;
            }
            match pieces.recv().await {
                Some(CustomResponse::Chunk(chunk)) => {
                    if let ResponseBody::Receiving(body) = &mut *body.lock() &&
                        !cancellation_listener.kept()
                    {
                        body.extend_from_slice(&chunk);
                    }
                    timing.inner().decoded_body_size += chunk.len() as u64;
                    let _ = sender.send(Data::Payload(chunk.into()));
                },
                Some(CustomResponse::End) => break Data::Done,
                _ => {
                    break Data::Error(NetworkError::ResourceLoadError(
                        "The service worker's response was cut".to_owned(),
                    ));
                },
            }
        };
        let whole = match &mut *body.lock() {
            ResponseBody::Receiving(body) => std::mem::take(body),
            _ => vec![],
        };
        *body.lock() = ResponseBody::Done(whole);
        timing.set_attribute(ResourceAttribute::ResponseEnd);
        let _ = sender.send(end);
    });

    match head.response_type {
        // The worker saw the headers that the server lets the page see: they are all for it.
        ResponseType::Cors => {
            response.cors_exposed_header_name_list = response
                .headers
                .keys()
                .map(HeaderName::to_string)
                .collect();
            response.to_filtered(ResponseType::Cors)
        },
        ResponseType::Basic => response.to_filtered(ResponseType::Basic),
        ResponseType::Opaque => response.to_filtered(ResponseType::Opaque),
        // A page that is being opened follows the redirect by itself.
        ResponseType::OpaqueRedirect if !is_navigation => {
            response.to_filtered(ResponseType::OpaqueRedirect)
        },
        _ => response,
    }
}

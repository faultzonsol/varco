/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use content_security_policy::Destination;
use embedder_traits::{GenericEmbedderProxy, WebResourceRequest, WebResourceResponseMsg};
use log::error;
use net_traits::http_status::HttpStatus;
use net_traits::request::Request;
use net_traits::response::{Response, ResponseBody};
use net_traits::{NetworkError, ResourceFetchTimingContainer};

use crate::embedder::NetToEmbedderMsg;

// local patch: one optional, synchronous decision before Fetch can start a
// network load. A redirect is another request, with a different current URL.
pub type ResourceFilter = std::sync::Arc<dyn Fn(&str, &str, &str) -> bool + Send + Sync>;
static FILTER: parking_lot::RwLock<Option<ResourceFilter>> = parking_lot::RwLock::new(None);

/// Replace the application's filter. It receives the target URL, initiating
/// origin (empty if unknown) and resource type. True cancels the load.
pub fn set_resource_filter(filter: Option<ResourceFilter>) {
    let old = std::mem::replace(&mut *FILTER.write(), filter);
    drop(old);
}

fn blocked(request: &Request) -> bool {
    use net_traits::request::Origin;
    let Some(filter) = FILTER.read().clone() else { return false };
    let url = request.current_url();
    if !matches!(url.scheme(), "http" | "https") {
        return false;
    }
    let kind = match request.destination {
        Destination::Document => return false,
        Destination::Image => "image",
        Destination::Script | Destination::Worker | Destination::ServiceWorker |
        Destination::SharedWorker | Destination::AudioWorklet | Destination::PaintWorklet => "script",
        Destination::Font => "font",
        Destination::Style | Destination::Xslt => "stylesheet",
        Destination::IFrame | Destination::Frame => "subdocument",
        Destination::Audio | Destination::Video | Destination::Track => "media",
        Destination::Embed | Destination::Object => "object",
        Destination::None => "xmlhttprequest",
        _ => "other",
    };
    let origin = match &request.origin {
        Origin::Origin(origin) if origin.is_tuple() => origin.ascii_serialization(),
        _ => std::borrow::Cow::Borrowed(""),
    };
    filter(url.as_str(), &origin, kind)
}

#[derive(Clone)]
pub struct RequestInterceptor {
    embedder_proxy: GenericEmbedderProxy<NetToEmbedderMsg>,
}

impl RequestInterceptor {
    pub fn new(embedder_proxy: GenericEmbedderProxy<NetToEmbedderMsg>) -> RequestInterceptor {
        RequestInterceptor { embedder_proxy }
    }

    pub(crate) async fn intercept_request(
        &self,
        request: &mut Request,
        response: &mut Option<Response>,
        timing_info: &ResourceFetchTimingContainer,
    ) {
        // local patch: keep existing errors and never send a blocked request to the embedder.
        if response.is_none() && blocked(request) {
            *response = Some(Response::network_error(NetworkError::LoadCancelled));
            return;
        }
        let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
        let is_for_main_frame = matches!(request.destination, Destination::Document);
        let web_resource_request = WebResourceRequest {
            method: request.method.clone(),
            url: request.url(),
            headers: request.headers.clone(),
            destination: request.destination,
            referrer_url: request.referrer.to_url().cloned(),
            is_for_main_frame,
            is_redirect: request.redirect_count > 0,
        };

        self.embedder_proxy
            .send(NetToEmbedderMsg::WebResourceRequested(
                request.target_webview_id,
                web_resource_request,
                sender,
            ));

        // TODO: use done_chan and run in CoreResourceThreadPool.
        let mut accumulated_body = Vec::new();
        while let Some(message) = receiver.recv().await {
            match message {
                WebResourceResponseMsg::Start(webresource_response) => {
                    let timing = timing_info.inner().clone();
                    let mut response_override =
                        Response::new(webresource_response.url.into(), timing);
                    response_override.headers = webresource_response.headers;
                    response_override.status = HttpStatus::new(
                        webresource_response.status_code,
                        webresource_response.status_message,
                    );
                    *response = Some(response_override);
                },
                WebResourceResponseMsg::SendBodyData(data) => {
                    accumulated_body.push(data);
                },
                WebResourceResponseMsg::FinishLoad => {
                    if accumulated_body.is_empty() {
                        break;
                    }
                    let Some(response) = response.as_mut() else {
                        error!("Received unexpected FinishLoad message");
                        break;
                    };
                    *response.body.lock() =
                        ResponseBody::Done(accumulated_body.into_iter().flatten().collect());
                    break;
                },
                WebResourceResponseMsg::CancelLoad => {
                    *response = Some(Response::network_error(NetworkError::LoadCancelled));
                    break;
                },
                WebResourceResponseMsg::DoNotIntercept => break,
            }
        }
    }
}

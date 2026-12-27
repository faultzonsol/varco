/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */


//! local patch: what an opaque response keeps from the script that has it. A service worker
//! passes it on to the page that asked, and a cache stores it.

use std::cell::RefCell;
use std::rc::Rc;

use bytes::Bytes;
use http::HeaderMap;
use js::context::JSContext;
use net_traits::http_status::HttpStatus;
use net_traits::response::ResponseType;
use net_traits::{CustomResponse, CustomResponseHead, Metadata};
use servo_url::ServoUrl;

type Listener = Box<dyn FnMut(&mut JSContext, CustomResponse)>;

#[derive(Clone)]
pub(crate) struct InternalResponse(Rc<RefCell<Internal>>);

struct Internal {
    url: ServoUrl,
    redirected: bool,
    status: HttpStatus,
    headers: HeaderMap,
    body: Vec<Bytes>,
    /// Whether all of the body came, once there is no more to come.
    end: Option<bool>,
    listeners: Vec<Listener>,
}

fn last_piece(is_whole: bool) -> CustomResponse {
    if is_whole {
        CustomResponse::End
    } else {
        CustomResponse::Error
    }
}

impl InternalResponse {
    pub(crate) fn new(metadata: Metadata) -> Self {
        InternalResponse(Rc::new(RefCell::new(Internal {
            url: metadata.final_url,
            redirected: metadata.redirected,
            status: metadata.status,
            headers: metadata
                .headers
                .map(|headers| headers.into_inner())
                .unwrap_or_default(),
            body: vec![],
            end: None,
            listeners: vec![],
        })))
    }

    pub(crate) fn from_cache(head: CustomResponseHead, url: ServoUrl, body: Bytes) -> Self {
        InternalResponse(Rc::new(RefCell::new(Internal {
            url,
            redirected: head.redirected,
            status: head.status,
            headers: head.headers,
            body: vec![body],
            end: Some(true),
            listeners: vec![],
        })))
    }

    pub(crate) fn head(&self, response_type: ResponseType) -> CustomResponseHead {
        let internal = self.0.borrow();
        CustomResponseHead {
            response_type,
            url: Some(internal.url.clone()),
            redirected: internal.redirected,
            status: internal.status.clone(),
            headers: internal.headers.clone(),
        }
    }

    pub(crate) fn chunk(&self, cx: &mut JSContext, chunk: Bytes) {
        let mut internal = self.0.borrow_mut();
        for listener in &mut internal.listeners {
            listener(cx, CustomResponse::Chunk(chunk.to_vec()));
        }
        internal.body.push(chunk);
    }

    pub(crate) fn end(&self, cx: &mut JSContext, is_whole: bool) {
        let mut internal = self.0.borrow_mut();
        internal.end.get_or_insert(is_whole);
        let listeners = std::mem::take(&mut internal.listeners);
        drop(internal);
        for mut listener in listeners {
            listener(cx, last_piece(is_whole));
        }
    }

    /// Gives the body, what is here and then what comes, and at last the end of it.
    pub(crate) fn on_body(&self, cx: &mut JSContext, mut listener: Listener) {
        let mut internal = self.0.borrow_mut();
        for chunk in &internal.body {
            listener(cx, CustomResponse::Chunk(chunk.to_vec()));
        }
        match internal.end {
            Some(is_whole) => {
                drop(internal);
                listener(cx, last_piece(is_whole));
            },
            None => internal.listeners.push(listener),
        }
    }
}

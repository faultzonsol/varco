/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: the SVG files an inline `<svg>` takes elements from
//! (`<use href="/icons.svg#home">`), as sites with one file for all their
//! icons do. Each file is fetched once per document, from the document's own
//! origin only as in the other browsers, and kept as text: what a `<use>`
//! names goes into the copy of the `<svg>` drawn by resvg
//! ([`SVGSVGElement`]'s `references`).

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;

use bytes::Bytes;
use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::request::{CredentialsMode, Destination, RequestBuilder, RequestId, RequestMode};
use net_traits::{FetchMetadata, NetworkError, ResourceFetchTiming};
use resvg::usvg::roxmltree;
use servo_url::ServoUrl;

use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::refcounted::Trusted;
use crate::dom::csp::{GlobalCspReporting, Violation};
use crate::dom::document::Document;
use crate::dom::globalscope::GlobalScope;
use crate::dom::iterators::ShadowIncluding;
use crate::dom::node::{Node, NodeTraits};
use crate::dom::performance::performanceresourcetiming::InitiatorType;
use crate::dom::svg::svgsvgelement::SVGSVGElement;
use crate::fetch::fetch::RequestWithGlobalScope;
use crate::fetch::network_listener::{self, FetchResponseListener, ResourceTimingListener};

/// The files of a document: `None` while one loads, and for good when it
/// could not be had.
pub(crate) type ExternalSvgs = HashMap<ServoUrl, Option<Rc<ExternalSvg>>>;

/// The places an id is written after, and where it ends.
const REFERENCES: [&str; 6] = [
    "href=\"#",
    "href='#",
    "url(#",
    "url('#",
    "url(\"#",
    "url(&quot;#",
];

pub(crate) struct ExternalSvg {
    text: String,
    /// Where each element with an id is in the text.
    elements: HashMap<String, Range<usize>>,
    /// What the ids of this file start with in a copy, so that they are not
    /// taken for the page's.
    prefix: String,
}

impl ExternalSvg {
    fn parse(text: String, number: usize) -> Option<Self> {
        let options = roxmltree::ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        };
        let mut elements = HashMap::new();
        {
            let document = roxmltree::Document::parse_with_options(&text, options).ok()?;
            if document.root_element().tag_name().name() != "svg" {
                return None;
            }
            for node in document.descendants().filter(|node| node.is_element()) {
                if let Some(id) = node.attribute("id") {
                    elements.entry(id.to_owned()).or_insert(node.range());
                }
            }
        }
        Some(Self {
            text,
            elements,
            prefix: format!("file{number}-"),
        })
    }

    /// The id that the file's `id` has in a copy.
    pub(crate) fn id_in_copy(&self, id: &str) -> String {
        format!("{}{id}", self.prefix)
    }

    /// The XML of the element `id` and of those it refers to, less what
    /// `have` says the copy holds already.
    pub(crate) fn element(&self, id: &str, have: &mut HashSet<String>) -> String {
        let mut xml = String::new();
        let mut wanted = vec![id.to_owned()];
        while let Some(id) = wanted.pop() {
            let Some(range) = self.elements.get(&id) else {
                continue;
            };
            if have.insert(self.id_in_copy(&id)) {
                self.write(&self.text[range.clone()], &mut xml, &mut wanted);
            }
        }
        xml
    }

    /// `source` with its ids renamed; those it refers to go to `wanted`.
    fn write(&self, source: &str, xml: &mut String, wanted: &mut Vec<String>) {
        let mut copied = 0;
        for (at, _) in source.match_indices(['#', '=']) {
            let (before, after) = source.split_at(at + 1);
            let at = if REFERENCES.iter().any(|start| before.ends_with(start)) {
                let end = after.find(['"', '\'', ')', '&']).unwrap_or(after.len());
                wanted.push(after[..end].to_owned());
                at + 1
            } else if before
                .strip_suffix("id=")
                .is_some_and(|before| before.ends_with(char::is_whitespace)) &&
                after.starts_with(['"', '\''])
            {
                at + 2
            } else {
                continue;
            };
            xml.push_str(&source[copied..at]);
            xml.push_str(&self.prefix);
            copied = at;
        }
        xml.push_str(&source[copied..]);
    }
}

/// The file at `url`, asked for the first time it is needed.
pub(crate) fn external_svg(document: &Document, url: &ServoUrl) -> Option<Rc<ExternalSvg>> {
    if let Some(known) = document.external_svgs().borrow().get(url) {
        return known.clone();
    }
    document
        .external_svgs()
        .borrow_mut()
        .insert(url.clone(), None);
    let global = document.owner_global();
    let request = RequestBuilder::new(
        Some(document.webview_id()),
        UrlWithBlobClaim::from_url_without_having_claimed_blob(url.clone()),
        global.get_referrer(),
    )
    .destination(Destination::Image)
    .mode(RequestMode::SameOrigin)
    .credentials_mode(CredentialsMode::CredentialsSameOrigin)
    .with_global_scope(&global);
    document.fetch_background(
        request,
        ExternalSvgFetch {
            document: Trusted::new(document),
            url: url.clone(),
            body: Vec::new(),
            successful: false,
        },
    );
    None
}

struct ExternalSvgFetch {
    document: Trusted<Document>,
    url: ServoUrl,
    body: Vec<u8>,
    successful: bool,
}

impl FetchResponseListener for ExternalSvgFetch {
    fn process_request_body(&mut self, _: &GlobalScope, _: RequestId) {}

    fn process_response(
        &mut self,
        _: &mut js::context::JSContext,
        _: &GlobalScope,
        _: RequestId,
        metadata: Result<FetchMetadata, NetworkError>,
    ) {
        self.successful = metadata.is_ok_and(|metadata| metadata.metadata().status.is_success());
    }

    fn process_response_chunk(
        &mut self,
        _: &mut js::context::JSContext,
        _: &GlobalScope,
        _: RequestId,
        chunk: Bytes,
    ) {
        self.body.extend_from_slice(&chunk);
    }

    fn process_response_eof(
        mut self,
        cx: &mut js::context::JSContext,
        global: &GlobalScope,
        _: RequestId,
        response: Result<(), NetworkError>,
        timing: ResourceFetchTiming,
    ) {
        network_listener::submit_timing(cx, global, &self, &response, &timing);
        if !self.successful || response.is_err() {
            return;
        }
        let document = self.document.root();
        let number = document.external_svgs().borrow().len();
        let Some(file) = String::from_utf8(std::mem::take(&mut self.body))
            .ok()
            .and_then(|text| ExternalSvg::parse(text, number))
        else {
            return;
        };
        document
            .external_svgs()
            .borrow_mut()
            .insert(self.url.clone(), Some(Rc::new(file)));
        for node in document
            .upcast::<Node>()
            .traverse_preorder(ShadowIncluding::Yes)
        {
            if let Some(svg) = node.downcast::<SVGSVGElement>() {
                svg.external_svg_loaded(cx.no_gc(), &self.url);
            }
        }
    }

    fn process_csp_violations(
        &mut self,
        cx: &mut js::context::JSContext,
        global: &GlobalScope,
        _: RequestId,
        violations: Vec<Violation>,
    ) {
        global.report_csp_violations(cx, violations, None, None);
    }
}

impl ResourceTimingListener for ExternalSvgFetch {
    fn resource_timing_information(&self) -> (InitiatorType, ServoUrl) {
        (InitiatorType::LocalName("use".into()), self.url.clone())
    }
}

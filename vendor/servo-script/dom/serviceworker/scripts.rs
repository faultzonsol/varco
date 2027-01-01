/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */


//! local patch: the scripts of a service worker. They come from the network once, when it is
//! installed. After that it runs from these, with the network or without.

use std::collections::BTreeMap;
use std::sync::Arc;

use encoding_rs::UTF_8;
use headers::{HeaderMapExt, ReferrerPolicy as ReferrerPolicyHeader};
use http::{HeaderMap, HeaderName, HeaderValue};
use hyper_serde::Serde;
use mime::Mime;
use net_traits::blob_url_store::UrlWithBlobClaim;
use net_traits::policy_container::PolicyContainer;
use net_traits::request::{
    CacheMode, CredentialsMode, Destination, RedirectMode, Referrer, RequestBuilder, RequestMode,
    ServiceWorkersMode,
};
use net_traits::{
    CoreResourceMsg, FetchChannels, FetchResponseMsg, Metadata, ResourceThreads,
};
use pixels::CorsStatus;
use serde::{Deserialize, Serialize};
use servo_base::generic_channel::GenericCallback;
use servo_base::id::PipelineId;
use servo_constellation_traits::{JobError, UpdateViaCache};
use servo_url::ServoUrl;

use crate::dom::csp::parse_csp_list_from_metadata;
use crate::dom::htmlscriptelement::SCRIPT_JS_MIMES;

/// The headers of the script that are the worker's too.
const KEPT_HEADERS: [&str; 3] = [
    "content-security-policy",
    "content-security-policy-report-only",
    "referrer-policy",
];

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub(crate) struct ImportedScript {
    pub(crate) source: String,
    pub(crate) muted_errors: bool,
}

/// <https://w3c.github.io/ServiceWorker/#dfn-script-resource-map>
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub(crate) struct Scripts {
    pub(crate) source: String,
    headers: Vec<(String, String)>,
    pub(crate) imported: BTreeMap<ServoUrl, ImportedScript>,
    /// The worker is installed, and imports nothing that is not here.
    #[serde(skip)]
    pub(crate) is_complete: bool,
}

impl Scripts {
    pub(super) fn are_the_same(&self, new: &Scripts) -> bool {
        self.source == new.source && self.imported == new.imported
    }

    pub(super) fn policy_container(&self) -> PolicyContainer {
        let headers: HeaderMap = self
            .headers
            .iter()
            .filter_map(|(name, value)| {
                Some((
                    HeaderName::from_bytes(name.as_bytes()).ok()?,
                    HeaderValue::from_str(value).ok()?,
                ))
            })
            .collect();
        let mut container = PolicyContainer::default();
        container.set_referrer_policy(headers.typed_get::<ReferrerPolicyHeader>().into());
        // (`'self'` is the worker's own origin, which is always its script's.)
        container.set_csp_list(parse_csp_list_from_metadata(&Some(Serde(headers))), None);
        container
    }
}

fn load(
    request: RequestBuilder,
    resource_threads: &ResourceThreads,
) -> Option<(Metadata, Vec<u8>, bool)> {
    let (sender, receiver) = GenericCallback::new_blocking().ok()?;
    resource_threads
        .core_thread
        .send(CoreResourceMsg::Fetch(
            request,
            FetchChannels::ResponseMsg(sender),
        ))
        .ok()?;
    let mut bytes = vec![];
    let mut response = None;
    loop {
        match receiver.recv().ok()? {
            FetchResponseMsg::ProcessResponse(_, Ok(metadata)) => {
                let muted_errors = metadata.cors_status() == CorsStatus::Unsafe;
                response = Some((Metadata::from(metadata), muted_errors));
            },
            FetchResponseMsg::ProcessResponseChunk(_, data) => bytes.extend_from_slice(&data),
            FetchResponseMsg::ProcessResponseEOF(_, Ok(_), _) => {
                let (metadata, muted_errors) = response?;
                return Some((metadata, bytes, muted_errors));
            },
            FetchResponseMsg::ProcessResponse(_, Err(_)) |
            FetchResponseMsg::ProcessResponseEOF(_, Err(_), _) => return None,
            _ => {},
        }
    }
}

fn is_script(metadata: &Metadata) -> bool {
    metadata.content_type.clone().is_some_and(|content_type| {
        let mime: Mime = content_type.into_inner().into();
        SCRIPT_JS_MIMES.contains(&mime.essence_str())
    })
}

fn decode(bytes: &[u8]) -> String {
    UTF_8.decode_with_bom_removal(bytes).0.into_owned()
}

/// The steps of <https://w3c.github.io/ServiceWorker/#update> that fetch the script. Of one that
/// is there already they fetch those that it imports too, to see if they changed.
pub(super) fn fetch_scripts(
    resource_threads: &ResourceThreads,
    pipeline: PipelineId,
    script_url: &ServoUrl,
    scope: &ServoUrl,
    referrer: ServoUrl,
    update_via_cache: UpdateViaCache,
    known: Option<&Scripts>,
) -> Result<Scripts, JobError> {
    let request = |url: ServoUrl, asks_the_server: bool| {
        let url = UrlWithBlobClaim::for_url(url).map_err(|_| JobError::TypeError)?;
        Ok(
            RequestBuilder::new(None, url, Referrer::ReferrerUrl(referrer.clone()))
                .pipeline_id(Some(pipeline))
                .origin(script_url.origin())
                .policy_container(Arc::new(PolicyContainer::default()))
                .service_workers_mode(ServiceWorkersMode::None)
                .cache_mode(if asks_the_server && known.is_some() {
                    CacheMode::NoCache
                } else {
                    CacheMode::Default
                }),
        )
    };

    let mut headers = HeaderMap::new();
    headers.insert("Service-Worker", HeaderValue::from_static("script"));
    let main = request(script_url.clone(), update_via_cache != UpdateViaCache::All)?
        .destination(Destination::ServiceWorker)
        .mode(RequestMode::SameOrigin)
        .credentials_mode(CredentialsMode::CredentialsSameOrigin)
        .redirect_mode(RedirectMode::Error)
        .headers(headers);
    let (metadata, bytes, _) = load(main, resource_threads).ok_or(JobError::TypeError)?;
    if !metadata.status.is_success() {
        return Err(JobError::TypeError);
    }
    if !is_script(&metadata) {
        return Err(JobError::SecurityError);
    }

    let headers = metadata.headers.map(Serde::into_inner).unwrap_or_default();
    let text = |name: &str| Some(headers.get(name)?.to_str().ok()?.to_owned());
    let widest = script_url
        .join(text("service-worker-allowed").as_deref().unwrap_or("./"))
        .map_err(|_| JobError::SecurityError)?;
    if widest.origin() != script_url.origin() || !scope.path().starts_with(widest.path()) {
        return Err(JobError::SecurityError);
    }

    let mut scripts = Scripts {
        source: decode(&bytes),
        headers: KEPT_HEADERS
            .iter()
            .filter_map(|name| Some((name.to_string(), text(name)?)))
            .collect(),
        ..Default::default()
    };
    for (url, old) in known.iter().flat_map(|known| &known.imported) {
        let imported = request(url.clone(), update_via_cache == UpdateViaCache::None)?
            .destination(Destination::Script)
            .mode(RequestMode::NoCors)
            .credentials_mode(CredentialsMode::Include);
        // One that cannot be had now stays as it is.
        let new = load(imported, resource_threads)
            .filter(|(metadata, ..)| metadata.status.is_success() && is_script(metadata))
            .map(|(_, bytes, muted_errors)| ImportedScript {
                source: decode(&bytes),
                muted_errors,
            })
            .unwrap_or_else(|| old.clone());
        scripts.imported.insert(url.clone(), new);
    }
    Ok(scripts)
}

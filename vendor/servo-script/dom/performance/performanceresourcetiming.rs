/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use dom_struct::dom_struct;
use js::context::JSContext;
use js::rust::MutableHandleValue;
use net_traits::ResourceFetchTiming;
use script_bindings::domstring::TracedDOMString;
use script_bindings::reflector::reflect_dom_object;
use servo_base::cross_process_instant::CrossProcessInstant;
use servo_url::ServoUrl;
use time::Duration;
use xml5ever::LocalName;

use super::performanceentry::{EntryType, PerformanceEntry};
use super::performanceservertiming::PerformanceServerTiming;
use crate::dom::bindings::codegen::Bindings::PerformanceBinding::DOMHighResTimeStamp;
use crate::dom::bindings::codegen::Bindings::PerformanceResourceTimingBinding::{
    PerformanceResourceTimingMethods, RenderBlockingStatusType,
};
use crate::dom::bindings::frozenarray::CachedFrozenArray;
use crate::dom::bindings::reflector::DomGlobal;
use crate::dom::bindings::root::{Dom, DomRoot};
use crate::dom::bindings::str::DOMString;
use crate::dom::document::Document;
use crate::dom::globalscope::GlobalScope;
// TODO UA may choose to limit how many resources are included as PerformanceResourceTiming objects
// recommended minimum is 150, can be changed by setResourceTimingBufferSize in performance
// https://w3c.github.io/resource-timing/#sec-extensions-performance-interface

// TODO Cross origin resources MUST BE INCLUDED as PerformanceResourceTiming objects
// https://w3c.github.io/resource-timing/#sec-cross-origin-resources

// TODO CSS
#[derive(Debug, JSTraceable, MallocSizeOf, PartialEq)]
pub(crate) enum InitiatorType {
    Beacon,
    Css,
    LocalName(#[no_trace] LocalName),
    Navigation,
    XMLHttpRequest,
    Fetch,
    Track,
    Other,
}

#[derive(JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
enum TimingSource {
    /// Resource timing entries keep the timing captured when the entry was
    /// created.
    Snapshot(#[no_trace] ResourceFetchTiming),
    /// Navigation timing entries read the timing live from their document.
    Document(Dom<Document>),
}

/// A borrowed timing source, used to construct an owned [`TimingSource`].
pub(super) enum TimingSourceRef<'a> {
    Snapshot(&'a ResourceFetchTiming),
    Document(&'a Document),
}

#[dom_struct]
pub(crate) struct PerformanceResourceTiming {
    entry: PerformanceEntry,
    initiator_type: InitiatorType,
    timing: TimingSource,
    server_timing: CachedFrozenArray,
}

impl PerformanceResourceTiming {
    pub(super) fn new_inherited(
        url: ServoUrl,
        initiator_type: InitiatorType,
        source: TimingSourceRef<'_>,
    ) -> PerformanceResourceTiming {
        let (entry_type, start_time) = match &source {
            TimingSourceRef::Snapshot(resource_timing) => {
                (EntryType::Resource, resource_timing.start_time)
            },
            TimingSourceRef::Document(_) => (EntryType::Navigation, None),
        };

        PerformanceResourceTiming {
            entry: PerformanceEntry::new_inherited(
                url.into(),
                entry_type,
                start_time,
                Duration::ZERO, // duration is calculated dynamically in PerformanceEntry::Duration
            ),
            initiator_type,
            server_timing: CachedFrozenArray::new(),
            timing: match source {
                TimingSourceRef::Snapshot(resource_timing) => {
                    TimingSource::Snapshot(resource_timing.as_another_page_sees_it())
                },
                TimingSourceRef::Document(document) => {
                    TimingSource::Document(Dom::from_ref(document))
                },
            },
        }
    }

    pub(crate) fn new(
        cx: &mut JSContext,
        global: &GlobalScope,
        url: ServoUrl,
        initiator_type: InitiatorType,
        resource_timing: &ResourceFetchTiming,
    ) -> DomRoot<PerformanceResourceTiming> {
        reflect_dom_object(
            cx,
            Box::new(PerformanceResourceTiming::new_inherited(
                url,
                initiator_type,
                TimingSourceRef::Snapshot(resource_timing),
            )),
            global,
        )
    }

    /// Convert an optional [`CrossProcessInstant`] to a [`DOMHighResTimeStamp`].
    /// `None` is converted to zero.
    pub(crate) fn to_dom_high_res_time_stamp(
        &self,
        cx: &mut JSContext,
        instant: Option<CrossProcessInstant>,
    ) -> DOMHighResTimeStamp {
        self.global()
            .performance(cx)
            .maybe_to_dom_high_res_time_stamp(instant)
    }

    /// Return a resource timing timestamp.
    fn to_dom_high_res_time_stamp_from_timing_source(
        &self,
        cx: &mut JSContext,
        live: impl FnOnce(&ResourceFetchTiming) -> Option<CrossProcessInstant>,
    ) -> DOMHighResTimeStamp {
        let instant = self.read(live).flatten();
        self.to_dom_high_res_time_stamp(cx, instant)
    }

    /// local patch.
    fn read<T>(&self, live: impl FnOnce(&ResourceFetchTiming) -> T) -> Option<T> {
        match &self.timing {
            TimingSource::Snapshot(resource_timing) => Some(live(resource_timing)),
            TimingSource::Document(document) => document.resource_fetch_timing().as_ref().map(live),
        }
    }

    /// local patch: what only a page the server allows to may read. A document may
    /// always read its own load.
    fn read_if_allowed<T: Default>(&self, live: impl FnOnce(&ResourceFetchTiming) -> T) -> T {
        let own = matches!(self.timing, TimingSource::Document(_));
        self.read(|timing| (own || timing.timing_check_passed).then(|| live(timing)))
            .flatten()
            .unwrap_or_default()
    }
}

// https://w3c.github.io/resource-timing/
impl PerformanceResourceTimingMethods<crate::DomTypeHolder> for PerformanceResourceTiming {
    /// <https://w3c.github.io/resource-timing/#dom-performanceresourcetiming-initiatortype>
    fn InitiatorType(&self) -> DOMString {
        match self.initiator_type {
            InitiatorType::Beacon => DOMString::from_static("beacon"),
            InitiatorType::Css => DOMString::from_static("css"),
            InitiatorType::LocalName(ref n) => TracedDOMString::from(n.clone()).root(),
            InitiatorType::Navigation => DOMString::from_static("navigation"),
            InitiatorType::XMLHttpRequest => DOMString::from_static("xmlhttprequest"),
            InitiatorType::Fetch => DOMString::from_static("fetch"),
            InitiatorType::Track => DOMString::from_static("track"),
            InitiatorType::Other => DOMString::from_static("other"),
        }
    }

    /// <https://w3c.github.io/resource-timing/#dom-performanceresourcetiming-deliverytype>
    /// local patch, as the next four.
    fn DeliveryType(&self) -> DOMString {
        match self.read_if_allowed(|timing| timing.cached) {
            true => DOMString::from_static("cache"),
            false => DOMString::new(),
        }
    }

    /// <https://w3c.github.io/resource-timing/#dom-performanceresourcetiming-finalresponseheadersstart>
    fn FinalResponseHeadersStart(&self, cx: &mut JSContext) -> DOMHighResTimeStamp {
        self.ResponseStart(cx)
    }

    /// <https://w3c.github.io/resource-timing/#dom-performanceresourcetiming-firstinterimresponsestart>
    fn FirstInterimResponseStart(&self) -> DOMHighResTimeStamp {
        DOMHighResTimeStamp::wrap(0.)
    }

    /// <https://w3c.github.io/resource-timing/#dom-performanceresourcetiming-renderblockingstatus>
    fn RenderBlockingStatus(&self) -> RenderBlockingStatusType {
        match self.read(|timing| timing.render_blocking) {
            Some(true) => RenderBlockingStatusType::Blocking,
            _ => RenderBlockingStatusType::Non_blocking,
        }
    }

    /// <https://w3c.github.io/server-timing/#dom-performanceresourcetiming-servertiming>
    fn ServerTiming(&self, cx: &mut JSContext, retval: MutableHandleValue) {
        let headers = self.read_if_allowed(|timing| timing.server_timing.clone());
        let metrics = PerformanceServerTiming::all_of(cx, &self.global(), &headers);
        self.server_timing.get_or_init(cx, || metrics, retval);
    }

    // https://w3c.github.io/resource-timing/#dom-performanceresourcetiming-nexthopprotocol
    // returns the ALPN protocol ID of the network protocol used to fetch the resource
    // when a proxy is configured
    fn NextHopProtocol(&self) -> DOMString {
        self.read_if_allowed(|timing| timing.next_hop_protocol.clone())
            .into()
    }

    /// <https://w3c.github.io/resource-timing/#dom-performanceresourcetiming-domainlookupstart>
    fn DomainLookupStart(&self, cx: &mut JSContext) -> DOMHighResTimeStamp {
        self.to_dom_high_res_time_stamp_from_timing_source(cx, |timing| timing.domain_lookup_start)
    }

    /// <https://w3c.github.io/resource-timing/#dom-performanceresourcetiming-domainlookupend>
    fn DomainLookupEnd(&self, cx: &mut JSContext) -> DOMHighResTimeStamp {
        // local patch: the lookup is part of the connection here, and has no length
        // of its own.
        self.to_dom_high_res_time_stamp_from_timing_source(cx, |timing| timing.domain_lookup_start)
    }

    /// <https://w3c.github.io/resource-timing/#dom-performanceresourcetiming-secureconnectionstart>
    fn SecureConnectionStart(&self, cx: &mut JSContext) -> DOMHighResTimeStamp {
        self.to_dom_high_res_time_stamp_from_timing_source(cx, |timing| {
            timing.secure_connection_start
        })
    }

    /// <https://w3c.github.io/resource-timing/#dom-performanceresourcetiming-transfersize>
    fn TransferSize(&self) -> u64 {
        // local patch: 300 stands for the headers, as the standard has it.
        self.read_if_allowed(|timing| match timing.next_hop_protocol.is_empty() {
            true => 0,
            false if timing.cached => 300,
            false => timing.encoded_body_size + 300,
        })
    }

    /// <https://w3c.github.io/resource-timing/#dom-performanceresourcetiming-encodedbodysize>
    fn EncodedBodySize(&self) -> u64 {
        self.read_if_allowed(|timing| timing.encoded_body_size)
    }

    /// <https://w3c.github.io/resource-timing/#dom-performanceresourcetiming-decodedbodysize>
    fn DecodedBodySize(&self) -> u64 {
        self.read_if_allowed(|timing| timing.decoded_body_size)
    }

    /// <https://w3c.github.io/resource-timing/#dom-performanceresourcetiming-responsestatus>
    fn ResponseStatus(&self) -> u16 {
        self.read(|timing| timing.response_status)
            .unwrap_or_default()
    }

    /// <https://w3c.github.io/resource-timing/#dom-performanceresourcetiming-contenttype>
    fn ContentType(&self) -> DOMString {
        self.read(|timing| timing.content_type.clone())
            .unwrap_or_default()
            .into()
    }

    /// <https://w3c.github.io/resource-timing/#dom-performanceresourcetiming-requeststart>
    fn RequestStart(&self, cx: &mut JSContext) -> DOMHighResTimeStamp {
        self.to_dom_high_res_time_stamp_from_timing_source(cx, |timing| timing.request_start)
    }

    /// <https://w3c.github.io/resource-timing/#dom-performanceresourcetiming-redirectstart>
    fn RedirectStart(&self, cx: &mut JSContext) -> DOMHighResTimeStamp {
        self.to_dom_high_res_time_stamp_from_timing_source(cx, |timing| timing.redirect_start)
    }

    /// <https://w3c.github.io/resource-timing/#dom-performanceresourcetiming-redirectend>
    fn RedirectEnd(&self, cx: &mut JSContext) -> DOMHighResTimeStamp {
        self.to_dom_high_res_time_stamp_from_timing_source(cx, |timing| timing.redirect_end)
    }

    /// <https://w3c.github.io/resource-timing/#dom-performanceresourcetiming-responsestart>
    fn ResponseStart(&self, cx: &mut JSContext) -> DOMHighResTimeStamp {
        self.to_dom_high_res_time_stamp_from_timing_source(cx, |timing| timing.response_start)
    }

    /// <https://w3c.github.io/resource-timing/#dom-performanceresourcetiming-fetchstart>
    fn FetchStart(&self, cx: &mut JSContext) -> DOMHighResTimeStamp {
        self.to_dom_high_res_time_stamp_from_timing_source(cx, |timing| timing.fetch_start)
    }

    /// <https://w3c.github.io/resource-timing/#dom-performanceresourcetiming-connectstart>
    fn ConnectStart(&self, cx: &mut JSContext) -> DOMHighResTimeStamp {
        self.to_dom_high_res_time_stamp_from_timing_source(cx, |timing| timing.connect_start)
    }

    /// <https://w3c.github.io/resource-timing/#dom-performanceresourcetiming-connectend>
    fn ConnectEnd(&self, cx: &mut JSContext) -> DOMHighResTimeStamp {
        self.to_dom_high_res_time_stamp_from_timing_source(cx, |timing| timing.connect_end)
    }

    /// <https://w3c.github.io/resource-timing/#dom-performanceresourcetiming-responseend>
    fn ResponseEnd(&self, cx: &mut JSContext) -> DOMHighResTimeStamp {
        self.to_dom_high_res_time_stamp_from_timing_source(cx, |timing| timing.response_end)
    }

    /// <https://w3c.github.io/resource-timing/#dom-performanceresourcetiming-workerstart>
    /// > The workerStart getter steps are to convert fetch timestamp for this’s timing
    /// > info’s final service worker start time and the relevant global object for this.
    fn WorkerStart(&self, cx: &mut JSContext) -> DOMHighResTimeStamp {
        self.to_dom_high_res_time_stamp_from_timing_source(cx, |timing| {
            timing.final_service_worker_start_time
        })
    }
}

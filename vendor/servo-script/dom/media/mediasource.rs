/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// local patch: Media Source Extensions. The page's side; the segments
// are read and kept by the crate media-source, which the player reads from.

use std::cell::Cell;
use std::ops::Range;
use std::sync::Arc;

use media_source::Source;
use dom_struct::dom_struct;
use js::context::JSContext;
use js::rust::HandleObject;
use script_bindings::cell::DomRefCell;
use script_bindings::interfaces::MediaSourceHelpers;
use script_bindings::num::Finite;
use script_bindings::reflector::reflect_dom_object_with_proto;
use stylo_atoms::Atom;

use crate::dom::bindings::codegen::Bindings::MediaSourceBinding::{
    EndOfStreamError, MediaSourceMethods, ReadyState,
};
use crate::dom::bindings::codegen::Bindings::SourceBufferListBinding::SourceBufferListMethods;
use crate::dom::bindings::error::{Error, ErrorResult, Fallible};
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::refcounted::Trusted;
use crate::dom::bindings::reflector::DomGlobal;
use crate::dom::bindings::root::{Dom, DomRoot, MutNullableDom};
use crate::dom::bindings::str::DOMString;
use crate::dom::eventtarget::EventTarget;
use crate::dom::html::htmlmediaelement::HTMLMediaElement;
use crate::dom::sourcebuffer::SourceBuffer;
use crate::dom::sourcebufferlist::SourceBufferList;
use crate::dom::window::Window;

/// Queues a task that fires the event at `target`.
pub(crate) fn queue_event(target: &EventTarget, name: Atom) {
    let this = Trusted::new(target);
    target
        .global()
        .task_manager()
        .media_element_task_source()
        .queue(task!(media_source_event: move |cx| {
            this.root().fire_event(cx, name);
        }));
}

/// The address `URL.createObjectURL()` gave for a `MediaSource`.
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
#[derive(JSTraceable, MallocSizeOf)]
pub(crate) struct MediaSourceUrl {
    url: String,
    source: Dom<MediaSource>,
}

impl MediaSourceUrl {
    pub(crate) fn new(url: String, source: &MediaSource) -> Self {
        Self {
            url,
            source: Dom::from_ref(source),
        }
    }

    pub(crate) fn is(&self, url: &str) -> bool {
        self.url == url
    }

    pub(crate) fn source(&self) -> DomRoot<MediaSource> {
        DomRoot::from_ref(&*self.source)
    }
}

/// <https://w3c.github.io/media-source/#mediasource>
#[dom_struct]
pub(crate) struct MediaSource {
    eventtarget: EventTarget,
    /// What the player reads: a new one each time an element is attached.
    #[ignore_malloc_size_of = "Shared with the player"]
    #[no_trace]
    source: DomRefCell<Arc<Source>>,
    ready_state: Cell<ReadyState>,
    duration: Cell<f64>,
    source_buffers: MutNullableDom<SourceBufferList>,
    active_source_buffers: MutNullableDom<SourceBufferList>,
    /// <https://w3c.github.io/media-source/#dfn-live-seekable-range>
    live_seekable: Cell<Option<(f64, f64)>>,
    element: MutNullableDom<HTMLMediaElement>,
}

impl MediaSource {
    pub(crate) fn source(&self) -> Arc<Source> {
        self.source.borrow().clone()
    }

    pub(crate) fn element(&self) -> Option<DomRoot<HTMLMediaElement>> {
        self.element.get()
    }

    pub(crate) fn is_open(&self) -> bool {
        self.ready_state.get() == ReadyState::Open
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.ready_state.get() == ReadyState::Closed
    }

    fn window(&self) -> DomRoot<Window> {
        DomRoot::from_ref(self.global().as_window())
    }

    /// <https://w3c.github.io/media-source/#mediasource-attach>
    pub(crate) fn attach(&self, element: &HTMLMediaElement) -> Arc<Source> {
        // local patch: the player is in the app's process.
        let source = Arc::new(Source::apart());
        *self.source.borrow_mut() = source.clone();
        self.element.set(Some(element));
        self.ready_state.set(ReadyState::Open);
        queue_event(self.upcast(), Atom::from("sourceopen"));
        source
    }

    /// <https://w3c.github.io/media-source/#mediasource-detach>
    pub(crate) fn detach(&self) {
        if self.is_closed() {
            return;
        }
        self.ready_state.set(ReadyState::Closed);
        self.duration.set(f64::NAN);
        self.element.set(None);
        if let Some(list) = self.active_source_buffers.get() {
            list.set(&[]);
        }
        if let Some(list) = self.source_buffers.get() {
            for buffer in list.all() {
                buffer.detach();
            }
            list.set(&[]);
        }
        self.source().close();
        queue_event(self.upcast(), Atom::from("sourceclose"));
    }

    /// A buffer is about to change after the end of the stream: it is open
    /// again.
    pub(crate) fn reopen(&self) {
        if self.ready_state.get() == ReadyState::Ended {
            self.ready_state.set(ReadyState::Open);
            self.source().set_ended(false);
            queue_event(self.upcast(), Atom::from("sourceopen"));
        }
    }

    /// What the element answers as `seekable`.
    /// <https://w3c.github.io/media-source/#htmlmediaelement-extensions>
    pub(crate) fn seekable(&self) -> Option<Range<f64>> {
        let duration = self.duration.get();
        if duration.is_nan() {
            return None;
        }
        if duration.is_finite() {
            return Some(0.0..duration);
        }
        let buffered = self.source().buffered();
        let end = buffered.last().map(|range| range.end);
        match self.live_seekable.get() {
            Some((start, live_end)) => {
                let first = buffered.first().map_or(start, |range| range.start);
                Some(start.min(first)..live_end.max(end.unwrap_or(0.0)))
            },
            None => end.map(|end| 0.0..end),
        }
    }

    pub(crate) fn current_duration(&self) -> f64 {
        self.duration.get()
    }

    /// <https://w3c.github.io/media-source/#duration-change-algorithm>
    pub(crate) fn change_duration(&self, duration: f64) -> ErrorResult {
        if self.duration.get() == duration {
            return Ok(());
        }
        let source = self.source();
        let (end, last_start) = source.highest();
        if duration < last_start {
            return Err(Error::InvalidState(Some(
                "There are frames after that time: remove them first".into(),
            )));
        }
        let duration = duration.max(end);
        self.duration.set(duration);
        source.set_duration(duration.is_finite().then_some(duration));
        if let Some(element) = self.element() {
            element.media_source_duration_changed(duration);
        }
        Ok(())
    }

    /// <https://w3c.github.io/media-source/#end-of-stream-algorithm>
    pub(crate) fn end(&self, cx: &mut JSContext, error: Option<EndOfStreamError>) {
        self.ready_state.set(ReadyState::Ended);
        queue_event(self.upcast(), Atom::from("sourceended"));
        match error {
            None => {
                let source = self.source();
                source.set_ended(true);
                let _ = self.change_duration(source.highest().0);
                self.data_changed(cx);
            },
            Some(error) => {
                if let Some(element) = self.element() {
                    element.media_source_failed(cx, error == EndOfStreamError::Network);
                }
            },
        }
    }

    /// After an initialization segment: which buffers are played.
    pub(crate) fn update_active(&self, cx: &mut JSContext) {
        let source = self.source();
        let active: Vec<_> = self
            .SourceBuffers(cx)
            .all()
            .into_iter()
            .filter(|buffer| source.is_active(buffer.id()))
            .collect();
        let list = self.ActiveSourceBuffers(cx);
        if active.len() as u32 != list.Length() || active.iter().any(|b| !list.contains(b)) {
            list.set(&active);
        }
    }

    /// The buffers have more or less than before.
    pub(crate) fn data_changed(&self, cx: &mut JSContext) {
        if let Some(element) = self.element() {
            element.media_source_changed(cx);
        }
    }

    fn any_updating(&self) -> bool {
        self.source_buffers
            .get()
            .is_some_and(|list| list.all().iter().any(|buffer| buffer.is_updating()))
    }

    fn must_be_open(&self) -> ErrorResult {
        if self.is_open() {
            return Ok(());
        }
        Err(Error::InvalidState(Some(
            "The MediaSource is not open".into(),
        )))
    }

    fn must_not_be_updating(&self) -> ErrorResult {
        if self.any_updating() {
            return Err(Error::InvalidState(Some(
                "A SourceBuffer is still updating".into(),
            )));
        }
        Ok(())
    }
}

impl MediaSourceMethods<crate::DomTypeHolder> for MediaSource {
    /// <https://w3c.github.io/media-source/#dom-mediasource-constructor>
    fn Constructor(
        cx: &mut JSContext,
        window: &Window,
        proto: Option<HandleObject>,
    ) -> DomRoot<MediaSource> {
        reflect_dom_object_with_proto(
            cx,
            Box::new(MediaSource {
                eventtarget: EventTarget::new_inherited(),
                source: Default::default(),
                ready_state: Cell::new(ReadyState::Closed),
                duration: Cell::new(f64::NAN),
                source_buffers: Default::default(),
                active_source_buffers: Default::default(),
                live_seekable: Default::default(),
                element: Default::default(),
            }),
            window,
            proto,
        )
    }

    /// <https://w3c.github.io/media-source/#dom-mediasource-sourcebuffers>
    fn SourceBuffers(&self, cx: &mut JSContext) -> DomRoot<SourceBufferList> {
        self.source_buffers
            .or_init(|| SourceBufferList::new(cx, &self.window()))
    }

    /// <https://w3c.github.io/media-source/#dom-mediasource-activesourcebuffers>
    fn ActiveSourceBuffers(&self, cx: &mut JSContext) -> DomRoot<SourceBufferList> {
        self.active_source_buffers
            .or_init(|| SourceBufferList::new(cx, &self.window()))
    }

    /// <https://w3c.github.io/media-source/#dom-mediasource-readystate>
    fn ReadyState(&self) -> ReadyState {
        self.ready_state.get()
    }

    /// <https://w3c.github.io/media-source/#dom-mediasource-duration>
    fn Duration(&self) -> f64 {
        self.duration.get()
    }

    /// <https://w3c.github.io/media-source/#dom-mediasource-duration>
    fn SetDuration(&self, duration: f64) -> ErrorResult {
        if duration.is_nan() || duration < 0.0 {
            return Err(Error::Type(c"A duration is not negative".into()));
        }
        self.must_be_open()?;
        self.must_not_be_updating()?;
        self.change_duration(duration)
    }

    // https://w3c.github.io/media-source/#dom-mediasource-onsourceopen
    event_handler!(sourceopen, GetOnsourceopen, SetOnsourceopen);

    // https://w3c.github.io/media-source/#dom-mediasource-onsourceended
    event_handler!(sourceended, GetOnsourceended, SetOnsourceended);

    // https://w3c.github.io/media-source/#dom-mediasource-onsourceclose
    event_handler!(sourceclose, GetOnsourceclose, SetOnsourceclose);

    /// <https://w3c.github.io/media-source/#dom-mediasource-addsourcebuffer>
    fn AddSourceBuffer(
        &self,
        cx: &mut JSContext,
        type_: DOMString,
    ) -> Fallible<DomRoot<SourceBuffer>> {
        // Step 1. If type is an empty string then throw a TypeError.
        if type_.is_empty() {
            return Err(Error::Type(c"The type is empty".into()));
        }
        // Step 2. If type contains a MIME type that is not supported, then throw a
        // NotSupportedError.
        let Some(kind) = media_source::kind::parse(&type_.str()) else {
            return Err(Error::NotSupported(Some(format!(
                "{} is not played",
                &*type_.str()
            ))));
        };
        // Step 4. If the readyState is not "open", throw an InvalidStateError.
        self.must_be_open()?;
        // Step 3. If the user agent can't handle any more SourceBuffer objects (as for one after
        // the element knows its tracks), throw a QuotaExceededError.
        if self.element().is_some_and(|element| element.has_metadata()) {
            return Err(Error::QuotaExceeded {
                quota: None,
                requested: None,
            });
        }
        // Steps 5-9.
        let id = self.source().add(kind);
        let buffer = SourceBuffer::new(cx, &self.window(), self, id);
        let list = self.SourceBuffers(cx);
        let mut buffers = list.all();
        buffers.push(DomRoot::from_ref(&*buffer));
        list.set(&buffers);
        Ok(buffer)
    }

    /// <https://w3c.github.io/media-source/#dom-mediasource-removesourcebuffer>
    fn RemoveSourceBuffer(&self, cx: &mut JSContext, buffer: &SourceBuffer) -> ErrorResult {
        let list = self.SourceBuffers(cx);
        if !list.contains(buffer) {
            return Err(Error::NotFound(Some(
                "The SourceBuffer is not one of this MediaSource".into(),
            )));
        }
        buffer.detach();
        self.source().remove_buffer(buffer.id());
        let left: Vec<_> = list.all().into_iter().filter(|b| **b != *buffer).collect();
        list.set(&left);
        self.update_active(cx);
        self.data_changed(cx);
        Ok(())
    }

    /// <https://w3c.github.io/media-source/#dom-mediasource-endofstream>
    fn EndOfStream(&self, cx: &mut JSContext, error: Option<EndOfStreamError>) -> ErrorResult {
        self.must_be_open()?;
        self.must_not_be_updating()?;
        self.end(cx, error);
        Ok(())
    }

    /// <https://w3c.github.io/media-source/#dom-mediasource-setliveseekablerange>
    fn SetLiveSeekableRange(&self, start: Finite<f64>, end: Finite<f64>) -> ErrorResult {
        self.must_be_open()?;
        if *start < 0.0 || *start > *end {
            return Err(Error::Type(c"The range is not in order".into()));
        }
        self.live_seekable.set(Some((*start, *end)));
        Ok(())
    }

    /// <https://w3c.github.io/media-source/#dom-mediasource-clearliveseekablerange>
    fn ClearLiveSeekableRange(&self) -> ErrorResult {
        self.must_be_open()?;
        self.live_seekable.set(None);
        Ok(())
    }

    /// <https://w3c.github.io/media-source/#dom-mediasource-istypesupported>
    fn IsTypeSupported(_: &Window, type_: DOMString) -> bool {
        media_source::kind::parse(&type_.str()).is_some()
    }
}

impl MediaSourceHelpers for MediaSource {
    /// Only where the app has a player that takes it.
    fn is_enabled(_: &mut JSContext, _: HandleObject) -> bool {
        media_source::is_played()
    }
}

/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

// local patch: Media Source Extensions.

use std::cell::Cell;

use dom_struct::dom_struct;
use js::context::JSContext;
use script_bindings::num::Finite;
use script_bindings::reflector::reflect_dom_object;
use stylo_atoms::Atom;

use crate::dom::bindings::buffer_source::get_buffer_source_copy;
use crate::dom::bindings::codegen::Bindings::MediaSourceBinding::EndOfStreamError;
use crate::dom::bindings::codegen::Bindings::SourceBufferBinding::{
    AppendMode, SourceBufferMethods,
};
use crate::dom::bindings::codegen::UnionTypes::ArrayBufferViewOrArrayBuffer;
use crate::dom::bindings::error::{Error, ErrorResult, Fallible};
use crate::dom::bindings::inheritance::Castable;
use crate::dom::bindings::refcounted::Trusted;
use crate::dom::bindings::reflector::DomGlobal;
use crate::dom::bindings::root::{Dom, DomRoot};
use crate::dom::bindings::str::DOMString;
use crate::dom::eventtarget::EventTarget;
use crate::dom::mediasource::{MediaSource, queue_event};
use crate::dom::timeranges::{TimeRanges, TimeRangesContainer};
use crate::dom::window::Window;

/// <https://w3c.github.io/media-source/#sourcebuffer>
#[dom_struct]
pub(crate) struct SourceBuffer {
    eventtarget: EventTarget,
    media_source: Dom<MediaSource>,
    /// Its number in the player's source.
    id: u64,
    /// No longer in its `MediaSource`.
    removed: Cell<bool>,
    updating: Cell<bool>,
    /// The update under way is a `remove()`, which `abort()` can't stop.
    removing: Cell<bool>,
    /// Goes up when an update is given up: its task then does nothing.
    update: Cell<u32>,
    mode: Cell<AppendMode>,
    window_start: Cell<f64>,
    window_end: Cell<f64>,
}

impl SourceBuffer {
    pub(crate) fn new(
        cx: &mut JSContext,
        window: &Window,
        media_source: &MediaSource,
        id: u64,
    ) -> DomRoot<SourceBuffer> {
        reflect_dom_object(
            cx,
            Box::new(SourceBuffer {
                eventtarget: EventTarget::new_inherited(),
                media_source: Dom::from_ref(media_source),
                id,
                removed: Cell::new(false),
                updating: Cell::new(false),
                removing: Cell::new(false),
                update: Cell::new(0),
                mode: Cell::new(AppendMode::Segments),
                window_start: Cell::new(0.0),
                window_end: Cell::new(f64::INFINITY),
            }),
            window,
        )
    }

    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    pub(crate) fn is_updating(&self) -> bool {
        self.updating.get()
    }

    /// Out of its `MediaSource`: an update under way ends as an abort.
    pub(crate) fn detach(&self) {
        self.give_up_update();
        self.removed.set(true);
    }

    fn give_up_update(&self) {
        if self.updating.get() {
            self.update.set(self.update.get() + 1);
            self.updating.set(false);
            self.removing.set(false);
            queue_event(self.upcast(), Atom::from("abort"));
            queue_event(self.upcast(), Atom::from("updateend"));
        }
    }

    fn must_be_there(&self) -> ErrorResult {
        if self.removed.get() {
            return Err(Error::InvalidState(Some(
                "The SourceBuffer was removed from its MediaSource".into(),
            )));
        }
        Ok(())
    }

    /// Nearly every method starts so.
    fn must_be_free(&self) -> ErrorResult {
        self.must_be_there()?;
        if self.updating.get() {
            return Err(Error::InvalidState(Some(
                "The SourceBuffer is still updating".into(),
            )));
        }
        Ok(())
    }

    /// Starts an update; `work` runs in a task, unless it is given up before.
    fn start_update(&self, work: impl FnOnce(&SourceBuffer, &mut JSContext) -> bool + Send + 'static) {
        self.updating.set(true);
        queue_event(self.upcast(), Atom::from("updatestart"));
        let update = self.update.get();
        let this = Trusted::new(self);
        self.global()
            .task_manager()
            .media_element_task_source()
            .queue(task!(source_buffer_update: move |cx| {
                let this = this.root();
                if this.update.get() != update {
                    return;
                }
                let done = work(&this, cx);
                this.updating.set(false);
                this.removing.set(false);
                if done {
                    this.upcast::<EventTarget>().fire_event(cx, Atom::from("update"));
                }
                this.upcast::<EventTarget>().fire_event(cx, Atom::from("updateend"));
            }));
    }

    /// <https://w3c.github.io/media-source/#sourcebuffer-append-error>
    fn append_error(&self, cx: &mut JSContext, why: &str) {
        warn!("SourceBuffer: {why}");
        self.media_source.source().reset_parser(self.id);
        self.upcast::<EventTarget>()
            .fire_event(cx, atom!("error"));
        self.media_source.end(cx, Some(EndOfStreamError::Decode));
    }

    /// <https://w3c.github.io/media-source/#sourcebuffer-buffer-append>
    fn append(&self, cx: &mut JSContext, bytes: Vec<u8>) -> bool {
        let source = self.media_source.source();
        let said = match source.append(self.id, bytes) {
            Ok(said) => said,
            Err(why) => {
                self.append_error(cx, &why.0);
                return false;
            },
        };
        if let Some(duration) = said.duration {
            // <https://w3c.github.io/media-source/#sourcebuffer-init-segment-received>
            if self.media_source.current_duration().is_nan() {
                let _ = self
                    .media_source
                    .change_duration(duration.unwrap_or(f64::INFINITY));
            }
            self.media_source.update_active(cx);
            if source.is_ready() &&
                let Some(element) = self.media_source.element()
            {
                element.media_source_ready(cx, &source);
            }
        }
        // Frames past the end make the whole longer.
        let duration = self.media_source.current_duration();
        let (end, _) = source.highest();
        if end > duration {
            let _ = self.media_source.change_duration(end);
        }
        self.media_source.data_changed(cx);
        true
    }
}

impl SourceBufferMethods<crate::DomTypeHolder> for SourceBuffer {
    /// <https://w3c.github.io/media-source/#dom-sourcebuffer-mode>
    fn Mode(&self) -> AppendMode {
        self.mode.get()
    }

    /// <https://w3c.github.io/media-source/#dom-sourcebuffer-mode>
    fn SetMode(&self, mode: AppendMode) -> ErrorResult {
        self.must_be_free()?;
        self.media_source.reopen();
        self.media_source
            .source()
            .set_sequence(self.id, mode == AppendMode::Sequence);
        self.mode.set(mode);
        Ok(())
    }

    /// <https://w3c.github.io/media-source/#dom-sourcebuffer-updating>
    fn Updating(&self) -> bool {
        self.updating.get()
    }

    /// <https://w3c.github.io/media-source/#dom-sourcebuffer-buffered>
    fn GetBuffered(&self, cx: &mut JSContext) -> Fallible<DomRoot<TimeRanges>> {
        self.must_be_there()?;
        let mut ranges = TimeRangesContainer::default();
        for range in self.media_source.source().buffered_in(self.id) {
            let _ = ranges.add(range.start, range.end);
        }
        Ok(TimeRanges::new(cx, self.global().as_window(), ranges))
    }

    /// <https://w3c.github.io/media-source/#dom-sourcebuffer-timestampoffset>
    fn TimestampOffset(&self) -> Finite<f64> {
        Finite::wrap(self.media_source.source().offset(self.id))
    }

    /// <https://w3c.github.io/media-source/#dom-sourcebuffer-timestampoffset>
    fn SetTimestampOffset(&self, offset: Finite<f64>) -> ErrorResult {
        self.must_be_free()?;
        self.media_source.reopen();
        self.media_source.source().set_offset(self.id, *offset);
        Ok(())
    }

    /// <https://w3c.github.io/media-source/#dom-sourcebuffer-appendwindowstart>
    fn AppendWindowStart(&self) -> Finite<f64> {
        Finite::wrap(self.window_start.get())
    }

    /// <https://w3c.github.io/media-source/#dom-sourcebuffer-appendwindowstart>
    fn SetAppendWindowStart(&self, start: Finite<f64>) -> ErrorResult {
        self.must_be_free()?;
        if *start < 0.0 || *start >= self.window_end.get() {
            return Err(Error::Type(c"The append window starts after its end".into()));
        }
        self.window_start.set(*start);
        self.media_source
            .source()
            .set_window(self.id, *start, self.window_end.get());
        Ok(())
    }

    /// <https://w3c.github.io/media-source/#dom-sourcebuffer-appendwindowend>
    fn AppendWindowEnd(&self) -> f64 {
        self.window_end.get()
    }

    /// <https://w3c.github.io/media-source/#dom-sourcebuffer-appendwindowend>
    fn SetAppendWindowEnd(&self, end: f64) -> ErrorResult {
        self.must_be_free()?;
        if end.is_nan() || end <= self.window_start.get() {
            return Err(Error::Type(c"The append window ends before its start".into()));
        }
        self.window_end.set(end);
        self.media_source
            .source()
            .set_window(self.id, self.window_start.get(), end);
        Ok(())
    }

    // https://w3c.github.io/media-source/#dom-sourcebuffer-onupdatestart
    event_handler!(updatestart, GetOnupdatestart, SetOnupdatestart);

    // https://w3c.github.io/media-source/#dom-sourcebuffer-onupdate
    event_handler!(update, GetOnupdate, SetOnupdate);

    // https://w3c.github.io/media-source/#dom-sourcebuffer-onupdateend
    event_handler!(updateend, GetOnupdateend, SetOnupdateend);

    // https://w3c.github.io/media-source/#dom-sourcebuffer-onerror
    event_handler!(error, GetOnerror, SetOnerror);

    // https://w3c.github.io/media-source/#dom-sourcebuffer-onabort
    event_handler!(abort, GetOnabort, SetOnabort);

    /// <https://w3c.github.io/media-source/#dom-sourcebuffer-appendbuffer>
    fn AppendBuffer(&self, data: ArrayBufferViewOrArrayBuffer) -> ErrorResult {
        // <https://w3c.github.io/media-source/#sourcebuffer-prepare-append>
        self.must_be_free()?;
        let element = self.media_source.element();
        if element.as_ref().is_some_and(|element| element.has_error()) {
            return Err(Error::InvalidState(Some(
                "The media element is in error".into(),
            )));
        }
        self.media_source.reopen();
        let bytes = get_buffer_source_copy((&data).into());
        let position = element.map_or(0.0, |element| element.media_position());
        if !self
            .media_source
            .source()
            .make_room(self.id, bytes.len(), position)
        {
            return Err(Error::QuotaExceeded {
                quota: None,
                requested: None,
            });
        }
        self.start_update(move |this, cx| this.append(cx, bytes));
        Ok(())
    }

    /// <https://w3c.github.io/media-source/#dom-sourcebuffer-abort>
    fn Abort(&self) -> ErrorResult {
        self.must_be_there()?;
        if !self.media_source.is_open() {
            return Err(Error::InvalidState(Some(
                "The MediaSource is not open".into(),
            )));
        }
        if self.removing.get() {
            return Err(Error::InvalidState(Some(
                "A remove() can not be stopped".into(),
            )));
        }
        self.give_up_update();
        let source = self.media_source.source();
        source.reset_parser(self.id);
        self.window_start.set(0.0);
        self.window_end.set(f64::INFINITY);
        source.set_window(self.id, 0.0, f64::INFINITY);
        Ok(())
    }

    /// <https://w3c.github.io/media-source/#dom-sourcebuffer-changetype>
    fn ChangeType(&self, type_: DOMString) -> ErrorResult {
        if type_.is_empty() {
            return Err(Error::Type(c"The type is empty".into()));
        }
        self.must_be_free()?;
        let Some(kind) = media_source::kind::parse(&type_.str()) else {
            return Err(Error::NotSupported(Some(format!(
                "{} is not played",
                &*type_.str()
            ))));
        };
        self.media_source.reopen();
        let source = self.media_source.source();
        source.reset_parser(self.id);
        source.change_type(self.id, kind);
        Ok(())
    }

    /// <https://w3c.github.io/media-source/#dom-sourcebuffer-remove>
    fn Remove(&self, start: Finite<f64>, end: f64) -> ErrorResult {
        self.must_be_free()?;
        let duration = self.media_source.current_duration();
        if duration.is_nan() || *start < 0.0 || *start > duration {
            return Err(Error::Type(c"The start is not within the media".into()));
        }
        if end.is_nan() || end <= *start {
            return Err(Error::Type(c"The end is not after the start".into()));
        }
        self.media_source.reopen();
        self.removing.set(true);
        self.start_update(move |this, cx| {
            this.media_source.source().remove(this.id, *start, end);
            this.media_source.data_changed(cx);
            true
        });
        Ok(())
    }
}

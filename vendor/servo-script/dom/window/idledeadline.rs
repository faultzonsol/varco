/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: `requestIdleCallback`, what a page wants done when there is nothing
//! more urgent to do. The event loop ([`ScriptThread::handle_messages`]) asks each window for one
//! callback at a time, only when no message is waiting.
//!
//! [`ScriptThread::handle_messages`]: crate::event_loop::script_thread::ScriptThread

use std::cell::Cell;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

use dom_struct::dom_struct;
use js::context::JSContext;
use script_bindings::cell::DomRefCell;
use script_bindings::codegen::GenericBindings::IdleDeadlineBinding::IdleDeadlineMethods;
use script_bindings::codegen::GenericBindings::WindowBinding::WindowMethods;
use script_bindings::inheritance::Castable;
use script_bindings::num::Finite;
use script_bindings::reflector::{Reflector, reflect_dom_object};
use script_bindings::root::DomRoot;

use crate::dom::bindings::callback::{ExceptionHandling, RootedCallback, TracedCallback};
use crate::dom::bindings::codegen::Bindings::IdleDeadlineBinding::{
    IdleRequestCallback, IdleRequestOptions,
};
use crate::dom::bindings::str::DOMString;
use crate::dom::globalscope::GlobalScope;
use crate::dom::window::Window;

/// The longest an idle period lasts, so that a click that comes meanwhile does not wait.
/// <https://w3c.github.io/requestidlecallback/#why50>
const LONGEST_IDLE_PERIOD: Duration = Duration::from_millis(50);

/// How far apart the frames of a page that animates are taken to be.
const FRAME: Duration = Duration::from_millis(16);

/// <https://w3c.github.io/requestidlecallback/#the-idledeadline-interface>
#[dom_struct]
pub(crate) struct IdleDeadline {
    reflector_: Reflector,
    /// When the idle period ends: none if the callback runs because its timeout has passed.
    end: Option<Instant>,
}

impl IdleDeadline {
    fn new(cx: &mut JSContext, window: &Window, end: Option<Instant>) -> DomRoot<IdleDeadline> {
        reflect_dom_object(
            cx,
            Box::new(IdleDeadline {
                reflector_: Reflector::new(),
                end,
            }),
            window,
        )
    }
}

impl IdleDeadlineMethods<crate::DomTypeHolder> for IdleDeadline {
    /// <https://w3c.github.io/requestidlecallback/#dom-idledeadline-timeremaining>
    fn TimeRemaining(&self) -> Finite<f64> {
        let left = self.end.map_or(Duration::ZERO, |end| {
            end.saturating_duration_since(Instant::now())
        });
        // No finer than `performance.now()`.
        Finite::wrap((left.as_micros() / 100) as f64 / 10.)
    }

    /// <https://w3c.github.io/requestidlecallback/#dom-idledeadline-didtimeout>
    fn DidTimeout(&self) -> bool {
        self.end.is_none()
    }
}

#[derive(JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
struct IdleCallback {
    handle: u32,
    callback: TracedCallback<IdleRequestCallback>,
}

impl js::gc::Rootable for IdleCallback {}

/// What the event loop is to do about the idle callbacks of a window.
pub(crate) enum IdleWork {
    /// Nothing to run now.
    None,
    /// The callbacks it has are for the idle period that starts then.
    At(Instant),
    /// One callback has run.
    Done,
}

/// The idle callbacks of a window.
#[derive(Default, JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
pub(crate) struct IdleCallbacks {
    last_handle: Cell<u32>,
    /// The callbacks of the current idle period.
    /// <https://w3c.github.io/requestidlecallback/#dfn-list-of-runnable-idle-callbacks>
    runnable: DomRefCell<VecDeque<IdleCallback>>,
    /// Those asked for since it started, which wait for the next.
    /// <https://w3c.github.io/requestidlecallback/#dfn-list-of-idle-request-callbacks>
    requested: DomRefCell<VecDeque<IdleCallback>>,
    /// When the current idle period ends, or the last one ended.
    period_end: Cell<Option<Instant>>,
}

impl IdleCallbacks {
    pub(crate) fn is_empty(&self) -> bool {
        self.runnable.borrow().is_empty() && self.requested.borrow().is_empty()
    }

    /// <https://w3c.github.io/requestidlecallback/#the-requestidlecallback-method>
    pub(crate) fn request(
        &self,
        window: &Window,
        callback: RootedCallback<IdleRequestCallback>,
        options: &IdleRequestOptions,
    ) -> u32 {
        let handle = self.last_handle.get().wrapping_add(1);
        self.last_handle.set(handle);
        self.requested.borrow_mut().push_back(IdleCallback {
            handle,
            callback: callback.to_traced(),
        });

        if let Some(timeout) = options.timeout.filter(|timeout| *timeout > 0) {
            window.upcast::<GlobalScope>().run_steps_after_a_timeout(
                DOMString::from_static("requestIdleCallback"),
                timeout.into(),
                move |cx, global| {
                    let window = global.as_window();
                    window.idle_callbacks().run(cx, window, handle, None);
                },
            );
        }
        handle
    }

    /// <https://w3c.github.io/requestidlecallback/#the-cancelidlecallback-method>
    pub(crate) fn cancel(&self, handle: u32) {
        for list in [&self.runnable, &self.requested] {
            list.borrow_mut()
                .retain(|callback| callback.handle != handle);
        }
    }

    /// Run the next callback, if the window is in an idle period or one can start: only when
    /// the event loop has nothing else to do, with `next_timer` the time of the next timer.
    /// <https://w3c.github.io/requestidlecallback/#start-an-idle-period-algorithm>
    /// <https://w3c.github.io/requestidlecallback/#invoke-idle-callbacks-algorithm>
    pub(crate) fn run_next(
        &self,
        cx: &mut JSContext,
        window: &Window,
        next_timer: Option<Instant>,
    ) -> IdleWork {
        let now = Instant::now();
        let end = match self.period_end.get().filter(|end| *end > now) {
            Some(end) => end,
            None => {
                let mut end = now + LONGEST_IDLE_PERIOD;
                if let Some(next_timer) = next_timer {
                    end = end.min(next_timer);
                }
                let document = window.Document();
                if document.has_active_request_animation_frame_callbacks() {
                    let next_frame = document
                        .last_animation_frame()
                        .map(|last| last + FRAME)
                        .filter(|next| *next > now)
                        .unwrap_or(now + FRAME);
                    end = end.min(next_frame);
                }
                if end <= now {
                    return IdleWork::None;
                }
                self.period_end.set(Some(end));
                self.runnable
                    .borrow_mut()
                    .append(&mut self.requested.borrow_mut());
                end
            },
        };

        let next = self.runnable.borrow().front().map(|next| next.handle);
        match next {
            Some(handle) => {
                self.run(cx, window, handle, Some(end));
                IdleWork::Done
            },
            None if self.requested.borrow().is_empty() => IdleWork::None,
            None => IdleWork::At(end),
        }
    }

    /// Run a callback, if it has neither run nor been cancelled.
    /// <https://w3c.github.io/requestidlecallback/#invoke-idle-callback-timeout-algorithm>
    fn run(&self, cx: &mut JSContext, window: &Window, handle: u32, end: Option<Instant>) {
        rooted!(&in(cx) let callback = [&self.runnable, &self.requested].into_iter().find_map(|list| {
            let mut list = list.borrow_mut();
            let index = list.iter().position(|callback| callback.handle == handle)?;
            list.remove(index)
        }));
        if let Some(ref callback) = *callback {
            let deadline = IdleDeadline::new(cx, window, end);
            let _ = callback
                .callback
                .Call__(cx, &deadline, ExceptionHandling::Report);
        }
    }
}

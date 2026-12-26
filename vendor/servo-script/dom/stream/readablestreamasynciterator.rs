/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: `for await (const chunk of stream)`.

use std::cell::Cell;
use std::rc::Rc;

use dom_struct::dom_struct;
use js::context::JSContext;
use js::jsapi::Heap;
use js::jsval::{JSVal, ObjectValue, UndefinedValue};
use js::realm::CurrentRealm;
use js::rust::HandleValue as SafeHandleValue;
use script_bindings::cell::DomRefCell;
use script_bindings::reflector::{Reflector, reflect_dom_object};

use crate::dom::bindings::codegen::Bindings::ReadableStreamBinding::ReadableStreamAsyncIteratorMethods;
use crate::dom::bindings::codegen::Bindings::ReadableStreamDefaultReaderBinding::ReadableStreamReadResult;
use crate::dom::bindings::reflector::DomGlobal;
use crate::dom::bindings::root::{Dom, DomRoot};
use crate::dom::globalscope::GlobalScope;
use crate::dom::promise::{Promise, RootedPromise, TracedPromise};
use crate::dom::promisenativehandler::{Callback, PromiseNativeHandler};
use crate::dom::stream::readablestreamdefaultreader::{ReadRequest, ReadableStreamDefaultReader};
use crate::dom::stream::readablestreamgenericreader::ReadableStreamGenericReader;
use crate::realms::enter_auto_realm;

/// <https://streams.spec.whatwg.org/#rs-asynciterator>
#[dom_struct]
pub(crate) struct ReadableStreamAsyncIterator {
    reflector_: Reflector,
    reader: Dom<ReadableStreamDefaultReader>,
    prevent_cancel: bool,
    /// <https://webidl.spec.whatwg.org/#default-asynchronous-iterator-object-is-finished>
    finished: Cell<bool>,
    /// The last promise given to the page, which the next one waits for.
    /// <https://webidl.spec.whatwg.org/#default-asynchronous-iterator-object-ongoing-promise>
    ongoing: DomRefCell<Option<TracedPromise>>,
}

impl ReadableStreamAsyncIterator {
    /// <https://streams.spec.whatwg.org/#rs-asynciterator-asynchronous-iterator-initialization-steps>
    pub(crate) fn new(
        cx: &mut JSContext,
        global: &GlobalScope,
        reader: &ReadableStreamDefaultReader,
        prevent_cancel: bool,
    ) -> DomRoot<Self> {
        reflect_dom_object(
            cx,
            Box::new(Self {
                reflector_: Reflector::new(),
                reader: Dom::from_ref(reader),
                prevent_cancel,
                finished: Cell::new(false),
                ongoing: DomRefCell::new(None),
            }),
            global,
        )
    }

    /// The stream is closed or errored: no more is read, and it can be read by others.
    pub(crate) fn finish(&self, cx: &mut JSContext) {
        self.finished.set(true);
        self.reader.release(cx).expect("Nobody else has the reader");
    }

    /// `step` now, or after the promise given before it, whatever becomes of that one.
    fn in_turn(&self, cx: &mut JSContext, step: Step) -> RootedPromise {
        let global = self.global();
        let before = self.ongoing.borrow().as_ref().map(|ongoing| ongoing.root(cx));
        let promise = match before {
            None => step.run(cx, self),
            Some(before) => {
                let promise = Promise::new(cx, &global);
                let next = || {
                    Some(Box::new(NextStep {
                        iterator: Dom::from_ref(self),
                        step: step.clone(),
                        promise: promise.to_traced(),
                    }) as Box<dyn Callback>)
                };
                let handler = PromiseNativeHandler::new(cx, &global, next(), next());
                let mut realm = enter_auto_realm(cx, &*global);
                before.append_native_handler(&mut realm.current_realm(), &handler);
                promise
            },
        };
        *self.ongoing.borrow_mut() = Some(promise.to_traced());
        promise
    }
}

#[derive(Clone, JSTraceable, MallocSizeOf)]
enum Step {
    Next,
    Return(#[ignore_malloc_size_of = "mozjs"] Rc<Heap<JSVal>>),
}

impl Step {
    fn run(&self, cx: &mut JSContext, iterator: &ReadableStreamAsyncIterator) -> RootedPromise {
        let global = iterator.global();
        let promise = Promise::new(cx, &global);
        match self {
            Step::Next if iterator.finished.get() => settle(cx, &promise, None),
            // <https://streams.spec.whatwg.org/#ref-for-dfn-get-the-next-iteration-result>
            Step::Next => {
                rooted!(&in(cx) let request = ReadRequest::Iterate {
                    promise: promise.to_traced(),
                    iterator: Dom::from_ref(iterator),
                });
                iterator.reader.read(cx, &request);
            },
            // <https://streams.spec.whatwg.org/#ref-for-asynchronous-iterator-return>
            Step::Return(value) => {
                if iterator.finished.replace(true) {
                    settle(cx, &promise, Some(value));
                } else if iterator.prevent_cancel {
                    iterator.finish(cx);
                    settle(cx, &promise, Some(value));
                } else {
                    rooted!(&in(cx) let reason = value.get());
                    let cancelled = iterator.reader.generic_cancel(cx, &global, reason.handle());
                    iterator.finish(cx);
                    let handler = PromiseNativeHandler::new(
                        cx,
                        &global,
                        Some(Box::new(Cancelled {
                            promise: promise.to_traced(),
                            value: value.clone(),
                        })),
                        Some(Box::new(NotCancelled {
                            promise: promise.to_traced(),
                        })),
                    );
                    let mut realm = enter_auto_realm(cx, &*global);
                    cancelled.append_native_handler(&mut realm.current_realm(), &handler);
                }
            },
        }
        promise
    }
}

/// The end of the iteration: `{ value, done: true }`.
fn settle(cx: &mut JSContext, promise: &Promise, value: Option<&Rc<Heap<JSVal>>>) {
    promise.resolve_native(
        cx,
        &ReadableStreamReadResult {
            done: Some(true),
            value: Heap::boxed(value.map_or(UndefinedValue(), |value| value.get())),
        },
    );
}

#[derive(Clone, JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
struct NextStep {
    iterator: Dom<ReadableStreamAsyncIterator>,
    step: Step,
    promise: TracedPromise,
}

impl Callback for NextStep {
    fn callback(&self, cx: &mut CurrentRealm, _: SafeHandleValue) {
        let settled = self.step.run(cx, &self.iterator);
        let promise = self.promise.root(cx);
        rooted!(&in(cx) let settled = ObjectValue(settled.promise_obj().get()));
        promise.resolve(cx, settled.handle());
    }
}

#[derive(Clone, JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
struct Cancelled {
    promise: TracedPromise,
    #[ignore_malloc_size_of = "mozjs"]
    value: Rc<Heap<JSVal>>,
}

impl Callback for Cancelled {
    fn callback(&self, cx: &mut CurrentRealm, _: SafeHandleValue) {
        let promise = self.promise.root(cx);
        settle(cx, &promise, Some(&self.value));
    }
}

#[derive(Clone, JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
struct NotCancelled {
    promise: TracedPromise,
}

impl Callback for NotCancelled {
    fn callback(&self, cx: &mut CurrentRealm, error: SafeHandleValue) {
        let promise = self.promise.root(cx);
        promise.reject(cx, error);
    }
}

impl ReadableStreamAsyncIteratorMethods<crate::DomTypeHolder> for ReadableStreamAsyncIterator {
    /// <https://webidl.spec.whatwg.org/#es-asynchronous-iterator-prototype-object>
    fn Next(&self, cx: &mut JSContext) -> RootedPromise {
        self.in_turn(cx, Step::Next)
    }

    /// <https://webidl.spec.whatwg.org/#es-asynchronous-iterator-prototype-object>
    fn Return(&self, cx: &mut JSContext, value: SafeHandleValue) -> RootedPromise {
        self.in_turn(cx, Step::Return(Rc::from(Heap::boxed(value.get()))))
    }
}

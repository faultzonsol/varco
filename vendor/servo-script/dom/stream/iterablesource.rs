/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: what `ReadableStream.from()` takes its chunks from.
//!
//! <https://streams.spec.whatwg.org/#abstract-opdef-readablestreamfromiterable>

use std::rc::Rc;

use js::context::JSContext;
use js::jsapi::{HandleValueArray, Heap, IsCallable, JSObject, SymbolCode};
use js::jsid::SymbolId;
use js::jsval::{JSVal, UndefinedValue};
use js::realm::CurrentRealm;
use js::rust::wrappers2::{Call, GetWellKnownSymbol, JS_GetPropertyById};
use js::rust::{HandleValue, MutableHandleValue, ToBoolean};

use crate::dom::bindings::codegen::UnionTypes::ReadableStreamDefaultControllerOrReadableByteStreamController as Controller;
use crate::dom::bindings::conversions::get_property_jsval;
use crate::dom::bindings::error::{Error, Fallible};
use crate::dom::bindings::reflector::DomGlobal;
use crate::dom::bindings::root::Dom;
use crate::dom::globalscope::GlobalScope;
use crate::dom::promise::{Promise, RootedPromise, TracedPromise};
use crate::dom::promisenativehandler::{Callback, PromiseNativeHandler};
use crate::dom::stream::readablestreamdefaultcontroller::ReadableStreamDefaultController;
use crate::realms::enter_auto_realm;

/// <https://tc39.es/ecma262/#sec-iterator-records>
#[derive(Clone, JSTraceable, MallocSizeOf)]
pub(crate) struct IterableSource {
    #[ignore_malloc_size_of = "mozjs"]
    iterator: Rc<Heap<JSVal>>,
    #[ignore_malloc_size_of = "mozjs"]
    next: Rc<Heap<JSVal>>,
    /// One with `Symbol.asyncIterator`. What the others give is waited for, if it is a promise.
    is_async: bool,
}

fn not_an_object(what: &std::ffi::CStr) -> Error {
    Error::Type(what.to_owned())
}

#[expect(unsafe_code)]
fn call(
    cx: &mut JSContext,
    this: HandleValue,
    function: HandleValue,
    argument: Option<HandleValue>,
    result: MutableHandleValue,
) -> Fallible<()> {
    rooted_vec!(let mut arguments);
    arguments.extend(argument.map(|argument| argument.get()));
    let arguments = HandleValueArray::from(&arguments);
    if unsafe { Call(cx, this, function, &arguments, result) } {
        Ok(())
    } else {
        Err(Error::JSFailed)
    }
}

#[expect(unsafe_code)]
fn is_callable(value: JSVal) -> bool {
    value.is_object() && unsafe { IsCallable(value.to_object()) }
}

impl IterableSource {
    /// <https://tc39.es/ecma262/#sec-getiterator>, with the kind async.
    #[expect(unsafe_code)]
    pub(crate) fn new(cx: &mut JSContext, iterable: HandleValue) -> Fallible<Self> {
        if !iterable.is_object() {
            return Err(not_an_object(c"What a stream is made from must be an object that can be iterated."));
        }
        rooted!(&in(cx) let object: *mut JSObject = iterable.to_object());
        rooted!(&in(cx) let mut method = UndefinedValue());
        let mut is_async = true;
        for symbol in [SymbolCode::asyncIterator, SymbolCode::iterator] {
            is_async = symbol == SymbolCode::asyncIterator;
            rooted!(&in(cx) let id = SymbolId(unsafe { GetWellKnownSymbol(cx, symbol) }));
            if !unsafe { JS_GetPropertyById(cx, object.handle(), id.handle(), method.handle_mut()) } {
                return Err(Error::JSFailed);
            }
            if !method.is_null_or_undefined() {
                break;
            }
        }
        if !is_callable(method.get()) {
            return Err(not_an_object(c"What a stream is made from cannot be iterated."));
        }
        rooted!(&in(cx) let mut iterator = UndefinedValue());
        call(cx, iterable, method.handle(), None, iterator.handle_mut())?;
        if !iterator.is_object() {
            return Err(not_an_object(c"The iterator is not an object."));
        }
        rooted!(&in(cx) let object: *mut JSObject = iterator.to_object());
        rooted!(&in(cx) let mut next = UndefinedValue());
        get_property_jsval(cx, object.handle(), c"next", next.handle_mut())?;
        let source = Self {
            iterator: Rc::new(Heap::default()),
            next: Rc::new(Heap::default()),
            is_async,
        };
        source.iterator.set(iterator.get());
        source.next.set(next.get());
        Ok(source)
    }

    /// The pull algorithm: the next chunk.
    pub(crate) fn pull(
        &self,
        cx: &mut JSContext,
        global: &GlobalScope,
        controller: Controller,
    ) -> Fallible<RootedPromise> {
        let Controller::ReadableStreamDefaultController(controller) = controller else {
            unreachable!("A stream from an iterable has the default controller");
        };
        rooted!(&in(cx) let iterator = self.iterator.get());
        rooted!(&in(cx) let next = self.next.get());
        rooted!(&in(cx) let mut result = UndefinedValue());
        call(cx, iterator.handle(), next.handle(), None, result.handle_mut())?;
        let step = Pulled::Result {
            controller: Dom::from_ref(&*controller),
            is_async: self.is_async,
        };
        if self.is_async {
            Ok(after(cx, global, result.handle(), step))
        } else {
            let promise = Promise::new(cx, global);
            rooted!(&in(cx) let step = step);
            step.go_on(cx, global, result.handle(), &promise);
            Ok(promise)
        }
    }

    /// The cancel algorithm: the iterator is told that no more is wanted.
    pub(crate) fn cancel(
        &self,
        cx: &mut JSContext,
        global: &GlobalScope,
        reason: HandleValue,
    ) -> Fallible<RootedPromise> {
        rooted!(&in(cx) let iterator = self.iterator.get());
        rooted!(&in(cx) let object: *mut JSObject = iterator.to_object());
        rooted!(&in(cx) let mut method = UndefinedValue());
        get_property_jsval(cx, object.handle(), c"return", method.handle_mut())?;
        if method.is_null_or_undefined() {
            return Ok(Promise::new_resolved(cx, global, ()));
        }
        if !is_callable(method.get()) {
            return Err(not_an_object(c"The return of the iterator is not a function."));
        }
        rooted!(&in(cx) let mut result = UndefinedValue());
        call(cx, iterator.handle(), method.handle(), Some(reason), result.handle_mut())?;
        Ok(after(cx, global, result.handle(), Pulled::Returned))
    }
}

/// What comes after a promise of the iterator.
#[derive(Clone, JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
enum Pulled {
    /// `{ value, done }`.
    Result {
        controller: Dom<ReadableStreamDefaultController>,
        is_async: bool,
    },
    /// The chunk of an iterator that is not async.
    Value(Dom<ReadableStreamDefaultController>),
    /// What `return()` gave.
    Returned,
}

impl js::gc::Rootable for Pulled {}

/// The promise for what `step` does with what `value` becomes.
fn after(cx: &mut JSContext, global: &GlobalScope, value: HandleValue, step: Pulled) -> RootedPromise {
    let promise = Promise::new(cx, global);
    go_after(cx, global, value, step, &promise);
    promise
}

fn go_after(
    cx: &mut JSContext,
    global: &GlobalScope,
    value: HandleValue,
    step: Pulled,
    promise: &RootedPromise,
) {
    rooted!(&in(cx) let mut done = Some(Next { step, promise: promise.to_traced() }));
    rooted!(&in(cx) let mut failed = Some(Failed { promise: promise.to_traced() }));
    let before = Promise::resolve_or_wrap_promise(cx, value, global);
    let handler = PromiseNativeHandler::new(
        cx,
        global,
        done.take().map(|handler| Box::new(handler) as Box<dyn Callback>),
        failed.take().map(|handler| Box::new(handler) as Box<dyn Callback>),
    );
    let mut realm = enter_auto_realm(cx, global);
    before.append_native_handler(&mut realm.current_realm(), &handler);
}

impl Pulled {
    fn go_on(
        &self,
        cx: &mut JSContext,
        global: &GlobalScope,
        value: HandleValue,
        promise: &RootedPromise,
    ) {
        if let Err(error) = self.try_go_on(cx, global, value, promise) {
            promise.reject_error(cx, error);
        }
    }

    #[expect(unsafe_code)]
    fn try_go_on(
        &self,
        cx: &mut JSContext,
        global: &GlobalScope,
        value: HandleValue,
        promise: &RootedPromise,
    ) -> Fallible<()> {
        if let Pulled::Value(controller) = self {
            controller.enqueue(cx, value)?;
            promise.resolve_native(cx, &());
            return Ok(());
        }
        if !value.is_object() {
            return Err(not_an_object(c"What the iterator gave is not an object."));
        }
        let Pulled::Result { controller, is_async } = self else {
            promise.resolve_native(cx, &());
            return Ok(());
        };
        rooted!(&in(cx) let object: *mut JSObject = value.to_object());
        rooted!(&in(cx) let mut done = UndefinedValue());
        get_property_jsval(cx, object.handle(), c"done", done.handle_mut())?;
        if unsafe { ToBoolean(done.handle()) } {
            controller.close(cx);
            promise.resolve_native(cx, &());
            return Ok(());
        }
        rooted!(&in(cx) let mut chunk = UndefinedValue());
        get_property_jsval(cx, object.handle(), c"value", chunk.handle_mut())?;
        if *is_async {
            controller.enqueue(cx, chunk.handle())?;
            promise.resolve_native(cx, &());
        } else {
            go_after(cx, global, chunk.handle(), Pulled::Value(controller.clone()), promise);
        }
        Ok(())
    }
}

#[derive(Clone, JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
struct Next {
    step: Pulled,
    promise: TracedPromise,
}

impl js::gc::Rootable for Next {}

impl Callback for Next {
    fn callback(&self, cx: &mut CurrentRealm, value: HandleValue) {
        let promise = self.promise.root(cx);
        self.step.go_on(cx, &promise.global(), value, &promise);
    }
}

#[derive(Clone, JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
struct Failed {
    promise: TracedPromise,
}

impl js::gc::Rootable for Failed {}

impl Callback for Failed {
    fn callback(&self, cx: &mut CurrentRealm, error: HandleValue) {
        self.promise.reject(cx, error);
    }
}

/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::cell::Cell;

use dom_struct::dom_struct;
use js::context::JSContext;
use js::jsval::UndefinedValue;
use js::rust::HandleValue;
use script_bindings::callback::{ExceptionHandling, RootedCallback, TracedCallback};
use script_bindings::cell::DomRefCell;
use script_bindings::inheritance::Castable;
use script_bindings::js::JS_IsExceptionPending;
use script_bindings::reflector::{Reflector, reflect_dom_object};

use crate::dom::abortsignal::{AbortAlgorithm, AbortSignal};
use crate::dom::bindings::codegen::Bindings::AbortSignalBinding::AbortSignalMethods;
use crate::dom::bindings::codegen::Bindings::SchedulerBinding::{
    SchedulerMethods, SchedulerPostTaskCallback, SchedulerPostTaskOptions, TaskPriority,
};
use crate::dom::bindings::error::Error;
use crate::dom::bindings::refcounted::Trusted;
use crate::dom::bindings::reflector::DomGlobal;
use crate::dom::bindings::root::{Dom, DomRoot};
use crate::dom::bindings::str::DOMString;
use crate::dom::globalscope::GlobalScope;
use crate::dom::promise::{Promise, RootedPromise, TracedPromise};
use crate::dom::scheduler::tasksignal::TaskSignal;

/// What a task goes before: said once for all, or by a signal that may change it.
#[derive(Clone, JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
enum Priority {
    Fixed(TaskPriority),
    Signal(Dom<TaskSignal>),
}

impl Priority {
    fn now(&self) -> TaskPriority {
        match self {
            Priority::Fixed(priority) => *priority,
            Priority::Signal(signal) => signal.priority(),
        }
    }
}

/// <https://wicg.github.io/scheduling-apis/#scheduling-state>
#[derive(Clone, JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
struct State {
    priority: Priority,
    signal: Option<Dom<AbortSignal>>,
}

/// <https://wicg.github.io/scheduling-apis/#scheduler-task>
#[derive(JSTraceable, MallocSizeOf)]
#[cfg_attr(crown, crown::unrooted_must_root_lint::must_root)]
struct Task {
    id: u64,
    state: State,
    /// None for what goes on after `yield()`.
    callback: Option<TracedCallback<SchedulerPostTaskCallback>>,
    promise: TracedPromise,
    /// Whether its delay is over.
    ready: bool,
}

impl Task {
    /// What runs first has the lowest: what goes on before what begins.
    fn rank(&self) -> (u8, u64) {
        let priority = match self.state.priority.now() {
            TaskPriority::User_blocking => 0,
            TaskPriority::User_visible => 2,
            TaskPriority::Background => 4,
        };
        (priority + u8::from(self.callback.is_some()), self.id)
    }
}

/// <https://wicg.github.io/scheduling-apis/#scheduler>
#[dom_struct]
pub(crate) struct Scheduler {
    reflector_: Reflector,
    tasks: DomRefCell<Vec<Task>>,
    next: Cell<u64>,
    /// That of the task that is running, which `yield()` takes on.
    current: DomRefCell<Option<State>>,
}

#[cfg_attr(crown, expect(crown::unrooted_must_root))]
impl Scheduler {
    pub(crate) fn new(cx: &mut JSContext, global: &GlobalScope) -> DomRoot<Scheduler> {
        let scheduler = Scheduler {
            reflector_: Reflector::new(),
            tasks: Default::default(),
            next: Default::default(),
            current: Default::default(),
        };
        reflect_dom_object(cx, Box::new(scheduler), global)
    }

    /// Put a task among those that wait.
    fn schedule(
        &self,
        cx: &mut JSContext,
        state: State,
        callback: Option<TracedCallback<SchedulerPostTaskCallback>>,
        delay: u64,
    ) -> RootedPromise {
        let global = self.global();
        let promise = Promise::new(cx, &global);
        let id = self.next.get();
        self.next.set(id + 1);
        if let Some(signal) = &state.signal {
            if signal.aborted() {
                rooted!(&in(cx) let mut reason = UndefinedValue());
                signal.Reason(reason.handle_mut());
                promise.reject(cx, reason.handle());
                return promise;
            }
            signal.add(&AbortAlgorithm::ScheduledTask(Dom::from_ref(self), id));
        }
        self.tasks.borrow_mut().push(Task {
            id,
            state,
            callback,
            promise: promise.to_traced(),
            ready: delay == 0,
        });
        if delay == 0 {
            self.run_one_soon();
            return promise;
        }
        let scheduler = Trusted::new(self);
        global.run_steps_after_a_timeout(
            DOMString::from_static("scheduler-postTask"),
            i64::try_from(delay).unwrap_or(i64::MAX),
            move |_, _| {
                let scheduler = scheduler.root();
                let mut tasks = scheduler.tasks.borrow_mut();
                if let Some(task) = tasks.iter_mut().find(|task| task.id == id) {
                    task.ready = true;
                    drop(tasks);
                    scheduler.run_one_soon();
                }
            },
        );
        promise
    }

    /// Have the event loop run the first of those that wait by then, one for
    /// each that became ready.
    fn run_one_soon(&self) {
        let scheduler = Trusted::new(self);
        self.global()
            .task_manager()
            .dom_manipulation_task_source()
            .queue(task!(scheduler_run_one: move |cx| {
                scheduler.root().run_one(cx);
            }));
    }

    /// <https://wicg.github.io/scheduling-apis/#sec-scheduler-alg-select-next-task>
    fn run_one(&self, cx: &mut JSContext) {
        let (callback, promise) = {
            let mut tasks = self.tasks.borrow_mut();
            let first = tasks
                .iter()
                .enumerate()
                .filter(|(_, task)| task.ready)
                .min_by_key(|(_, task)| task.rank())
                .map(|(at, _)| at);
            // None: aborted meanwhile.
            let Some(first) = first else {
                return;
            };
            let task = tasks.remove(first);
            let rooted = (
                task.callback.as_ref().map(|callback| callback.root(cx)),
                task.promise.root(cx),
            );
            *self.current.borrow_mut() = Some(task.state);
            rooted
        };
        match callback {
            Some(callback) => {
                rooted!(&in(cx) let mut result = UndefinedValue());
                match callback.Call__(cx, result.handle_mut(), ExceptionHandling::Rethrow) {
                    Ok(()) => promise.resolve(cx, result.handle()),
                    // `terminate()` stopped the worker right in it.
                    Err(Error::JSFailed) if !JS_IsExceptionPending(cx) => {},
                    Err(error) => promise.reject_error(cx, error),
                }
            },
            None => {
                promise.resolve_native(cx, &());
                // What the page does next is still this task's.
                self.global().perform_a_microtask_checkpoint(cx);
            },
        }
        *self.current.borrow_mut() = None;
    }

    /// The signal of a task that waits was aborted.
    pub(crate) fn abort(&self, cx: &mut JSContext, id: u64, reason: HandleValue) {
        let promise = {
            let mut tasks = self.tasks.borrow_mut();
            let Some(at) = tasks.iter().position(|task| task.id == id) else {
                return;
            };
            tasks.remove(at).promise.root(cx)
        };
        promise.reject(cx, reason);
    }
}

impl SchedulerMethods<crate::DomTypeHolder> for Scheduler {
    /// <https://wicg.github.io/scheduling-apis/#dom-scheduler-posttask>
    fn PostTask(
        &self,
        cx: &mut JSContext,
        callback: RootedCallback<SchedulerPostTaskCallback>,
        options: &SchedulerPostTaskOptions,
    ) -> RootedPromise {
        let signal = options.signal.as_deref();
        let priority = match (options.priority, signal.and_then(Castable::downcast)) {
            (Some(priority), _) => Priority::Fixed(priority),
            (None, Some(signal)) => Priority::Signal(Dom::from_ref(signal)),
            (None, None) => Priority::Fixed(TaskPriority::User_visible),
        };
        let state = State {
            priority,
            signal: signal.map(Dom::from_ref),
        };
        self.schedule(cx, state, Some(callback.to_traced()), options.delay)
    }

    /// <https://wicg.github.io/scheduling-apis/#dom-scheduler-yield>
    fn Yield(&self, cx: &mut JSContext) -> RootedPromise {
        let state = self.current.borrow().clone().unwrap_or(State {
            priority: Priority::Fixed(TaskPriority::User_visible),
            signal: None,
        });
        self.schedule(cx, state, None, 0)
    }
}

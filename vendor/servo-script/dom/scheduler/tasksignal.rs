/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

use std::cell::Cell;
use std::rc::Rc;

use dom_struct::dom_struct;
use js::context::JSContext;
use script_bindings::cell::DomRefCell;
use script_bindings::inheritance::Castable;
use script_bindings::reflector::reflect_weak_referenceable_dom_object_with_proto;
use script_bindings::weakref::WeakRef;

use crate::dom::abortsignal::AbortSignal;
use crate::dom::bindings::codegen::Bindings::SchedulerBinding::TaskPriority;
use crate::dom::bindings::codegen::Bindings::TaskSignalBinding::{
    TaskSignalAnyInit, TaskSignalMethods,
};
use crate::dom::bindings::codegen::UnionTypes::TaskPriorityOrTaskSignal;
use crate::dom::bindings::error::{Error, ErrorResult};
use crate::dom::bindings::reflector::DomGlobal;
use crate::dom::bindings::root::DomRoot;
use crate::dom::globalscope::GlobalScope;
use crate::dom::scheduler::taskprioritychangeevent::TaskPriorityChangeEvent;

/// <https://wicg.github.io/scheduling-apis/#sec-task-signal>
#[dom_struct]
pub(crate) struct TaskSignal {
    signal: AbortSignal,
    priority: Cell<TaskPriority>,
    priority_changing: Cell<bool>,
    /// Those made of it with `TaskSignal.any()`, whose priority is its own.
    dependents: DomRefCell<Vec<WeakRef<TaskSignal>>>,
}

impl TaskSignal {
    pub(crate) fn new(
        cx: &mut JSContext,
        global: &GlobalScope,
        priority: TaskPriority,
    ) -> DomRoot<TaskSignal> {
        let signal = TaskSignal {
            signal: AbortSignal::new_inherited(),
            priority: Cell::new(priority),
            priority_changing: Default::default(),
            dependents: Default::default(),
        };
        reflect_weak_referenceable_dom_object_with_proto(cx, Rc::new(signal), global, None)
    }

    pub(crate) fn priority(&self) -> TaskPriority {
        self.priority.get()
    }

    /// <https://wicg.github.io/scheduling-apis/#tasksignal-signal-priority-change>
    pub(crate) fn signal_priority_change(
        &self,
        cx: &mut JSContext,
        priority: TaskPriority,
    ) -> ErrorResult {
        if self.priority_changing.get() {
            return Err(Error::NotAllowed(None));
        }
        let previous = self.priority.replace(priority);
        if previous == priority {
            return Ok(());
        }
        self.priority_changing.set(true);
        let dependents: Vec<DomRoot<TaskSignal>> = {
            let mut dependents = self.dependents.borrow_mut();
            dependents.retain(|signal| signal.is_alive());
            dependents.iter().filter_map(|signal| signal.root()).collect()
        };
        for signal in &dependents {
            signal.priority.set(priority);
        }
        let global = self.global();
        TaskPriorityChangeEvent::fire(cx, &global, self.upcast(), previous);
        for signal in &dependents {
            TaskPriorityChangeEvent::fire(cx, &global, signal.upcast(), previous);
        }
        self.priority_changing.set(false);
        Ok(())
    }
}

impl TaskSignalMethods<crate::DomTypeHolder> for TaskSignal {
    /// <https://wicg.github.io/scheduling-apis/#dom-tasksignal-any>
    fn Any(
        cx: &mut JSContext,
        global: &GlobalScope,
        signals: Vec<DomRoot<AbortSignal>>,
        init: &TaskSignalAnyInit,
    ) -> DomRoot<TaskSignal> {
        let priority = match &init.priority {
            TaskPriorityOrTaskSignal::TaskPriority(priority) => *priority,
            TaskPriorityOrTaskSignal::TaskSignal(source) => source.priority(),
        };
        let result = TaskSignal::new(cx, global, priority);
        if let TaskPriorityOrTaskSignal::TaskSignal(source) = &init.priority {
            source.dependents.borrow_mut().push(WeakRef::new(&*result));
        }
        result.signal.depend_on(cx, signals, global);
        result
    }

    /// <https://wicg.github.io/scheduling-apis/#dom-tasksignal-priority>
    fn Priority(&self) -> TaskPriority {
        self.priority()
    }

    // https://wicg.github.io/scheduling-apis/#dom-tasksignal-onprioritychange
    event_handler!(prioritychange, GetOnprioritychange, SetOnprioritychange);
}

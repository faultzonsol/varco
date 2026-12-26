/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: what a server says of its own times, in `Server-Timing` headers.

use dom_struct::dom_struct;
use js::context::JSContext;
use script_bindings::num::Finite;
use script_bindings::reflector::{Reflector, reflect_dom_object};

use crate::dom::bindings::codegen::Bindings::PerformanceBinding::DOMHighResTimeStamp;
use crate::dom::bindings::codegen::Bindings::PerformanceServerTimingBinding::PerformanceServerTimingMethods;
use crate::dom::bindings::root::DomRoot;
use crate::dom::bindings::str::DOMString;
use crate::dom::globalscope::GlobalScope;

/// <https://w3c.github.io/server-timing/#the-performanceservertiming-interface>
#[dom_struct]
pub(crate) struct PerformanceServerTiming {
    reflector_: Reflector,
    metric: Metric,
}

#[derive(Debug, Default, JSTraceable, MallocSizeOf, PartialEq)]
struct Metric {
    name: String,
    duration: f64,
    description: String,
}

impl PerformanceServerTiming {
    /// The metrics of these headers, in order.
    pub(crate) fn all_of(
        cx: &mut JSContext,
        global: &GlobalScope,
        headers: &[String],
    ) -> Vec<DomRoot<PerformanceServerTiming>> {
        headers
            .iter()
            .flat_map(|header| parts(header, ','))
            .filter_map(parse_metric)
            .map(|metric| {
                let timing = PerformanceServerTiming { reflector_: Reflector::new(), metric };
                reflect_dom_object(cx, Box::new(timing), global)
            })
            .collect()
    }
}

/// `text` cut at each `separator` that is not in a quoted string.
fn parts(text: &str, separator: char) -> impl Iterator<Item = &str> {
    let (mut quoted, mut escaped) = (false, false);
    text.split(move |c| {
        match c {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            _ => return c == separator && !quoted,
        }
        false
    })
}

/// <https://w3c.github.io/server-timing/#server-timing-header-parsing-algorithm>
fn parse_metric(text: &str) -> Option<Metric> {
    let mut parts = parts(text, ';');
    let name = parts.next()?.trim_matches(|c: char| c.is_ascii_whitespace());
    if name.is_empty() {
        return None;
    }
    let (mut duration, mut description) = (None, None);
    for part in parts {
        let (name, value) = part.split_once('=').unwrap_or((part, ""));
        let value = value.trim_matches(|c: char| c.is_ascii_whitespace());
        let value = match value.strip_prefix('"') {
            Some(quoted) => unquoted(quoted),
            None => value.to_owned(),
        };
        // Of a parameter given twice, the first one holds.
        match name.trim_matches(|c: char| c.is_ascii_whitespace()) {
            "dur" => duration = duration.or(Some(value)),
            "desc" => description = description.or(Some(value)),
            _ => {},
        }
    }
    Some(Metric {
        name: name.to_owned(),
        duration: duration
            .and_then(|value| DOMString::from(value).parse_floating_point_number())
            .unwrap_or(0.),
        description: description.unwrap_or_default(),
    })
}

/// What a quoted string holds, after its first quote.
fn unquoted(text: &str) -> String {
    let mut value = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => break,
            '\\' => value.extend(chars.next()),
            c => value.push(c),
        }
    }
    value
}

impl PerformanceServerTimingMethods<crate::DomTypeHolder> for PerformanceServerTiming {
    /// <https://w3c.github.io/server-timing/#dom-performanceservertiming-name>
    fn Name(&self) -> DOMString {
        self.metric.name.clone().into()
    }

    /// <https://w3c.github.io/server-timing/#dom-performanceservertiming-duration>
    fn Duration(&self) -> DOMHighResTimeStamp {
        Finite::new(self.metric.duration).unwrap_or(Finite::wrap(0.))
    }

    /// <https://w3c.github.io/server-timing/#dom-performanceservertiming-description>
    fn Description(&self) -> DOMString {
        self.metric.description.clone().into()
    }
}

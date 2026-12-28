//! Static network filtering. One compiled set lets an exception in a local
//! list override a built-in rule without checking every list on each request.

use std::collections::BTreeMap;
use std::sync::Arc;

use adblock::Engine;
use adblock::lists::{ParseOptions, RuleTypes};
use adblock::request::Request;

use crate::{ADBLOCK, Extension};

pub const RULES: &str = include_str!("adblock.txt");
pub type Filter = Arc<dyn Fn(&str, &str, &str) -> bool + Send + Sync>;

pub fn enabled(settings: &BTreeMap<String, bool>, id: &str) -> bool {
    settings.get(id).copied().unwrap_or(id == ADBLOCK)
}

pub fn compile(extensions: &[Extension], settings: &BTreeMap<String, bool>) -> Option<Filter> {
    let mut lists = extensions.iter().filter(|e| enabled(settings, &e.id)).peekable();
    lists.peek()?;
    let rules = lists.flat_map(|e| e.filters.lines());
    let options = ParseOptions { rule_types: RuleTypes::NetworkOnly, ..Default::default() };
    let engine = Engine::from_rules(rules, options);
    Some(Arc::new(move |url, source, kind| {
        Request::new(url, source, kind).is_ok_and(|request| engine.check_network_request(&request).matched)
    }))
}

/// Only trusted built-in CSS is installed. A networkFilter manifest cannot
/// introduce CSS imports, resource loads, or scripts.
pub const STYLE: &str = include_str!("adblock.css");

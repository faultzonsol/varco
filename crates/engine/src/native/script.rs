//! A fresh Boa realm for each trusted document. The objects exposed to scripts
//! refer to the same html5ever nodes that layout and input use. A loader result
//! (including the HTTPS reader) never creates a realm.
mod bindings;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use boa_engine::{Context, JsData, JsNativeError, JsObject, JsResult, JsString, JsValue, Source, js_string};
use boa_gc::{Finalize, GcRefCell, Trace};
use markup5ever_rcdom::{Handle, NodeData};

use super::{Document, Event, Fonts, Incoming, Layout, Page, TabId, input};
use super::document::attribute;
use crate::Element;

#[derive(Trace, Finalize, JsData)]
struct State {
    // All JS references are in the traced wrapper cache and listener list.
    // Dom contains only ordinary Rust data and html5ever reference counts.
    #[unsafe_ignore_trace]
    dom: Dom,
    wrappers: GcRefCell<Vec<JsObject>>,
    listeners: GcRefCell<Vec<(JsObject, JsString, JsObject)>>,
}

struct Dom {
    doc: Rc<Document>,
    url: RefCell<String>,
    title: RefCell<Option<String>>,
    width: Cell<f32>,
    scroll: Cell<f32>,
    layout: RefCell<Option<Layout>>,
    nodes: RefCell<Vec<Handle>>,
    changed: Cell<bool>,
}

fn state(cx: &Context) -> &State {
    cx.get_data::<State>().expect("a native page realm")
}

impl Dom {
    fn changed(&self) {
        self.layout.take();
        self.changed.set(true);
    }

    fn bounds(&self, node: &Handle) -> Element {
        self.layout.borrow_mut().get_or_insert_with(|| Layout::new(&self.doc, &Fonts::new(), self.width.get()))
            .bounds(node).cloned().unwrap_or_default()
    }

    fn node(&self, id: usize) -> Handle {
        self.nodes.borrow()[id].clone()
    }
}

fn parent(node: &Handle) -> Option<Handle> {
    let link = node.parent.take();
    let result = link.as_ref().and_then(|weak| weak.upgrade());
    node.parent.set(link);
    result
}

fn walk(root: &Handle) -> impl Iterator<Item = Handle> {
    let mut pending = vec![root.clone()];
    std::iter::from_fn(move || {
        let node = pending.pop()?;
        pending.extend(node.children.borrow().iter().rev().cloned());
        Some(node)
    })
}

fn text_content(node: &Handle) -> String {
    walk(node).filter_map(|child| match &child.data {
        NodeData::Text { contents } => Some(contents.borrow().to_string()),
        _ => None,
    }).collect()
}

fn string(value: impl AsRef<str>) -> JsValue {
    JsString::from(value.as_ref()).into()
}

fn result(value: JsValue, cx: &mut Context) -> JsResult<String> {
    if let Some(s) = value.as_string() {
        return Ok(s.to_std_string_lossy());
    }
    let json = cx.global_object().get(js_string!("JSON"), cx)?;
    let stringify = json.to_object(cx)?.get(js_string!("stringify"), cx)?;
    let stringify = stringify.as_callable().ok_or_else(|| JsNativeError::typ().with_message("JSON.stringify unavailable"))?;
    let encoded = stringify.call(&json, &[value], cx)?;
    Ok(encoded.as_string().map_or_else(|| "null".to_owned(), JsString::to_std_string_lossy))
}

pub(super) struct Runtime {
    cx: Context,
    pressed: Option<Handle>,
}

impl Runtime {
    pub fn new(doc: Rc<Document>, width: f32, url: &str) -> JsResult<Self> {
        let mut cx = Context::default();
        cx.runtime_limits_mut().set_loop_iteration_limit(100_000);
        cx.runtime_limits_mut().set_recursion_limit(128);
        cx.insert_data(State {
            dom: Dom {
                url: RefCell::new(url.to_owned()), title: RefCell::new(doc.title.clone()),
                doc: doc.clone(), width: Cell::new(width),
                scroll: Cell::default(), layout: RefCell::default(), nodes: RefCell::default(), changed: Cell::new(false),
            },
            wrappers: GcRefCell::default(), listeners: GcRefCell::default(),
        });
        let root = std::iter::successors(Some(doc.body.clone()), parent).last().unwrap();
        let document = bindings::install(&root, &mut cx)?;
        let scripts = walk(&root).filter(|node| input::tag(node) == "script" && !input::has(node, "src")
            && matches!(attribute(node, "type").trim().to_ascii_lowercase().as_str(),
                "" | "text/javascript" | "application/javascript"))
            .map(|node| text_content(&node)).collect::<Vec<_>>();
        for script in scripts {
            // An exception in one classic script does not skip the following ones.
            let _ = cx.eval(Source::from_bytes(&script));
            cx.run_jobs();
        }
        let _ = bindings::dispatch(&document, "DOMContentLoaded", &mut cx);
        let _ = bindings::dispatch(&cx.global_object(), "load", &mut cx);
        cx.run_jobs();
        state(&cx).dom.changed.set(false);
        Ok(Self { cx, pressed: None })
    }

    pub fn reset_pointer(&mut self) {
        self.pressed = None;
    }

    pub fn set_url(&self, url: &str) {
        url.clone_into(&mut state(&self.cx).dom.url.borrow_mut());
    }

    pub fn title(&self) -> Option<String> {
        state(&self.cx).dom.title.borrow().clone()
    }

    fn evaluate(&mut self, script: &str) -> Result<String, String> {
        let result = self.cx.eval(Source::from_bytes(script)).and_then(|value| result(value, &mut self.cx));
        self.cx.run_jobs();
        result.map_err(|err| err.to_string())
    }
}

impl Page {
    pub(super) fn evaluate(&mut self, tab: TabId, id: u64, script: &str, out: &impl Fn(Incoming)) {
        let result = self.with_script(tab, out, |js| js.evaluate(script))
            .unwrap_or_else(|| Err("Scripts are unavailable on this page.".into()));
        out(Incoming::Event(Event::Evaluated { tab, id, result }));
    }

    pub(super) fn script_pointer(&mut self, tab: TabId, down: bool, x: f32, y: f32, out: &impl Fn(Incoming)) -> bool {
        if self.runtime.is_none() { return false }
        let node = self.layout.as_ref().filter(|_| self.shown && !self.dirty)
            .and_then(|l| l.node_at(x / self.factor(), y / self.factor(), self.history[self.at].scroll));
        if down {
            self.runtime.as_mut().unwrap().pressed = node;
            return false;
        }
        let pressed = self.runtime.as_mut().unwrap().pressed.take();
        let (Some(a), Some(b)) = (pressed, node) else { return false };
        if !Rc::ptr_eq(&a, &b) { return false }
        self.script_event(tab, &a, "click", out)
    }

    pub(super) fn script_event(&mut self, tab: TabId, node: &Handle, kind: &str, out: &impl Fn(Incoming)) -> bool {
        self.with_script(tab, out, |js| {
            let target = bindings::wrap(node, &mut js.cx);
            let canceled = bindings::dispatch(&target, kind, &mut js.cx).unwrap_or_default();
            js.cx.run_jobs();
            canceled
        }).unwrap_or_default()
    }

    fn with_script<T>(&mut self, tab: TabId, out: &impl Fn(Incoming), f: impl FnOnce(&mut Runtime) -> T) -> Option<T> {
        let width = self.size.0 as f32 / self.factor();
        let js = self.runtime.as_mut()?;
        let dom = &state(&js.cx).dom;
        dom.width.set(width);
        dom.scroll.set(self.history[self.at].scroll);
        dom.layout.take();
        let previous = js.title();
        let value = f(js);
        if js.title() != previous {
            out(Incoming::Event(Event::Title { tab, title: js.title() }));
        }
        if state(&js.cx).dom.changed.replace(false) {
            self.reflow = true;
            self.dirty = true;
        }
        Some(value)
    }
}

//! Rust implementations of the DOM operations exposed in each Boa realm.
use super::*;
use super::super::document::Selector;

use boa_engine::{JsArgs, NativeFunction, object::{FunctionObjectBuilder, ObjectInitializer, builtins::{JsArray, JsFunction}}, property::Attribute};
use html5ever::{QualName, namespace_url, ns};
use markup5ever_rcdom::Node;

fn function(cx: &Context, f: impl Fn(&JsValue, &[JsValue], &mut Context) -> JsResult<JsValue> + Copy + 'static) -> JsFunction {
    FunctionObjectBuilder::new(cx.realm(), NativeFunction::from_copy_closure(f)).build()
}

fn arg(args: &[JsValue], i: usize, cx: &mut Context) -> JsResult<String> {
    Ok(args.get_or_undefined(i).to_string(cx)?.to_std_string_lossy())
}

fn unwrap_node(value: &JsValue, cx: &Context) -> Option<Handle> {
    let object = value.as_object()?;
    let state = state(cx);
    let id = state.wrappers.borrow().iter().position(|o| JsObject::equals(o, object))?;
    Some(state.dom.node(id))
}

fn listen(this: &JsValue, args: &[JsValue], cx: &mut Context) -> JsResult<JsValue> {
    let event = args.get_or_undefined(0).to_string(cx)?;
    if let Some(callback) = args.get_or_undefined(1).as_callable() {
        let target = this.as_object().cloned().unwrap_or_else(|| cx.global_object());
        let mut listeners = state(cx).listeners.borrow_mut();
        if !listeners.iter().any(|(t, e, cb)| JsObject::equals(t, &target) && e == &event && JsObject::equals(cb, callback)) {
            listeners.push((target, event, callback.clone()));
        }
    }
    Ok(JsValue::undefined())
}

pub(super) fn dispatch(target: &JsObject, kind: &str, cx: &mut Context) -> JsResult<bool> {
    let event = ObjectInitializer::new(cx)
        .property(js_string!("type"), string(kind), Attribute::READONLY)
        .property(js_string!("target"), target.clone(), Attribute::READONLY)
        .property(js_string!("defaultPrevented"), false, Attribute::all())
        .function(NativeFunction::from_fn_ptr(|this, _, cx| {
            this.to_object(cx)?.set(js_string!("defaultPrevented"), true, true, cx)?;
            Ok(JsValue::undefined())
        }), js_string!("preventDefault"), 0).build();
    let mut targets = vec![target.clone()];
    if matches!(kind, "click" | "input" | "submit") {
        if let Some(node) = unwrap_node(&target.clone().into(), cx) {
            for ancestor in std::iter::successors(parent(&node), parent) {
                if !input::tag(&ancestor).is_empty() { targets.push(wrap(&ancestor, cx)) }
            }
        }
        let doc = cx.global_object().get(js_string!("document"), cx)?.to_object(cx)?;
        targets.push(doc);
        targets.push(cx.global_object());
    }
    for current in targets {
        let listeners = state(cx).listeners.borrow().iter()
            .filter(|(t, e, _)| JsObject::equals(t, &current) && e == &JsString::from(kind))
            .map(|(_, _, f)| f.clone()).collect::<Vec<_>>();
        let this = current.clone().into();
        for callback in listeners {
            callback.call(&this, &[event.clone().into()], cx)?;
        }
        let handler = current.get(JsString::from(format!("on{kind}")), cx)?;
        if let Some(callback) = handler.as_callable()
            && callback.call(&this, &[event.clone().into()], cx)?.as_boolean() == Some(false) {
            return Ok(true);
        }
    }
    Ok(event.get(js_string!("defaultPrevented"), cx)?.to_boolean())
}

fn detach(node: &Handle) {
    if let Some(parent) = node.parent.take().and_then(|p| p.upgrade()) {
        parent.children.borrow_mut().retain(|child| !Rc::ptr_eq(child, node));
    }
}

fn append(node: &Handle, child: Handle) -> JsResult<()> {
    if std::iter::successors(Some(node.clone()), parent).any(|p| Rc::ptr_eq(&p, &child)) {
        return Err(JsNativeError::typ().with_message("Cyclic DOM insertion").into());
    }
    detach(&child);
    child.parent.set(Some(Rc::downgrade(node)));
    node.children.borrow_mut().push(child);
    Ok(())
}

fn text(value: &str) -> Handle {
    Node::new(NodeData::Text { contents: RefCell::new(value.into()) })
}

fn select(root: &Handle, method: &str, args: &[JsValue], cx: &mut Context) -> JsResult<JsValue> {
    let query = arg(args, 0, cx)?;
    let selector = if method == "getElementById" { None } else {
        Some(Selector::parse(query.trim()).ok_or_else(|| JsNativeError::syntax().with_message("Unsupported selector"))?)
    };
    let mut found = Vec::new();
    for node in walk(root).skip(1).filter(|n| !input::tag(n).is_empty()) {
        let matches = match &selector {
            None => !query.is_empty() && attribute(&node, "id") == query,
            Some(s) => s.matches(&node),
        };
        if matches {
            let item = wrap(&node, cx);
            if method != "querySelectorAll" { return Ok(item.into()) }
            found.push(item.into());
        }
    }
    Ok(if method == "querySelectorAll" { JsArray::from_iter(found, cx).into() } else { JsValue::null() })
}

fn method(id: usize, name: &str, args: &[JsValue], cx: &mut Context) -> JsResult<JsValue> {
    let node = state(cx).dom.node(id);
    match name {
        "querySelector" | "querySelectorAll" => return select(&node, name, args, cx),
        "getAttribute" | "hasAttribute" | "setAttribute" | "removeAttribute" => {
            let key = arg(args, 0, cx)?.to_ascii_lowercase();
            let has = input::has(&node, &key);
            if name == "hasAttribute" { return Ok(has.into()) }
            if name == "getAttribute" { return Ok(if has { string(attribute(&node, &key)) } else { JsValue::null() }) }
            let value = if name == "setAttribute" { Some(arg(args, 1, cx)?) } else { None };
            input::set(&node, &key, value.as_deref());
        }
        "remove" => detach(&node),
        "append" | "appendChild" => {
            for value in args {
                let child = match unwrap_node(value, cx) {
                    Some(child) => child,
                    None if name == "append" => text(&value.to_string(cx)?.to_std_string_lossy()),
                    None => return Err(JsNativeError::typ().with_message("Expected a node").into()),
                };
                append(&node, child)?;
                state(cx).dom.changed();
                if name == "appendChild" { return Ok(value.clone()) }
            }
        }
        "getBoundingClientRect" => {
            let dom = &state(cx).dom;
            let b = dom.bounds(&node);
            let y = b.y - dom.scroll.get();
            let rect = serde_json::json!({"x":b.x,"y":y,"width":b.width,"height":b.height,
                "left":b.x,"top":y,"right":b.x+b.width,"bottom":y+b.height});
            return JsValue::from_json(&rect, cx);
        }
        "click" => {
            let target = wrap(&node, cx);
            dispatch(&target, "click", cx)?;
            return Ok(JsValue::undefined());
        }
        _ => unreachable!(),
    }
    state(cx).dom.changed();
    Ok(JsValue::undefined())
}

fn get(id: usize, key: &str, cx: &mut Context) -> JsResult<JsValue> {
    let dom = &state(cx).dom;
    let node = dom.node(id);
    Ok(match key {
        "textContent" | "innerText" => string(text_content(&node)),
        "tagName" => string(input::tag(&node).to_ascii_uppercase()),
        "localName" => string(input::tag(&node)),
        "className" => string(attribute(&node, "class")),
        "parentNode" | "parentElement" => parent(&node).map_or_else(JsValue::null, |p| wrap(&p, cx).into()),
        "firstChild" | "lastChild" => {
            let children = node.children.borrow();
            let child = if key == "firstChild" { children.first() } else { children.last() };
            child.map_or_else(JsValue::null, |n| wrap(n, cx).into())
        }
        "scrollWidth" => {
            let mut layout = dom.layout.borrow_mut();
            let width = layout.get_or_insert_with(|| Layout::new(&dom.doc, &Fonts::new(), dom.width.get()))
                .scroll_width(&node);
            JsValue::from(width.round() as f64)
        }
        "offsetWidth" | "offsetHeight" | "offsetLeft" | "offsetTop" => {
            let b = dom.bounds(&node);
            let v = match key { "offsetWidth" => b.width, "offsetHeight" => b.height, "offsetLeft" => b.x, _ => b.y };
            JsValue::from(v.round() as f64)
        }
        _ => string(attribute(&node, key)),
    })
}

fn set(id: usize, key: &str, args: &[JsValue], cx: &mut Context) -> JsResult<JsValue> {
    let value = arg(args, 0, cx)?;
    let dom = &state(cx).dom;
    let node = dom.node(id);
    match key {
        "textContent" | "innerText" => {
            if let NodeData::Text { contents } = &node.data {
                contents.replace(value.as_str().into());
            } else {
                for child in node.children.take() { child.parent.set(None) }
                if !value.is_empty() { append(&node, text(&value))? }
            }
        }
        "className" => input::set(&node, "class", Some(&value)),
        _ => input::set(&node, key, Some(&value)),
    }
    dom.changed();
    Ok(JsValue::undefined())
}

fn style(id: usize, cx: &mut Context) -> JsObject {
    let mut object = ObjectInitializer::new(cx);
    for (js, css) in [("width", "width"), ("height", "height"), ("color", "color"), ("display", "display"),
        ("background", "background"), ("backgroundColor", "background-color"), ("fontSize", "font-size"),
        ("padding", "padding"), ("margin", "margin")] {
        let read = function(object.context(), move |_, _, cx| {
            let style = attribute(&state(cx).dom.node(id), "style");
            let value = style.split(';').rev().filter_map(|s| s.split_once(':'))
                .find(|(k, _)| k.trim().eq_ignore_ascii_case(css)).map_or("", |(_, v)| v.trim());
            Ok(string(value))
        });
        let write = function(object.context(), move |_, args, cx| {
            let value = arg(args, 0, cx)?;
            let dom = &state(cx).dom;
            let node = dom.node(id);
            let style = attribute(&node, "style");
            let mut props = style.split(';').filter(|s| s.split_once(':')
                .is_some_and(|(k, _)| !k.trim().eq_ignore_ascii_case(css))).collect::<Vec<_>>();
            let new = format!("{css}: {value}");
            if !value.is_empty() { props.push(&new) }
            input::set(&node, "style", Some(&props.join("; ")));
            dom.changed();
            Ok(JsValue::undefined())
        });
        object.accessor(JsString::from(js), Some(read), Some(write), Attribute::all());
    }
    object.build()
}

pub(super) fn wrap(node: &Handle, cx: &mut Context) -> JsObject {
    let s = state(cx);
    if let Some(i) = s.dom.nodes.borrow().iter().position(|n| Rc::ptr_eq(node, n)) {
        return s.wrappers.borrow()[i].clone();
    }
    let id = s.dom.nodes.borrow().len();
    let style = style(id, cx);
    let mut object = ObjectInitializer::new(cx);
    object.property(js_string!("style"), style, Attribute::READONLY)
        .function(NativeFunction::from_fn_ptr(listen), js_string!("addEventListener"), 2);
    for method_name in ["querySelector", "querySelectorAll", "getAttribute", "hasAttribute", "setAttribute",
        "removeAttribute", "remove", "appendChild", "append", "getBoundingClientRect", "click"] {
        object.function(NativeFunction::from_copy_closure(move |_, args, cx| method(id, method_name, args, cx)),
            JsString::from(method_name), 1);
    }
    for key in ["textContent", "innerText", "id", "className", "value", "name", "href", "tagName", "localName",
        "parentNode", "parentElement", "firstChild", "lastChild", "scrollWidth", "offsetWidth", "offsetHeight", "offsetTop", "offsetLeft"] {
        let read = function(object.context(), move |_, _, cx| get(id, key, cx));
        let write = matches!(key, "textContent" | "innerText" | "id" | "className" | "value" | "name" | "href")
            .then(|| function(object.context(), move |_, args, cx| set(id, key, args, cx)));
        object.accessor(JsString::from(key), Some(read), write, Attribute::all());
    }
    let object = object.build();
    state(cx).dom.nodes.borrow_mut().push(node.clone());
    state(cx).wrappers.borrow_mut().push(object.clone());
    object
}

fn computed(_: &JsValue, args: &[JsValue], cx: &mut Context) -> JsResult<JsValue> {
    let node = unwrap_node(args.get_or_undefined(0), cx).ok_or_else(|| JsNativeError::typ().with_message("Expected an element"))?;
    let dom = &state(cx).dom;
    let ancestry = std::iter::successors(Some(node.clone()), parent).collect::<Vec<_>>();
    let style = ancestry.iter().rev().fold(Default::default(), |s, n| dom.doc.style(n, input::tag(n), s));
    let b = dom.bounds(&node);
    let [blue, green, red] = style.color;
    let mut width = b.width;
    let mut height = b.height;
    if !style.border_box {
        let containing = parent(&node).map(|p| dom.bounds(&p).width).filter(|w| *w > 0.).unwrap_or(dom.width.get());
        let [top, right, bottom, left] = style.padding.map(|p| p.px(containing));
        width = (width - left - right - 2. * style.border).max(0.);
        height = (height - top - bottom - 2. * style.border).max(0.);
    }
    let values = serde_json::json!({
        "width":format!("{width}px"), "height":format!("{height}px"),
        "fontSize": format!("{}px", style.font_size), "color":format!("rgb({red}, {green}, {blue})"),
        "fontWeight": if style.bold { "700" } else { "400" }
    });
    JsValue::from_json(&values, cx)
}

fn create(_: &JsValue, args: &[JsValue], cx: &mut Context) -> JsResult<JsValue> {
    let tag = arg(args, 0, cx)?.to_ascii_lowercase();
    let node = Node::new(NodeData::Element {
        name: QualName::new(None, ns!(html), tag.into()),
        attrs: RefCell::default(), template_contents: RefCell::default(),
        mathml_annotation_xml_integration_point: false,
    });
    Ok(wrap(&node, cx).into())
}

pub(super) fn install(root: &Handle, cx: &mut Context) -> JsResult<JsObject> {
    let body = state(cx).dom.doc.body.clone();
    let body = wrap(&body, cx);
    let url = function(cx, |_, _, cx| Ok(string(&*state(cx).dom.url.borrow())));
    let title = function(cx, |_, _, cx| Ok(string(state(cx).dom.title.borrow().as_deref().unwrap_or(""))));
    let set_title = function(cx, |_, args, cx| {
        let title = arg(args, 0, cx)?;
        state(cx).dom.title.replace(Some(title));
        Ok(JsValue::undefined())
    });
    let mut document = ObjectInitializer::new(cx);
    document.property(js_string!("body"), body, Attribute::READONLY)
        .accessor(js_string!("URL"), Some(url), None, Attribute::READONLY)
        .accessor(js_string!("title"), Some(title), Some(set_title), Attribute::all())
        .function(NativeFunction::from_fn_ptr(create), js_string!("createElement"), 1)
        .function(NativeFunction::from_fn_ptr(listen), js_string!("addEventListener"), 2);
    for name in ["getElementById", "querySelector", "querySelectorAll"] {
        document.function(NativeFunction::from_copy_closure(move |_, args, cx| {
            let root = std::iter::successors(Some(state(cx).dom.doc.body.clone()), parent).last().unwrap();
            select(&root, name, args, cx)
        }), JsString::from(name), 1);
    }
    let doc = document.build();
    cx.register_global_property(js_string!("window"), cx.global_object(), Attribute::READONLY)?;
    cx.register_global_property(js_string!("document"), doc.clone(), Attribute::READONLY)?;
    cx.register_global_builtin_callable(js_string!("getComputedStyle"), 1, NativeFunction::from_fn_ptr(computed))?;
    cx.register_global_builtin_callable(js_string!("addEventListener"), 2, NativeFunction::from_fn_ptr(listen))?;
    for node in walk(root) {
        let tag = input::tag(&node);
        if matches!(tag, "head" | "html") {
            let key = if tag == "head" { "head" } else { "documentElement" };
            doc.set(JsString::from(key), wrap(&node, cx), true, cx)?;
        }
        let id = JsString::from(attribute(&node, "id"));
        if !id.is_empty() && !cx.global_object().has_property(id.clone(), cx)? {
            let element = wrap(&node, cx);
            cx.register_global_property(id, element, Attribute::all())?;
        }
    }
    Ok(doc)
}

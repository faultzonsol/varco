//! Only named text fields and explicit submit controls cross the reader boundary.
//! The native frontend handles editing and sends a GET only on user activation.

use std::fmt::Write as _;

use html5ever::tokenizer::{StartTag, Tag};
use serde::{Deserialize, Serialize};
use url::Url;

use super::extract::{MAX_LABEL, MAX_URL, append, attr};
use super::{ADDRESS_ERROR, PARSE_ERROR, checked, escape};

pub(super) const MAX_FORMS: usize = 16;
const MAX_FIELDS: usize = 8;
const MAX_BUTTONS: usize = 4;

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Form {
    action: String,
    fields: Vec<Field>,
    buttons: Vec<Button>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Field {
    name: String,
    search: bool,
    required: bool,
    value: String,
    placeholder: String,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Button {
    name: String,
    value: String,
    label: String,
}

impl Form {
    pub(super) fn bytes(&self) -> usize {
        self.action.len()
            + self.fields.iter().map(|f| f.name.len() + f.value.len() + f.placeholder.len()).sum::<usize>()
            + self.buttons.iter().map(|b| b.name.len() + b.value.len() + b.label.len()).sum::<usize>()
    }

    fn valid(&self) -> bool {
        !self.fields.is_empty() && self.fields.len() <= MAX_FIELDS && self.buttons.len() <= MAX_BUTTONS
            && self.fields.iter().all(|f| !f.name.trim().is_empty() && f.name.len() <= MAX_LABEL
                && f.value.len() <= MAX_LABEL && f.placeholder.len() <= MAX_LABEL)
            && self.buttons.iter().all(|b| b.name.len() <= MAX_LABEL && b.value.len() <= MAX_LABEL && b.label.len() <= MAX_LABEL)
    }

    // Treat all child output, including the resolved action, as untrusted.
    pub(super) fn render(&self, out: &mut String) -> Result<(), &'static str> {
        if !self.valid() { return Err(PARSE_ERROR) }
        let action = checked(Url::parse(&self.action).map_err(|_| ADDRESS_ERROR)?)?;
        write!(out, r#"<varco-destination>Send to {}</varco-destination><form method="get" action="{}">"#,
            escape(&action.origin().ascii_serialization()), escape(action.as_str())).unwrap();
        for field in &self.fields {
            let kind = if field.search { "search" } else { "text" };
            let required = if field.required { " required" } else { "" };
            write!(out, r#"<input type="{kind}" name="{}" value="{}" placeholder="{}"{required}>"#,
                escape(&field.name), escape(&field.value), escape(&field.placeholder)).unwrap();
        }
        for button in &self.buttons {
            let label = if button.label.trim().is_empty() { "Submit" } else { button.label.trim() };
            write!(out, r#"<button type="submit" name="{}" value="{}">{}</button>"#,
                escape(&button.name), escape(&button.value), escape(label)).unwrap();
        }
        if self.buttons.is_empty() {
            out.push_str(r#"<button type="submit">Submit</button>"#);
        }
        out.push_str("</form>");
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Forms {
    form: Option<Form>,
    in_button: bool,
    count: usize,
}

impl Forms {
    pub(super) fn start(&mut self, tag: &Tag, base: &Url) {
        self.in_button = false;
        self.form = None;
        let action = attr(tag, "action").unwrap_or("").trim();
        if self.count >= MAX_FORMS || action.len() > MAX_URL || attr(tag, "target").is_some()
            || !attr(tag, "method").unwrap_or("get").trim().eq_ignore_ascii_case("get") {
            return;
        }
        let Ok(url) = super::redirect(base, action) else { return };
        self.form = Some(Form { action: url.into(), fields: Vec::new(), buttons: Vec::new() });
    }

    pub(super) fn finish(&mut self) -> Option<Form> {
        self.in_button = false;
        let form = self.form.take().filter(Form::valid)?;
        self.count += 1;
        Some(form)
    }

    pub(super) fn control(&mut self, tag: &Tag) {
        let button = &*tag.name == "button";
        if button { self.in_button = false }
        let Some(form) = &mut self.form else { return };
        if tag.kind != StartTag || attr(tag, "disabled").is_some() || attr(tag, "form").is_some() { return }
        let kind = attr(tag, "type").unwrap_or(if button { "submit" } else { "text" }).trim();
        let name = attr(tag, "name").unwrap_or("");
        let value = attr(tag, "value").unwrap_or("");
        // Never reinterpret a different method, destination or sensitive input as a GET.
        if ["formmethod", "formaction", "formtarget", "formenctype"].iter().any(|a| attr(tag, a).is_some())
            || kind.eq_ignore_ascii_case("password") || kind.eq_ignore_ascii_case("file") {
            self.form = None;
            return;
        }
        let search = kind.eq_ignore_ascii_case("search");
        if !button && (search || kind.eq_ignore_ascii_case("text")) && !name.trim().is_empty() {
            if attr(tag, "readonly").is_some() { return }
            if form.fields.len() == MAX_FIELDS { self.form = None; return }
            let placeholder = attr(tag, "placeholder").or_else(|| attr(tag, "aria-label")).unwrap_or(name);
            let required = attr(tag, "required").is_some();
            form.fields.push(Field { name: name.into(), search, required, value: value.into(), placeholder: placeholder.into() });
        } else if kind.eq_ignore_ascii_case("submit") {
            if form.buttons.len() == MAX_BUTTONS { self.form = None; return }
            let label = if button { String::new() } else { value.into() };
            form.buttons.push(Button { name: name.into(), value: value.into(), label });
            self.in_button = button;
        }
    }

    pub(super) fn button_text(&mut self, text: &str) -> bool {
        if self.in_button && let Some(button) = self.form.as_mut().and_then(|f| f.buttons.last_mut()) {
            append(&mut button.label, text, MAX_LABEL);
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reader::extract::{Block, extract};
    use crate::reader::render;

    fn base() -> Url {
        Url::parse("https://example.org/news/item").unwrap()
    }

    fn read(html: &str) -> Vec<Block> {
        extract(html, &base())
    }

    #[test]
    fn only_visible_named_fields_and_explicit_submit_values_survive() {
        let html = r#"<form method="GET" action="../find?lang=en&amp;x=1">
            <input name="q" type="search" required placeholder="Query">
            <input name="city" value="Milano">
            <input type="hidden" name="token" value="private">
            <input name="private" disabled><input name="private" readonly>
            <fieldset disabled><input name="private"></fieldset>
            <div inert><input name="private"></div>
            <input name="private" form="other"><input value="private">
            <button type="submit" name="sort" value="new">Latest <b>news</b></button>
            <input type="submit" value="Search">
        </form>"#;
        let page = render(&base(), &read(html)).unwrap();
        assert!(page.contains(r#"<form method="get" action="https://example.org/find?lang=en&amp;x=1">"#));
        assert!(page.contains(r#"<input type="search" name="q" value="" placeholder="Query" required>"#));
        assert!(page.contains(r#"<input type="text" name="city" value="Milano""#));
        assert!(page.contains(r#"<button type="submit" name="sort" value="new">Latest news</button>"#));
        assert!(page.contains(">Search</button>"));
        assert!(!page.contains("private"));
    }

    #[test]
    fn invalid_or_sensitive_forms_never_become_get_forms() {
        for attrs in ["method=post", "method=dialog", "target=_blank", "action=http://example.org/",
            "action=//user@example.org/", "action=javascript:alert(1)", "action=data:,x", "action=file:///tmp/"] {
            let input = format!("<form {attrs}><input name=q></form>");
            assert!(read(&input).is_empty(), "{attrs}");
        }
        for attrs in ["type=password", "type=file", "type=submit formmethod=post", "type=submit formaction=/other"] {
            let input = format!("<form><input name=q><input {attrs}></form>");
            assert!(read(&input).is_empty(), "{attrs}");
        }
        assert!(read("<form><input name=q>").is_empty());
        assert!(read("<input name=q>").is_empty());
        assert!(read("<form><input type=hidden name=q><input type=submit></form>").is_empty());
    }

    #[test]
    fn action_and_attributes_are_checked_again_after_ipc() {
        let html = r#"<form><input name="q&quot; autofocus" value="&lt;script&gt;" onfocus="bad()">
            <button>&lt;/button&gt;&lt;script&gt;</button></form>"#;
        let mut blocks = read(html);
        let page = render(&base(), &blocks).unwrap();
        assert!(page.contains(r#"action="https://example.org/news/item""#));
        assert!(page.contains(r#"name="q&quot; autofocus""#));
        assert!(!page.contains("onfocus"));
        assert!(!page.contains("<script>"));
        let Block::Form(form) = &mut blocks[0] else { panic!("missing form") };
        form.action = "javascript:alert(1)".to_owned();
        assert!(render(&base(), &blocks).is_err());
    }

    #[test]
    fn rendered_form_reaches_the_loader_only_on_manual_submit() {
        use crate::{Command, Incoming, native::Browser};
        use std::{sync::mpsc, time::Duration};

        let html = r#"<form action="../search" onsubmit="bad()">
            <input name="q" type="search"><input type="hidden" name="omit" value="secret">
            <button name="by" value="title">Search</button></form>"#;
        let page = render(&base(), &read(html)).unwrap();
        let (load, requests) = mpsc::channel();
        let (paint, frames) = mpsc::channel();
        let browser = Browser::start_with_loader(
            |_| None,
            move |url| {
                load.send(url.to_owned()).unwrap();
                Ok((url.to_owned(), page.clone()))
            },
            move |event| {
                if matches!(event, Incoming::Frame(_)) { let _ = paint.send(()); }
            },
        ).unwrap();
        let timeout = Duration::from_secs(5);
        browser.send(Command::Open { tab: 1, width: 640, height: 480, scale: 1.0, private: false, url: base().into() });
        assert_eq!(requests.recv_timeout(timeout).unwrap(), base().as_str());
        frames.recv_timeout(timeout).unwrap();
        let key = |key: &str| browser.send(Command::Key {
            tab: 1, key: key.into(), code: String::new(), down: true, repeat: false, modifiers: Default::default(),
        });
        for k in ["Tab", "a", " ", "&"] { key(k) }
        browser.send(Command::FrameShown { tab: 1 });
        frames.recv_timeout(timeout).unwrap();
        assert_eq!(requests.try_recv(), Err(mpsc::TryRecvError::Empty));
        key("Enter");
        assert_eq!(requests.recv_timeout(timeout).unwrap(), "https://example.org/search?q=a+%26&by=title");
    }

    #[test]
    fn excessive_fields_and_forms_are_bounded() {
        let fields = "<input name=q>".repeat(MAX_FIELDS + 1);
        assert!(read(&format!("<form>{fields}</form>")).is_empty());
        let forms = "<form><input name=q></form>".repeat(MAX_FORMS + 1);
        let blocks = read(&forms);
        assert_eq!(blocks.len(), MAX_FORMS);
        let page = render(&base(), &blocks).unwrap();
        assert_eq!(page.matches(r#"<button type="submit">Submit</button>"#).count(), MAX_FORMS);
    }
}

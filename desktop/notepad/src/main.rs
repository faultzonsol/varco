//! Quick notes save themselves. A file changes only when it is saved, and what is not saved yet is
//! kept as a draft, which comes back after a crash.

mod view;

use gpui_kit::component::RopeExt as _;
use gpui_kit::component::input::{EditorState, InputEvent, InputState, Position, Redo, Undo};
use gpui_kit::*;
use serde_json::json;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::cell::Cell;
use std::rc::Rc;
use std::{env, io};
use varco_documents::choose::{Choice, choose, program};
use varco_documents::store::{self, Draft};
use varco_documents::transfer::{display_name, free_name, plain};
use varco_documents::trash::Bin;
use varco_documents::{AUTOSAVE, Document, Kind, diff, formats::kind_of, preview};
use varco_ui::controls::{Tone, foot_clock};
use varco_ui::titlebar;

/// The panel's key finds the window of the quick notes by this.
const QUICK: &str = "Quick notes - Notepad";

#[derive(Clone, Copy, PartialEq, Debug)]
enum Act {
    New, Open, Recent, Save, SaveAs, Find, Replace, Line, Undo, Redo, Wrap, Numbers, Bigger, Smaller, Usual,
    Write, Both, Read, Changes, Reveal, CopyPath, Close,
}

#[derive(Clone, Copy, PartialEq)]
enum View { Write, Both, Read, Changes }

/// What a tab wants to know before it goes on.
#[derive(Clone, PartialEq)]
enum Ask {
    /// Closing it, and then the window if that is what was asked.
    Close { window: bool },
    /// Another program wrote the file. `gone`: or removed it.
    Changed { gone: bool },
}

struct Tab {
    id: usize,
    doc: Option<Document>,
    editor: Entity<EditorState>,
    dirty: bool,
    words: usize,
    view: View,
    rich: SharedString,
    ask: Option<Ask>,
    /// The person saw what is on the disk and wants their own text there.
    mine: bool,
    draft: Option<Draft>,
    timer: Option<Task<()>>,
}

impl Tab {
    fn path(&self) -> Option<&Path> {
        self.doc.as_ref().map(Document::path)
    }

    fn name(&self) -> String {
        self.path().map_or("Untitled".into(), display_name)
    }

    fn kind(&self) -> Option<Kind> {
        match self.path() { Some(path) => kind_of(&path.to_string_lossy()), None => Some(Kind::Markdown) }
    }
}

/// The words looked for, in the bar in place of the names of the files.
struct Find {
    words: Entity<InputState>,
    with: Entity<InputState>,
    replace: bool,
    /// Capitals count.
    exact: bool,
    _tab: Subscription,
}

/// What just happened, at the foot, for a few seconds.
struct Foot {
    text: String,
    held: bool,
}

struct Pad {
    focus: FocusHandle,
    quick: bool,
    tabs: Vec<Tab>,
    active: usize,
    last: usize,
    note: Option<(Tone, String)>,
    foot: Option<Foot>,
    feet: usize,
    find: Option<Find>,
    line: Option<Entity<InputState>>,
    choosing: bool,
    left: Vec<store::Left>,
    recent: Vec<PathBuf>,
    wrap: bool,
    numbers: bool,
    /// How much larger than usual the text is.
    zoom: f32,
    /// Where the `…` is, for a menu that takes the place of its own.
    dots: Rc<Cell<Bounds<Pixels>>>,
    names: ScrollHandle,
    page: ScrollHandle,
    /// The page goes on under the words at the foot.
    long: bool,
    title: String,
}

fn drafts() -> Option<PathBuf> {
    varco_documents::data_dir().map(|dir| dir.join("varco/drafts"))
}

/// From the first words: better than `Untitled` when there are ten of them.
fn suggested(text: &str) -> String {
    let first = text.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or_default();
    let end = if text.lines().any(|line| line.starts_with("# ") || line.starts_with("- [")) { "md" } else { "txt" };
    let mut name = String::new();
    for word in first.split(|c: char| !c.is_alphanumeric() && c != '-').filter(|word| !word.is_empty()) {
        if name.chars().count() + word.chars().count() > 40 { break }
        if !name.is_empty() { name.push(' ') }
        name.push_str(word);
    }
    format!("{}.{end}", if name.is_empty() { "Untitled" } else { &name })
}

impl Pad {
    fn new(quick: bool, files: Vec<PathBuf>, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let kept = store::load("notepad");
        let mut pad = Self {
            focus: cx.focus_handle(), quick, tabs: vec![], active: 0, last: 0, note: None, foot: None, feet: 0, find: None, line: None, choosing: false,
            left: vec![],
            recent: kept["recent"].as_array().into_iter().flatten().filter_map(|path| path.as_str().map(PathBuf::from)).collect(),
            wrap: kept["wrap"].as_bool().unwrap_or(true),
            numbers: kept["numbers"].as_bool().unwrap_or_default(),
            // Once it was the size itself, 15 as a rule.
            zoom: kept["zoom"].as_f64().or_else(|| Some(kept["text"].as_f64()? - 15.)).map_or(0., |zoom| zoom as f32).clamp(-4., 26.),
            dots: Rc::default(), names: ScrollHandle::new(), page: ScrollHandle::new(), long: false,
            title: String::new(),
        };
        if quick {
            let note = varco_documents::data_dir().ok_or_else(|| io::Error::other("No data folder")).and_then(|dir| Document::quick_note(&dir.join("varco")));
            match note {
                Ok(doc) => { pad.add(Some(doc), w, cx); }
                Err(e) => {
                    // Without the file nothing would be kept: say so, and treat it as any new text.
                    pad.quick = false;
                    pad.add(None, w, cx);
                    pad.note = Some((Tone::Bad, format!("Your quick notes cannot be opened: {}", plain(&e))));
                }
            }
        } else {
            pad.left = drafts().map(|dir| Draft::left(&dir)).unwrap_or_default();
            // A draft of a file that is being opened comes with it.
            for file in files { pad.open(file, w, cx) }
            if pad.tabs.is_empty() { pad.add(None, w, cx); }
        }
        cx.observe_window_activation(w, |this, w, cx| if w.is_window_active() { this.look_at_disk(w, cx) }).detach();
        let weak = cx.entity().downgrade();
        w.on_window_should_close(cx, move |w, cx| weak.update(cx, |this, cx| this.leave(w, cx)).unwrap_or(true));
        pad
    }

    fn add(&mut self, doc: Option<Document>, w: &mut Window, cx: &mut Context<Self>) -> usize {
        let text = doc.as_ref().map(|doc| doc.text().to_owned()).unwrap_or_default();
        let words = text.split_whitespace().count();
        let editor = cx.new(|cx| {
            EditorState::new(w, cx).default_value(text).placeholder(if self.quick { "Write anything. It is saved by itself." } else { "Start writing, or drop a file here" })
                .smart_indent(false).auto_close(false).soft_wrap(self.wrap).line_number(self.numbers).searchable(false).replaceable(true)
        });
        self.last += 1;
        let id = self.last;
        cx.subscribe_in(&editor, w, move |this, _, event, _, cx| if matches!(event, InputEvent::Change) { this.changed(id, cx) }).detach();
        cx.observe(&editor, |_, _, cx| cx.notify()).detach();
        editor.update(cx, |editor, _| editor.on_context_menu(view::text_menu()));
        editor.update(cx, |editor, cx| editor.focus(w, cx));
        self.tabs.push(Tab { id, doc, editor, dirty: false, words, view: View::Write, rich: "".into(), ask: None, mine: false, draft: None, timer: None });
        self.active = self.tabs.len() - 1;
        self.names.scroll_to_item(self.active);
        self.stop_finding(cx);
        cx.notify();
        self.active
    }

    fn tab(&self) -> &Tab { &self.tabs[self.active] }

    fn text_of(&self, index: usize, cx: &App) -> SharedString {
        self.tabs[index].editor.read(cx).value()
    }

    fn changed(&mut self, id: usize, cx: &mut Context<Self>) {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else { return };
        let quick = self.quick;
        let tab = &mut self.tabs[index];
        tab.dirty = true;
        // Not at every letter, but also not only when the person stops: the first wait is the only one.
        if tab.timer.is_none() {
            tab.timer = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(AUTOSAVE).await;
                let _ = this.update(cx, |this, cx| {
                    let Some(index) = this.tabs.iter().position(|tab| tab.id == id) else { return };
                    this.tabs[index].timer = None;
                    if quick { this.save(index, cx); } else { this.keep_draft(index, cx) }
                    this.draw(index, cx);
                });
            }));
        }
        cx.notify();
    }

    fn keep_draft(&mut self, index: usize, cx: &mut Context<Self>) {
        let text = self.text_of(index, cx);
        let tab = &mut self.tabs[index];
        let saved = tab.doc.as_ref().map(Document::text).unwrap_or_default();
        if text.as_ref() == saved {
            // Undone back to what is in the file.
            tab.dirty = false;
            if let Some(draft) = tab.draft.take() { draft.discard() }
            return;
        }
        if !tab.dirty { return }
        if tab.draft.is_none() { tab.draft = drafts().and_then(|dir| Draft::new(&dir).ok()) }
        let written = tab.draft.as_ref().map(|draft| draft.write(tab.doc.as_ref(), &text));
        if !matches!(written, Some(Ok(()))) {
            self.note = Some((Tone::Warning, "This text is not being kept in case of a crash. Save it soon".into()));
        }
    }

    fn draw(&mut self, index: usize, cx: &mut Context<Self>) {
        let text = self.text_of(index, cx);
        let tab = &mut self.tabs[index];
        tab.words = text.split_whitespace().count();
        let drawn = match tab.view {
            View::Write => Ok(String::new()),
            View::Changes => {
                let patch = diff(tab.doc.as_ref().map(Document::text).unwrap_or_default(), &text);
                Ok(patch)
            }
            _ => match tab.kind() {
                Some(kind) if kind.rendered() => preview(kind, &text),
                _ => Ok(text.to_string()),
            },
        };
        match drawn {
            Ok(rich) => if tab.rich != rich { tab.rich = rich.into() },
            // A table or a notebook in the middle of being written: the last good one stays.
            Err(why) if tab.rich.is_empty() => tab.rich = format!("This cannot be shown yet: {why}").into(),
            Err(_) => {}
        }
        cx.notify();
    }

    fn keep(&mut self) {
        let recent: Vec<_> = self.recent.iter().filter_map(|path| path.to_str()).collect();
        let mut all = store::load("notepad");
        if !all.is_object() { all = json!({}) }
        (all["recent"], all["wrap"], all["numbers"], all["zoom"]) = (json!(recent), json!(self.wrap), json!(self.numbers), json!(self.zoom));
        let _ = store::save("notepad", &all);
    }

    fn remember(&mut self, path: &Path) {
        // Another window may have added its own.
        self.recent = store::load("notepad")["recent"].as_array().into_iter().flatten().filter_map(|path| path.as_str().map(PathBuf::from)).filter(|old| old != path).collect();
        self.recent.insert(0, path.to_owned());
        self.recent.truncate(10);
        self.keep();
    }

    /// What was just done, which needs no answer.
    fn say(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.foot = Some(Foot { text: text.into(), held: false });
        self.feet += 1;
        let ours = self.feet;
        foot_clock(cx, move |this| this.foot.as_ref().filter(|_| this.feet == ours).map(|foot| foot.held), |this| this.foot = None);
        cx.notify();
    }

    // ---- Files

    fn open(&mut self, path: PathBuf, w: &mut Window, cx: &mut Context<Self>) {
        let doc = match Document::open(&path) {
            Ok(doc) => doc,
            Err(e) => {
                self.note = Some((Tone::Bad, if path.is_dir() { format!("“{}” is a folder: open a file in it", display_name(&path)) } else { format!("“{}” cannot be opened: {}", display_name(&path), plain(&e)) }));
                return cx.notify();
            }
        };
        if let Some(index) = self.tabs.iter().position(|tab| tab.path() == Some(doc.path())) { return self.go(index, w, cx) }
        let path = doc.path().to_owned();
        self.remember(&path);
        // An empty tab that nobody wrote in has served its purpose.
        let spare = (self.tabs.len() == 1 && self.tabs[0].doc.is_none() && !self.tabs[0].dirty && self.text_of(0, cx).is_empty()).then_some(0);
        let index = self.add(Some(doc), w, cx);
        if let Some(at) = self.left.iter().position(|left| left.file.as_deref() == Some(&path)) {
            let left = self.left.remove(at);
            self.recover(index, left, w, cx);
        }
        if let Some(spare) = spare { self.remove(spare, w, cx) }
    }

    /// Puts a draft in a tab, where Ctrl+Z goes back to what the file has.
    fn recover(&mut self, index: usize, left: store::Left, w: &mut Window, cx: &mut Context<Self>) {
        let same = self.text_of(index, cx).as_ref() == left.text;
        if same { return left.draft.discard() }
        let tab = &mut self.tabs[index];
        tab.editor.update(cx, |editor, cx| editor.replace_all(left.text, w, cx));
        (tab.dirty, tab.draft) = (true, Some(left.draft));
        if let Some(doc) = &mut tab.doc {
            // Another program may have written the file since: then saving asks first.
            doc.since(left.base.as_deref());
            if doc.changed() { tab.ask = Some(Ask::Changed { gone: false }) }
        }
        self.note = Some((Tone::Info, format!("“{}” has the text you had not saved. Undo brings back the file's", self.tabs[index].name())));
        self.draw(index, cx);
    }

    /// The texts that were left behind go to the trash as files, or stay where they are.
    fn forget(&mut self, cx: &mut Context<Self>) {
        let throw = |left: &store::Left| -> io::Result<()> {
            // By way of the person's own folder, so that restoring it puts it where it is seen.
            let home = env::home_dir().ok_or_else(|| io::Error::other("there is no home folder"))?;
            let name = left.file.as_deref().map_or("Unsaved text.txt".into(), |file| format!("Unsaved {}", display_name(file)));
            let path = free_name(&home, name.as_ref(), false);
            let mut file = std::fs::File::create_new(&path)?;
            let done = file.write_all(left.text.as_bytes()).and_then(|()| file.sync_all()).and_then(|()| Bin::user()?.put(&path).map(drop));
            if done.is_err() { let _ = std::fs::remove_file(&path); }
            done
        };
        let count = self.left.len();
        for left in std::mem::take(&mut self.left) {
            match throw(&left) {
                Ok(()) => left.draft.discard(),
                Err(e) => {
                    self.note = Some((Tone::Bad, format!("The text was not deleted: {}", plain(&e))));
                    self.left.push(left);
                }
            }
        }
        if self.left.is_empty() { self.say(if count == 1 { "The text is in the trash".into() } else { format!("{count} texts are in the trash") }, cx) }
        cx.notify();
    }

    fn recover_all(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        for left in std::mem::take(&mut self.left) {
            let doc = left.file.as_ref().and_then(|path| Document::open(path).ok());
            let index = self.add(doc, w, cx);
            self.recover(index, left, w, cx);
        }
        self.note = None;
        if let Some(spare) = self.tabs.iter().position(|tab| tab.doc.is_none() && !tab.dirty) && self.tabs.len() > 1 { self.remove(spare, w, cx) }
        cx.notify();
    }

    /// True when the text is in its file.
    fn save(&mut self, index: usize, cx: &mut Context<Self>) -> bool {
        let text = self.text_of(index, cx);
        let quick = self.quick;
        let tab = &mut self.tabs[index];
        let Some(doc) = &mut tab.doc else { return false };
        let result = if tab.mine && doc.path().exists() {
            Bin::user().and_then(|bin| doc.replace(&text, &bin))
        } else if tab.mine {
            let mut again = Document::new(doc.path().to_owned());
            again.save(&text).map(|()| *doc = again)
        } else if text.as_ref() == doc.text() && !doc.changed() {
            Ok(())
        } else {
            doc.save(&text)
        };
        match result {
            Ok(()) => {
                (tab.dirty, tab.mine, tab.ask) = (false, false, None);
                if let Some(draft) = tab.draft.take() { draft.discard() }
                if matches!(self.note, Some((Tone::Bad, _))) { self.note = None }
                self.draw(index, cx);
                true
            }
            Err(_) if doc.changed() => {
                tab.ask = Some(Ask::Changed { gone: !doc.path().exists() });
                cx.notify();
                false
            }
            Err(e) => {
                self.note = Some((Tone::Bad, format!("{} saved: {}", if quick { "Your notes could not be" } else { "This could not be" }, plain(&e))));
                cx.notify();
                false
            }
        }
    }

    /// Asks where with a window of Files, then goes on with `then`.
    fn save_as(&mut self, index: usize, then: Option<bool>, w: &mut Window, cx: &mut Context<Self>) {
        if self.choosing { return }
        self.choosing = true;
        let text = self.text_of(index, cx);
        let tab = &self.tabs[index];
        let id = tab.id;
        let start = tab.path().filter(|_| !self.quick).and_then(Path::parent).map(Path::to_owned).or_else(|| self.recent.first()?.parent().map(Path::to_owned));
        let name = if self.quick || tab.doc.is_none() { suggested(&text) } else { tab.name() };
        let task = cx.background_executor().spawn(async move { choose(Choice::Save(&name), start.as_deref()) });
        cx.spawn_in(w, async move |this, cx| {
            let answer = task.await;
            let _ = this.update_in(cx, |this, w, cx| {
                this.choosing = false;
                let path = match answer {
                    Ok(paths) => match paths.into_iter().next() { Some(path) => path, None => return },
                    Err(e) => { this.note = Some((Tone::Bad, plain(&e))); return cx.notify() }
                };
                let Some(index) = this.tabs.iter().position(|tab| tab.id == id) else { return };
                let text = this.text_of(index, cx);
                let mut copy = Document::new(path.clone());
                // The person has agreed to replace what is there. It goes to the trash all the same.
                let saved = if path.exists() { Bin::user().and_then(|bin| copy.replace(&text, &bin)) } else { copy.save(&text) };
                if let Err(e) = saved {
                    this.note = Some((Tone::Bad, format!("“{}” could not be saved: {}", display_name(&path), plain(&e))));
                    return cx.notify();
                }
                this.remember(&path);
                if this.quick {
                    // The notes go on being the notes.
                    return this.say(format!("Saved a copy as “{}”", display_name(&path)), cx);
                }
                let tab = &mut this.tabs[index];
                (tab.doc, tab.dirty, tab.mine, tab.ask) = (Some(copy), false, false, None);
                if let Some(draft) = tab.draft.take() { draft.discard() }
                this.note = None;
                this.draw(index, cx);
                match then {
                    Some(window) => this.closed(index, window, w, cx),
                    None => this.to_editor(w, cx),
                }
            });
        }).detach();
    }

    fn ask_open(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.choosing { return }
        self.choosing = true;
        let start = self.tab().path().filter(|_| !self.quick).or(self.recent.first().map(PathBuf::as_path)).and_then(Path::parent).map(Path::to_owned);
        let task = cx.background_executor().spawn(async move { choose(Choice::Files, start.as_deref()) });
        cx.spawn_in(w, async move |this, cx| {
            let answer = task.await;
            let _ = this.update_in(cx, |this, w, cx| {
                this.choosing = false;
                match answer {
                    Ok(paths) => this.open_all(paths, w, cx),
                    Err(e) => this.note = Some((Tone::Bad, plain(&e))),
                }
                cx.notify();
            });
        }).detach();
    }

    fn open_all(&mut self, paths: Vec<PathBuf>, w: &mut Window, cx: &mut Context<Self>) {
        if self.quick {
            if !paths.is_empty() { self.another(&paths, cx) }
        } else {
            for path in paths { self.open(path, w, cx) }
        }
    }

    /// Quick notes keep a window of their own.
    fn another(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        let mut command = program("varco-notepad");
        if paths.is_empty() { command.arg("--new"); } else { command.arg("--").args(paths); }
        self.launch(command, "Notepad", cx);
    }

    fn launch(&mut self, mut command: std::process::Command, what: &str, cx: &mut Context<Self>) {
        match command.spawn() {
            Ok(mut child) => { std::thread::spawn(move || child.wait()); }
            Err(e) => self.note = Some((Tone::Bad, format!("{what} did not open: {}", plain(&e)))),
        }
        cx.notify();
    }

    /// Follows what other programs write in the open files, without losing what is written here.
    fn look_at_disk(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        for (id, doc) in self.tabs.iter().filter_map(|tab| Some((tab.id, tab.doc.clone()?))).collect::<Vec<_>>() {
            let task = cx.background_executor().spawn(async move { (doc.changed(), doc) });
            cx.spawn_in(w, async move |this, cx| {
                let (changed, seen) = task.await;
                if !changed { return }
                let _ = this.update_in(cx, |this, w, cx| {
                    let Some(index) = this.tabs.iter().position(|tab| tab.id == id) else { return };
                    // Saved here in the meantime: that is the change.
                    if this.tabs[index].doc.as_ref().is_none_or(|doc| doc.text() != seen.text()) { return }
                    if this.tabs[index].dirty || !seen.path().exists() {
                        this.tabs[index].ask.get_or_insert(Ask::Changed { gone: !seen.path().exists() });
                        cx.notify();
                    } else {
                        this.take_theirs(index, w, cx);
                    }
                });
            }).detach();
        }
    }

    fn take_theirs(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.tabs[index].path().map(Path::to_owned) else { return };
        let opened = if self.quick { path.parent().map(Document::quick_note).unwrap_or_else(|| Document::open(&path)) } else { Document::open(&path) };
        match opened {
            Ok(doc) => {
                let text = doc.text().to_owned();
                let editor = self.tabs[index].editor.clone();
                let at = editor.read(cx).cursor_position();
                self.tabs[index].doc = Some(doc);
                // One step of undo brings back what was here.
                editor.update(cx, |editor, cx| {
                    editor.replace_all(text, w, cx);
                    editor.set_cursor_position(at, w, cx);
                });
                let tab = &mut self.tabs[index];
                (tab.dirty, tab.ask, tab.mine) = (false, None, false);
                if let Some(draft) = tab.draft.take() { draft.discard() }
                self.draw(index, cx);
            }
            Err(e) => self.note = Some((Tone::Bad, format!("The other version cannot be opened: {}", plain(&e)))),
        }
        cx.notify();
    }

    // ---- Tabs

    fn go(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        let before = self.tab().id;
        self.active = index.min(self.tabs.len() - 1);
        self.line = None;
        self.names.scroll_to_item(self.active);
        if self.tab().id != before { self.stop_finding(cx) }
        self.to_editor(w, cx);
    }

    fn to_editor(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.tab().view, View::Read | View::Changes) { self.focus.focus(w, cx) }
        else { self.tab().editor.clone().update(cx, |editor, cx| editor.focus(w, cx)) }
        cx.notify();
    }

    fn remove(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.stop_finding(cx);
        let tab = self.tabs.remove(index);
        if let Some(draft) = tab.draft { draft.discard() }
        if self.active > index || self.active >= self.tabs.len() { self.active = self.active.saturating_sub(1) }
        if !self.tabs.is_empty() { self.go(self.active, w, cx) }
    }

    fn close(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.quick || self.tabs.len() == 1 {
            if self.leave(w, cx) { w.remove_window() }
        } else if self.unsaved(index, cx) {
            self.ask_first(index, false, w, cx);
        } else {
            self.remove(index, w, cx);
        }
        cx.notify();
    }

    fn ask_first(&mut self, index: usize, window: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.active != index { self.go(index, w, cx) }
        self.tabs[index].ask = Some(Ask::Close { window });
        // The question hears the keys, not the text behind it.
        self.focus.focus(w, cx);
        cx.notify();
    }

    fn stay(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let index = self.active;
        self.tabs[index].ask = None;
        self.to_editor(w, cx);
    }

    fn unsaved(&mut self, index: usize, cx: &App) -> bool {
        let text = self.text_of(index, cx);
        let tab = &self.tabs[index];
        tab.dirty && text.as_ref() != tab.doc.as_ref().map(Document::text).unwrap_or_default()
    }

    /// Whether the window may close now. If not, it asks about the first text that would be lost.
    fn leave(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.quick {
            return !self.tabs[0].dirty || self.save(0, cx) || {
                if self.tabs[0].ask.is_none() { self.ask_first(0, true, w, cx) }
                false
            };
        }
        match (0..self.tabs.len()).find(|index| self.unsaved(*index, cx)) {
            Some(index) => {
                self.ask_first(index, true, w, cx);
                false
            }
            None => {
                for tab in &mut self.tabs { if let Some(draft) = tab.draft.take() { draft.discard() } }
                true
            }
        }
    }

    /// The answer has been given and carried out for one tab.
    fn closed(&mut self, index: usize, window: bool, w: &mut Window, cx: &mut Context<Self>) {
        if !window {
            if self.tabs.len() > 1 { self.remove(index, w, cx) } else { w.remove_window() }
        } else if self.leave(w, cx) {
            w.remove_window();
        }
    }

    fn save_and_close(&mut self, window: bool, w: &mut Window, cx: &mut Context<Self>) {
        let index = self.active;
        self.tabs[index].ask = None;
        if self.tabs[index].doc.is_none() { self.save_as(index, Some(window), w, cx) }
        else if self.save(index, cx) { self.closed(index, window, w, cx) }
    }

    fn drop_and_close(&mut self, window: bool, w: &mut Window, cx: &mut Context<Self>) {
        let index = self.active;
        let tab = &mut self.tabs[index];
        (tab.ask, tab.dirty) = (None, false);
        if let Some(draft) = tab.draft.take() { draft.discard() }
        if self.quick { w.remove_window() } else { self.closed(index, window, w, cx) }
    }

    // ---- Finding

    fn start_finding(&mut self, replace: bool, w: &mut Window, cx: &mut Context<Self>) {
        // What is selected, if it is a word or two, is what one looks for.
        let marked = self.tab().editor.read(cx).selected_value();
        let marked = Some(marked).filter(|text| !text.is_empty() && !text.contains('\n') && text.chars().count() < 100);
        if self.find.is_none() {
            let words = cx.new(|cx| InputState::new(w, cx).placeholder("Find"));
            let with = cx.new(|cx| InputState::new(w, cx).placeholder("Replace with"));
            cx.subscribe_in(&words, w, |this, _, event: &InputEvent, _, cx| if matches!(event, InputEvent::Change) { this.look_for(cx) }).detach();
            // Tab goes from one field to the other, before the toolkit takes it to the buttons between them.
            let pad = cx.entity().downgrade();
            let _tab = cx.intercept_keystrokes(move |event, w, cx| {
                let (key, m) = (&event.keystroke.key, event.keystroke.modifiers);
                if key != "tab" || m.control || m.alt || m.platform { return }
                let Some(pad) = pad.upgrade() else { return };
                let Some(find) = pad.read(cx).find.as_ref().filter(|find| find.replace) else { return };
                let (from, to) = if m.shift { (&find.with, &find.words) } else { (&find.words, &find.with) };
                if !from.focus_handle(cx).is_focused(w) { return }
                let to = to.clone();
                cx.stop_propagation();
                to.update(cx, |input, cx| input.focus(w, cx));
            });
            self.find = Some(Find { words, with, replace, exact: false, _tab });
        }
        let Some(find) = &mut self.find else { return };
        find.replace |= replace;
        find.words.clone().update(cx, |input, cx| {
            if let Some(marked) = marked { input.set_value(marked, w, cx) }
            input.focus(w, cx);
            let end = input.value().len();
            input.set_selected_range(0..end, cx);
        });
        self.look_for(cx);
    }

    /// Marks the words in the text, and goes to the first place from where the caret is.
    fn look_for(&mut self, cx: &mut Context<Self>) {
        let Some(find) = &self.find else { return };
        let (words, exact) = (find.words.read(cx).value(), find.exact);
        self.tab().editor.update(cx, |editor, cx| {
            editor.set_search_query(words.to_string(), !exact, cx);
            let places = editor.search_session().matcher.matched_ranges();
            let at = editor.selected_range().start;
            let first = places.partition_point(|place| place.start < at);
            // The matcher only goes one at a time: a text with more than these begins from the top.
            if places.len() > 1 {
                if first < places.len() && first < 2000 { for _ in 0..first { editor.next_search_match(cx); } }
                if first == 0 || first == places.len() { editor.next_search_match(cx); editor.previous_search_match(cx); }
            } else if !places.is_empty() {
                editor.next_search_match(cx);
            }
        });
        cx.notify();
    }

    fn another_match(&mut self, back: bool, cx: &mut Context<Self>) {
        self.tab().editor.update(cx, |editor, cx| if back { editor.previous_search_match(cx) } else { editor.next_search_match(cx) });
        cx.notify();
    }

    fn put_instead(&mut self, all: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(find) = &self.find else { return };
        let with = find.with.read(cx).value();
        let count = self.tab().editor.clone().update(cx, |editor, cx| {
            if all { editor.replace_all_search_matches(&with, w, cx) } else { editor.replace_current_search_match(&with, w, cx); 0 }
        });
        if all { self.say(match count { 0 => "Nothing to replace".into(), 1 => "Replaced once".into(), n => format!("Replaced {n} times") }, cx) }
        cx.notify();
    }

    fn stop_finding(&mut self, cx: &mut Context<Self>) {
        if self.find.take().is_none() { return }
        for tab in &self.tabs { tab.editor.update(cx, |editor, cx| editor.close_search(cx)) }
    }

    /// Back to the text, with what was found selected.
    fn end_finding(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.tab().editor.clone().update(cx, |editor, cx| {
            let found = editor.search_session().matcher.matched_ranges();
            let at = editor.search_session().matcher.current_match_index();
            if let Some(place) = found.get(at).cloned() { editor.set_selected_range(place, cx) }
        });
        self.stop_finding(cx);
        self.to_editor(w, cx);
    }

    /// True when the key was for the bar where one writes what to find.
    fn finding_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(find) = &self.find else { return false };
        let words = find.words.focus_handle(cx).is_focused(w);
        let with = find.with.focus_handle(cx).is_focused(w);
        let shift = e.keystroke.modifiers.shift;
        match e.keystroke.key.as_str() {
            "escape" => self.end_finding(w, cx),
            "f3" => self.another_match(shift, cx),
            "enter" if words => self.another_match(shift, cx),
            "enter" if with => self.put_instead(false, w, cx),
            "down" | "up" if words => self.another_match(e.keystroke.key == "up", cx),
            _ => return false,
        }
        true
    }

    // ---- Commands

    fn show(&mut self, view: View, w: &mut Window, cx: &mut Context<Self>) {
        let index = self.active;
        // Code is read as it is written.
        if matches!(view, View::Both | View::Read) && !self.tab().kind().is_some_and(Kind::rendered) { return }
        self.tabs[index].view = view;
        self.draw(index, cx);
        self.to_editor(w, cx);
    }

    fn act(&mut self, act: Act, w: &mut Window, cx: &mut Context<Self>) {
        let index = self.active;
        let editor = self.tab().editor.clone();
        match act {
            Act::New if self.quick => self.another(&[], cx),
            Act::New => { self.add(None, w, cx); }
            Act::Open => self.ask_open(w, cx),
            Act::Recent => self.recents(w, cx),
            Act::Save if self.tab().doc.is_none() => self.save_as(index, None, w, cx),
            Act::Save => { self.save(index, cx); }
            Act::SaveAs => self.save_as(index, None, w, cx),
            Act::Find | Act::Replace => {
                if matches!(self.tab().view, View::Read | View::Changes) { self.show(View::Write, w, cx) }
                self.start_finding(act == Act::Replace, w, cx);
            }
            Act::Line => {
                if matches!(self.tab().view, View::Read | View::Changes) { self.show(View::Write, w, cx) }
                let input = cx.new(|cx| InputState::new(w, cx).placeholder("Line number"));
                cx.subscribe_in(&input, w, |this, input, event, w, cx| if matches!(event, InputEvent::PressEnter { .. }) {
                    let line = input.read(cx).value().trim().parse::<u32>().ok();
                    this.line = None;
                    if let Some(line) = line {
                        this.tab().editor.clone().update(cx, |editor, cx| {
                            let last = editor.text().lines_len().saturating_sub(1) as u32;
                            editor.set_cursor_position(Position::new(line.saturating_sub(1).min(last), 0), w, cx);
                        });
                    }
                    this.to_editor(w, cx);
                }).detach();
                input.update(cx, |input, cx| input.focus(w, cx));
                self.line = Some(input);
            }
            Act::Undo | Act::Redo => {
                editor.update(cx, |editor, cx| editor.focus(w, cx));
                w.dispatch_action(if act == Act::Undo { Box::new(Undo) } else { Box::new(Redo) }, cx);
            }
            Act::Wrap | Act::Numbers => {
                if act == Act::Wrap { self.wrap = !self.wrap } else { self.numbers = !self.numbers }
                for tab in &self.tabs {
                    tab.editor.update(cx, |editor, cx| { editor.set_soft_wrap(self.wrap, w, cx); editor.set_line_number(self.numbers, w, cx) });
                }
                self.keep();
            }
            Act::Bigger | Act::Smaller | Act::Usual => {
                self.zoom = match act { Act::Bigger => self.zoom + 1., Act::Smaller => self.zoom - 1., _ => 0. }.clamp(-4., 26.);
                self.keep();
            }
            Act::Write => self.show(View::Write, w, cx),
            Act::Both => self.show(View::Both, w, cx),
            Act::Read => self.show(View::Read, w, cx),
            Act::Changes => self.show(if self.tab().view == View::Changes { View::Write } else { View::Changes }, w, cx),
            Act::Reveal => if let Some(path) = self.tab().path().map(Path::to_owned) {
                let mut command = program("varco-files");
                command.arg("--show").arg(path);
                self.launch(command, "Files", cx);
            },
            Act::CopyPath => if let Some(path) = self.tab().path() {
                cx.write_to_clipboard(ClipboardItem::new_string(path.display().to_string()));
                self.say("Path copied", cx);
            },
            Act::Close => self.close(index, w, cx),
        }
        cx.notify();
    }

    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let m = e.keystroke.modifiers;
        if varco_ui::menu::is_open(w, cx) { return }
        if let Some(Ask::Close { window }) = self.tab().ask {
            match e.keystroke.key.as_str() {
                "escape" => self.stay(w, cx),
                "enter" if self.focus.is_focused(w) => self.save_and_close(window, w, cx),
                "tab" | "enter" | "space" => return,
                _ => {}
            }
            return cx.stop_propagation();
        }
        if self.finding_key(e, w, cx) { return cx.stop_propagation() }
        let act = match e.keystroke.key.as_str() {
            "escape" if self.line.take().is_some() => { self.to_editor(w, cx); return cx.stop_propagation() }
            "escape" if self.tab().view != View::Write && self.focus.is_focused(w) => Act::Write,
            "tab" if m.control => {
                let count = self.tabs.len();
                self.go(if m.shift { (self.active + count - 1) % count } else { (self.active + 1) % count }, w, cx);
                return cx.stop_propagation();
            }
            _ if !m.control || m.alt => return,
            "w" => Act::Close,
            "n" | "t" => Act::New,
            "o" => Act::Open,
            "s" if m.shift => Act::SaveAs,
            "s" => Act::Save,
            "f" => Act::Find,
            "h" => Act::Replace,
            "g" => Act::Line,
            "p" if m.shift => if self.tab().view == View::Both { Act::Write } else { Act::Both },
            "p" => if self.tab().view == View::Read { Act::Write } else { Act::Read },
            "d" if m.shift => Act::Changes,
            "c" if m.shift => Act::CopyPath,
            "=" | "+" => Act::Bigger,
            "-" => Act::Smaller,
            "0" => Act::Usual,
            _ => return,
        };
        self.act(act, w, cx);
        cx.stop_propagation();
        w.prevent_default();
    }
}

/// Shows the window of the quick notes that is already there, or puts it away. True if there was one.
fn toggled(toggle: bool) -> bool {
    let Some(session) = varco_windows::Session::current() else { return false };
    let Ok((tasks, _)) = session.desktop() else { return false };
    let Some(task) = tasks.iter().find(|task| task.app == "varco-notepad" && task.title == QUICK) else { return false };
    let _ = if task.focused && toggle { session.minimize_focused() } else { session.activate(task.id) };
    true
}

fn main() {
    let mut args = env::args_os().skip(1).peekable();
    let toggle = args.next_if(|arg| arg == "--toggle").is_some();
    let new = args.next_if(|arg| arg == "--new").is_some();
    args.next_if(|arg| arg == "--");
    let files: Vec<PathBuf> = args.map(PathBuf::from).collect();
    let quick = toggle || !new && files.is_empty();
    if quick && toggled(toggle) { return }
    varco_ui::run(move |cx| {
        let options = WindowOptions {
            app_id: Some("varco-notepad".into()),
            window_bounds: if quick { titlebar::sized("varco-notepad-quick", size(px(620.), px(560.)), cx) } else { titlebar::sized("varco-notepad", size(px(860.), px(640.)), cx) },
            window_min_size: Some(size(px(400.), px(300.))),
            ..titlebar::options(if quick { QUICK } else { "Notepad" })
        };
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        open_window(options, cx, move |w, cx| cx.new(|cx| {
            cx.observe_window_appearance(w, |_, _, cx| cx.notify()).detach();
            Pad::new(quick, files, w, cx)
        })).expect("open Notepad");
        cx.activate(true);
    });
}

#[cfg(test)]
mod tests {
    use super::suggested;

    #[test]
    fn a_text_suggests_its_name() {
        assert_eq!(suggested(""), "Untitled.txt");
        assert_eq!(suggested("\n  Buy: milk/bread, eggs\nmore"), "Buy milk bread eggs.txt");
        assert_eq!(suggested("# Trip to the sea\n\n- [ ] towels"), "Trip to the sea.md");
        assert_eq!(suggested("one two three four five six seven eight nine ten eleven"), "one two three four five six seven eight.txt");
    }
}

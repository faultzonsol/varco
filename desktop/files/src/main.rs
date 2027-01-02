//! Varco Files: the person's folders, with the mouse or the keyboard. Every command is one `Act`,
//! which a key, a button and the menu all share. Whatever reads or writes the disk is on a worker.

mod applications;
mod band;
mod clip;
mod folder;
mod places;
mod quick;
mod view;

use band::{Band, Grid};
use folder::{At, Item, Sort, arrange, items_of, location, resolve};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;
use places::Place;
use varco_programs::appimage;
use varco_system::disks::Disk;
use quick::{Content, Image};
use serde_json::json;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};
use varco_documents::transfer::{self, Clash, Done, Outcome, Progress, display_name, plain};
use varco_documents::trash::{Bin, Trashed, decode, encode};
use varco_documents::{Kind, archive, choose::program, store};
use varco_ui::controls::{Tone, foot_clock};
use varco_ui::titlebar;

/// Everything a person can ask for.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Act {
    Open, Look, Edit, Rename, Copy, Cut, Paste, Duplicate, Trash, Delete, Restore, EmptyTrash, Undo, SelectAll,
    Extract, Compress, NewFolder, NewFile, NewWindow, Terminal, CopyPath, Pin, Unpin, Reveal,
    Back, Forward, Up, Home, Location, Search, Refresh, Hidden, Grid, List, Order(Sort), Menu,
}

/// This window answers another program: which files to open, or where to save.
#[derive(Clone, Copy, PartialEq)]
enum Choose { File, Files, Folder, Save }

#[derive(Clone, Copy, PartialEq)]
enum Step { Visit, Back, Forward, Stay }

enum Edit {
    Location,
    Rename(PathBuf),
}

/// A question that stops the window until it is answered.
enum Ask {
    Clash { sources: Vec<PathBuf>, dir: PathBuf, keep: bool, taken: Vec<PathBuf>, folders: bool },
    Delete(Vec<Item>),
    EmptyTrash,
    Overwrite(PathBuf),
}

enum Undo {
    Moved(Vec<Done>),
    Copied(Vec<Done>),
    Trashed(Vec<Trashed>),
    Renamed { from: PathBuf, to: PathBuf },
    Created(PathBuf),
}

struct Note {
    tone: Tone,
    text: String,
    undo: bool,
    /// The pointer is over it.
    held: bool,
}

struct Job {
    id: usize,
    label: String,
    since: Instant,
    progress: Arc<Progress>,
}

struct Quick {
    path: PathBuf,
    content: Content,
    stop: Arc<AtomicBool>,
}

struct Search {
    words: String,
    stop: Arc<AtomicBool>,
    running: bool,
    more: bool,
}

struct Files {
    home: PathBuf,
    bin: Bin,
    choose: Option<Choose>,
    at: At,
    back: Vec<At>,
    forward: Vec<At>,
    /// Counts what was asked to be shown: an answer that comes late is dropped.
    turn: usize,
    loading: bool,
    items: Vec<Item>,
    hidden: usize,
    free: Option<u64>,
    stamp: Option<(u64, i64, i64)>,
    trash_changes: u64,
    selected: HashSet<PathBuf>,
    /// Where the keyboard is, and where a selection with Shift began.
    cursor: usize,
    anchor: usize,
    typed: String,
    typed_at: Instant,
    grid: bool,
    sort: Sort,
    down: bool,
    show_hidden: bool,
    pinned: Vec<PathBuf>,
    personal: Vec<Place>,
    disks: Vec<Place>,
    edit: Option<Edit>,
    input: Entity<InputState>,
    search: Option<Search>,
    search_input: Entity<InputState>,
    name_input: Entity<InputState>,
    ask: Option<Ask>,
    /// The column of places, over the list: in a narrow window it is not beside it.
    places: bool,
    quick: Option<Quick>,
    note: Option<Note>,
    /// How many messages there were: the clock of an old one leaves the new one alone.
    said: usize,
    jobs: Vec<Job>,
    undo: Vec<Undo>,
    /// Shown fainter until they are pasted.
    cut: HashSet<PathBuf>,
    small: HashMap<PathBuf, (Option<std::time::SystemTime>, Option<Image>)>,
    wanted: Vec<Item>,
    drawing: usize,
    retired: Vec<Image>,
    /// The name of a file clicked while saving, for the field, which only the window can change.
    take_name: Option<String>,
    on_item: bool,
    /// The press was on the picture or the name of an item: it may drag it.
    gripped: bool,
    band: Option<Band>,
    /// Where the list is in the window.
    area: Rc<Cell<Bounds<Pixels>>>,
    /// How the grid is laid out now. `None`: it is a list.
    tiles: Option<Grid>,
    scroll: UniformListScrollHandle,
    quick_scroll: ScrollHandle,
    focus: FocusHandle,
    title: String,
}

fn quoted(paths: &[PathBuf]) -> String {
    match paths {
        [one] => format!("“{}”", display_name(one)),
        _ => items_of(paths.len()),
    }
}

impl Files {
    fn new(choose: Option<Choose>, name: String, start: Option<PathBuf>, look: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let home = std::env::home_dir().unwrap_or_else(|| PathBuf::from("/"));
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let input = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => this.submit(window, cx),
            // As everywhere: a new name counts also when one clicks elsewhere.
            InputEvent::Blur if matches!(this.edit, Some(Edit::Rename(_))) && window.is_window_active() => this.submit(window, cx),
            InputEvent::Blur if window.is_window_active() => {
                this.edit = None;
                cx.notify();
            }
            _ => {}
        }).detach();
        let search_input = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe_in(&search_input, window, |this, input, event: &InputEvent, window, cx| match event {
            InputEvent::Change => {
                let words = input.read(cx).value().to_string();
                this.look_for(words, cx);
            }
            InputEvent::PressEnter { .. } => this.to_list(window, cx),
            _ => {}
        }).detach();
        let name_input = cx.new(|cx| InputState::new(window, cx).default_value(name).placeholder("Name"));
        cx.subscribe_in(&name_input, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => this.choose_now(window, cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        }).detach();

        let kept = store::load("files");
        let bin = Bin::user().unwrap_or_else(|_| Bin::at(home.join(".local/share/Trash")));
        let mut files = Self {
            bin, choose, at: At::Folder(home.clone()), back: vec![], forward: vec![], turn: 0, loading: false,
            items: vec![], hidden: 0, free: None, stamp: None, trash_changes: 0,
            selected: HashSet::new(), cursor: 0, anchor: 0, typed: String::new(), typed_at: Instant::now(),
            grid: kept["grid"].as_bool().unwrap_or_default(),
            sort: Sort::ALL.iter().find(|(_, name)| kept["sort"] == *name).map(|(sort, _)| *sort).unwrap_or_default(),
            down: kept["reversed"].as_bool().unwrap_or_default(),
            show_hidden: kept["hidden"].as_bool().unwrap_or_default(),
            pinned: kept["pinned"].as_array().into_iter().flatten().filter_map(|path| Some(decode(path.as_str()?))).collect(),
            personal: places::personal(&home), disks: places::disks(), home: home.clone(),
            edit: None, input, search: None, search_input, name_input, ask: None, places: false, quick: None, note: None, said: 0,
            jobs: vec![], undo: vec![], cut: HashSet::new(), small: HashMap::new(), wanted: vec![], drawing: 0, retired: vec![],
            take_name: None, on_item: false, gripped: false, band: None, area: Rc::default(), tiles: None, scroll: UniformListScrollHandle::new(), quick_scroll: ScrollHandle::new(), focus, title: String::new(),
        };
        let start = start.map(|path| std::path::absolute(&path).unwrap_or(path)).unwrap_or(home);
        files.go(start, look, cx);
        // The name is what a person came to write, without the ending.
        if files.choose == Some(Choose::Save) {
            files.name_input.update(cx, |input, cx| {
                input.focus(window, cx);
                let name = input.value();
                input.set_selected_range(0..name.rfind('.').filter(|at| *at > 0).unwrap_or(name.len()), cx);
            });
        }

        cx.observe_window_activation(window, |this, window, cx| if window.is_window_active() { this.check(cx) }).detach();
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(1500)).await;
            if this.update(cx, |this, cx| this.check(cx)).is_err() { break }
        }).detach();
        files
    }

    // ---- What is on show

    /// A folder, or the folder of a file, which a file named on the command line also opens to look at.
    fn go(&mut self, path: PathBuf, look: bool, cx: &mut Context<Self>) {
        let task = cx.background_executor().spawn(async move { resolve(path) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok((dir, file)) => {
                    let quick = look && file.is_some();
                    this.show(At::Folder(dir), Step::Visit, file.into_iter().collect(), quick, cx);
                }
                Err(e) => {
                    this.fail(if e.kind() == std::io::ErrorKind::NotFound { "There is nothing at this place. Check how it is written".into() } else { format!("This place cannot be opened: {}", plain(&e)) }, cx);
                    if this.turn == 0 { this.show(this.at.clone(), Step::Stay, vec![], false, cx) }
                }
            });
        }).detach();
    }

    fn show(&mut self, at: At, step: Step, select: Vec<PathBuf>, look: bool, cx: &mut Context<Self>) {
        self.turn += 1;
        self.loading = true;
        self.places = false;
        let (turn, bin, hidden, sort, down, changes) = (self.turn, self.bin.clone(), self.show_hidden, self.sort, self.down, self.trash_changes);
        let place = at.clone();
        let task = cx.background_executor().spawn(async move {
            // The stamp first: a change while reading is then seen at the next look.
            let stamp = folder::stamp(&place, changes);
            let listing = folder::list(&place, hidden, &bin).map(|mut listing| {
                if place != At::Trash || sort != Sort::Name { arrange(&mut listing.items, sort, down) }
                listing
            });
            let free = if let At::Folder(dir) = &place { transfer::free_space(dir) } else { None };
            (listing, stamp, free)
        });
        cx.spawn(async move |this, cx| {
            let (listing, stamp, free) = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.turn != turn { return }
                this.loading = false;
                match listing {
                    Ok(listing) => {
                        let moved = this.at != at;
                        match step {
                            Step::Visit if moved => {
                                this.back.push(this.at.clone());
                                this.forward.clear();
                            }
                            Step::Back => {
                                this.back.pop();
                                this.forward.push(this.at.clone());
                            }
                            Step::Forward => {
                                this.forward.pop();
                                this.back.push(this.at.clone());
                            }
                            _ => {}
                        }
                        // Going up or back, one is where one came from.
                        let from = if let At::Folder(dir) = &this.at { Some(dir.clone()) } else { None };
                        this.at = at;
                        if moved {
                            this.stop_search();
                            this.search = None;
                            this.retired.extend(this.small.drain().filter_map(|(_, (_, image))| image));
                            this.wanted.clear();
                        }
                        (this.hidden, this.stamp, this.free) = (listing.hidden, stamp, free);
                        let keep = if !select.is_empty() { select } else if moved { from.into_iter().collect() } else { this.selected.drain().collect() };
                        this.put_items(listing.items, keep, cx);
                        if moved && this.selected.is_empty() { this.scroll.scroll_to_item(0, ScrollStrategy::Top) }
                        if look { this.look(cx) }
                    }
                    Err(e) => {
                        let name = match &at { At::Folder(dir) => display_name(dir), At::Trash => "The trash".into() };
                        // The folder on show was removed: go to the nearest one that is left.
                        if step == Step::Stay && e.kind() == std::io::ErrorKind::NotFound
                            && let At::Folder(dir) = &at
                            && let Some(parent) = dir.ancestors().skip(1).find(|dir| dir.is_dir())
                        {
                            this.show(At::Folder(parent.to_owned()), Step::Visit, vec![], false, cx);
                        }
                        this.stamp = stamp;
                        this.fail(format!("“{name}” cannot be opened: {}", plain(&e)), cx);
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn put_items(&mut self, items: Vec<Item>, select: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.items = items;
        let wanted: HashSet<PathBuf> = select.into_iter().collect();
        let first = self.items.iter().position(|item| wanted.contains(&item.path));
        self.selected = if wanted.len() > 1 { self.items.iter().filter(|item| wanted.contains(&item.path)).map(|item| item.path.clone()).collect() }
            else { first.map(|index| self.items[index].path.clone()).into_iter().collect() };
        self.cursor = first.unwrap_or(self.cursor.min(self.items.len().saturating_sub(1)));
        self.anchor = self.cursor;
        if first.is_some() { self.scroll_to(self.cursor) }
        cx.notify();
    }

    /// In order again, with the cursor on the item it was on.
    fn arrange(&mut self, cx: &mut Context<Self>) {
        let at = |this: &Self, index: usize| this.items.get(index).map(|item| item.path.clone());
        let (cursor, anchor) = (at(self, self.cursor), at(self, self.anchor));
        arrange(&mut self.items, self.sort, self.down);
        let find = |this: &Self, path: Option<PathBuf>| path.and_then(|path| this.items.iter().position(|item| item.path == path)).unwrap_or(0);
        (self.cursor, self.anchor) = (find(self, cursor), find(self, anchor));
        cx.notify();
    }

    fn reload(&mut self, select: Vec<PathBuf>, cx: &mut Context<Self>) {
        if self.search.is_some() { self.search_again(cx) } else { self.show(self.at.clone(), Step::Stay, select, false, cx) }
    }

    /// Makes the files of a disk reachable, then goes there.
    fn mount(&mut self, disk: Disk, cx: &mut Context<Self>) {
        let open = cx.background_executor().spawn(async move { disk.open().map_err(|error| error.to_string()) });
        cx.spawn(async move |this, cx| {
            let opened = open.await;
            let _ = this.update(cx, |this, cx| match opened {
                Ok(path) => { this.check(cx); this.go(path, false, cx) }
                Err(error) => this.fail(format!("This disk cannot be opened: {error}"), cx),
            });
        }).detach();
    }

    fn eject(&mut self, disk: Disk, cx: &mut Context<Self>) {
        // A folder in sight would keep the disk in use.
        if let (At::Folder(dir), Some(path)) = (&self.at, &disk.path) && dir.starts_with(path) { self.go(self.home.clone(), false, cx); }
        self.say(Tone::Info, format!("Writing to {}. Wait before you unplug it.", disk.name), false, cx);
        let (name, away) = (disk.name.clone(), disk.away);
        let gone = cx.background_executor().spawn(async move { disk.eject().map_err(|error| error.to_string()) });
        cx.spawn(async move |this, cx| {
            let gone = gone.await;
            let _ = this.update(cx, |this, cx| {
                match gone {
                    Ok(()) if away => this.say(Tone::Good, format!("You can unplug {name}."), false, cx),
                    Ok(()) => this.say(Tone::Good, format!("{name} is closed."), false, cx),
                    Err(error) if error.contains("busy") => this.fail(format!("{name} is in use. Close what has files open on it, then try again."), cx),
                    Err(error) => this.fail(format!("{name} cannot be let go: {error}"), cx),
                }
                this.check(cx);
            });
        }).detach();
    }

    /// Follows what other programs do in the folder.
    fn check(&mut self, cx: &mut Context<Self>) {
        if self.loading || self.search.is_some() || matches!(self.edit, Some(Edit::Rename(_))) || self.at == At::Trash { return }
        let (at, seen, turn, changes, home) = (self.at.clone(), self.stamp, self.turn, self.trash_changes, self.home.clone());
        let task = cx.background_executor().spawn(async move { (folder::stamp(&at, changes), places::disks(), places::personal(&home)) });
        cx.spawn(async move |this, cx| {
            let (stamp, disks, personal) = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.disks != disks || this.personal.len() != personal.len() { cx.notify() }
                (this.disks, this.personal) = (disks, personal);
                let renaming = matches!(this.edit, Some(Edit::Rename(_)));
                if this.turn == turn && stamp != seen && !renaming { this.reload(vec![], cx) }
            });
        }).detach();
    }

    // ---- Search

    fn stop_search(&mut self) {
        if let Some(search) = &self.search { search.stop.store(true, Relaxed) }
    }

    fn look_for(&mut self, words: String, cx: &mut Context<Self>) {
        let Some(search) = &self.search else { return };
        if search.words == words { return }
        self.stop_search();
        let stop = Arc::new(AtomicBool::new(false));
        let running = !words.trim().is_empty();
        self.search = Some(Search { words: words.clone(), stop: stop.clone(), running, more: false });
        if !running {
            self.show(self.at.clone(), Step::Stay, vec![], false, cx);
            return;
        }
        let At::Folder(root) = self.at.clone() else { return };
        self.turn += 1;
        self.loading = false;
        let (turn, hidden) = (self.turn, self.show_hidden);
        let found: Arc<std::sync::Mutex<Vec<Item>>> = Arc::default();
        let (out, ended) = (found.clone(), Arc::new(AtomicBool::new(false)));
        let end = ended.clone();
        let task = cx.background_executor().spawn(async move {
            // Wait for the next letter before reading the disk.
            std::thread::sleep(Duration::from_millis(120));
            let whole = folder::search(&root, &words, hidden, &stop, |item| out.lock().unwrap_or_else(|e| e.into_inner()).push(item));
            end.store(true, Relaxed);
            whole
        });
        cx.spawn(async move |this, cx| {
            let mut first = true;
            loop {
                let last = ended.load(Relaxed);
                let batch = std::mem::take(&mut *found.lock().unwrap_or_else(|e| e.into_inner()));
                let go = this.update(cx, |this, cx| {
                    if this.turn != turn { return false }
                    if first && (last || !batch.is_empty()) {
                        first = false;
                        this.hidden = 0;
                        this.put_items(batch, vec![], cx);
                        this.cursor = 0;
                        this.arrange(cx);
                    } else if !batch.is_empty() {
                        this.items.extend(batch);
                        this.arrange(cx);
                    }
                    true
                }).unwrap_or(false);
                if !go || last { break }
                cx.background_executor().timer(Duration::from_millis(80)).await;
            }
            let whole = task.await;
            let _ = this.update(cx, |this, cx| if this.turn == turn && let Some(search) = &mut this.search {
                (search.running, search.more) = (false, !whole);
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn search_again(&mut self, cx: &mut Context<Self>) {
        let words = self.search.as_mut().map(|search| std::mem::take(&mut search.words)).unwrap_or_default();
        if words.trim().is_empty() { self.show(self.at.clone(), Step::Stay, vec![], false, cx) } else { self.look_for(words, cx) }
    }

    fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_search();
        self.search = None;
        self.to_list(window, cx);
        self.show(self.at.clone(), Step::Stay, vec![], false, cx);
    }

    // ---- Selection

    fn to_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        if self.selected.is_empty() && !self.items.is_empty() { self.select(self.cursor.min(self.items.len() - 1), cx) }
    }

    fn scroll_to(&self, index: usize) {
        self.scroll.scroll_to_item(self.tiles.map_or(index, |grid| index / grid.columns), ScrollStrategy::Nearest);
    }

    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(item) = self.items.get(index) else { return };
        self.selected = HashSet::from([item.path.clone()]);
        (self.cursor, self.anchor) = (index, index);
        self.after_select(cx);
    }

    fn after_select(&mut self, cx: &mut Context<Self>) {
        self.scroll_to(self.cursor);
        if self.choose == Some(Choose::Save) && let [item] = &self.chosen()[..] && !item.folder {
            self.take_name = Some(item.name.clone());
        }
        if self.quick.is_some() { self.look(cx) }
        cx.notify();
    }

    fn reach(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.items.is_empty() { return }
        let index = index.min(self.items.len() - 1);
        let (from, to) = (self.anchor.min(index), self.anchor.max(index));
        self.selected = self.items[from..=to.min(self.items.len() - 1)].iter().map(|item| item.path.clone()).collect();
        self.cursor = index;
        self.after_select(cx);
    }

    fn click(&mut self, index: usize, event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.items.get(index).map(|item| item.path.clone()) else { return };
        let m = event.modifiers();
        let many = !matches!(self.choose, Some(Choose::File | Choose::Folder | Choose::Save));
        if m.control && many {
            if !self.selected.remove(&path) { self.selected.insert(path); }
            (self.cursor, self.anchor) = (index, index);
            self.after_select(cx);
        } else if m.shift && many {
            self.reach(index, cx);
        } else if event.click_count() == 2 {
            self.act(Act::Open, window, cx);
        } else {
            self.select(index, cx);
        }
    }

    /// In the order of the list.
    fn chosen(&self) -> Vec<Item> {
        if self.selected.is_empty() { return vec![] }
        self.items.iter().filter(|item| self.selected.contains(&item.path)).cloned().collect()
    }

    fn chosen_paths(&self) -> Vec<PathBuf> {
        self.chosen().into_iter().map(|item| item.path).collect()
    }

    /// Letters typed quickly one after the other are the beginning of a name.
    fn type_ahead(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.typed_at.elapsed() > Duration::from_millis(1000) { self.typed.clear() }
        self.typed_at = Instant::now();
        self.typed.push_str(&text.to_lowercase());
        // The same letter again goes to the next name with it.
        let again = self.typed.chars().count() > 1 && self.typed.chars().all(|c| self.typed.starts_with(c));
        let (word, from) = if again { (&self.typed[..self.typed.chars().next().map_or(0, char::len_utf8)], self.cursor + 1) }
            else { (&*self.typed, if self.typed.chars().count() == 1 { self.cursor + 1 } else { self.cursor }) };
        let count = self.items.len();
        let found = (0..count).map(|step| (from + step) % count).find(|index| self.items[*index].name.to_lowercase().starts_with(word));
        if let Some(index) = found { self.select(index, cx) }
    }

    // ---- Messages

    fn say(&mut self, tone: Tone, text: String, undo: bool, cx: &mut Context<Self>) {
        self.note = Some(Note { tone, text, undo, held: false });
        self.said += 1;
        cx.notify();
        // What went wrong waits to be read.
        if matches!(tone, Tone::Warning | Tone::Bad) { return }
        let said = self.said;
        foot_clock(cx, move |this| this.note.as_ref().filter(|_| this.said == said).map(|note| note.held), |this| this.note = None);
    }

    fn fail(&mut self, text: String, cx: &mut Context<Self>) {
        self.say(Tone::Bad, text, false, cx);
    }

    // ---- Changes on the disk

    /// Runs `work` on a worker with a bar and a way to stop it, then `done` here.
    fn job<T: Send + 'static>(
        &mut self, label: String, work: impl FnOnce(&Bin, &Progress) -> T + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static, cx: &mut Context<Self>,
    ) {
        let progress = Arc::new(Progress::default());
        let id = self.jobs.iter().map(|job| job.id + 1).max().unwrap_or_default();
        self.jobs.push(Job { id, label, since: Instant::now(), progress: progress.clone() });
        let bin = self.bin.clone();
        let (send, receive) = std::sync::mpsc::sync_channel(1);
        // A thread of its own: a long copy must not hold up the reading of folders.
        let started = std::thread::Builder::new().name("files".into()).spawn(move || { let _ = send.send(work(&bin, &progress)); });
        if let Err(e) = started {
            self.jobs.retain(|job| job.id != id);
            self.fail(plain(&e), cx);
            return;
        }
        cx.spawn(async move |this, cx| {
            let result = loop {
                match receive.try_recv() {
                    Ok(result) => break Some(result),
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => break None,
                    Err(_) => {}
                }
                cx.background_executor().timer(Duration::from_millis(60)).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() { return }
            };
            let _ = this.update(cx, |this, cx| {
                this.jobs.retain(|job| job.id != id);
                this.trash_changes += 1;
                match result {
                    Some(result) => done(this, result, cx),
                    None => this.fail("The operation stopped unexpectedly. Look at the folder before trying again".into(), cx),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn report(&mut self, outcome: Outcome, keep: bool, dir: &Path, cx: &mut Context<Self>) {
        let done = outcome.done.len();
        let paths: Vec<PathBuf> = outcome.done.iter().map(|done| done.to.clone()).collect();
        if done > 0 {
            self.undo.push(if keep { Undo::Copied(outcome.done) } else { Undo::Moved(outcome.done) });
        }
        if let Some((path, why)) = outcome.failed.first() {
            let more = if outcome.failed.len() > 1 { format!(" and {} more", outcome.failed.len() - 1) } else { String::new() };
            self.fail(format!("“{}”{more} could not be {}: {why}", display_name(path), if keep { "copied" } else { "moved" }), cx);
        } else if outcome.cancelled {
            self.say(Tone::Info, if done > 0 { format!("Stopped after {}", items_of(done)) } else { "Stopped. Nothing was changed".into() }, done > 0, cx);
        } else if done > 0 {
            self.say(Tone::Good, format!("{} {} to {}", if keep { "Copied" } else { "Moved" }, quoted(&paths), self.name_of(dir)), true, cx);
        }
        let here = matches!(&self.at, At::Folder(at) if at.canonicalize().is_ok_and(|at| dir.canonicalize().is_ok_and(|dir| at == dir)));
        self.reload(if here { paths } else { vec![] }, cx);
    }

    /// Asks first when a name is taken.
    fn transfer(&mut self, sources: Vec<PathBuf>, dir: PathBuf, keep: bool, clash: Option<Clash>, cx: &mut Context<Self>) {
        if sources.is_empty() { return }
        self.note = None;
        if clash.is_none() {
            let (from, to) = (sources.clone(), dir.clone());
            let task = cx.background_executor().spawn(async move {
                let taken = transfer::clashes(&from, &to);
                let folders = taken.iter().any(|path| transfer::joins(path, &to));
                (taken, folders)
            });
            cx.spawn(async move |this, cx| {
                let (taken, folders) = task.await;
                let _ = this.update(cx, |this, cx| {
                    if taken.is_empty() { this.transfer(sources, dir, keep, Some(Clash::KeepBoth), cx) }
                    else { this.ask = Some(Ask::Clash { sources, dir, keep, taken, folders }) }
                    cx.notify();
                });
            }).detach();
            return;
        }
        let clash = clash.unwrap_or(Clash::KeepBoth);
        let label = format!("{} {} to {}", if keep { "Copying" } else { "Moving" }, quoted(&sources), self.name_of(&dir));
        let to = dir.clone();
        self.job(label, move |bin, progress| {
            if keep { transfer::copy_into(&sources, &to, clash, bin, progress) } else { transfer::move_into(&sources, &to, clash, bin, progress) }
        }, move |this, outcome, cx| this.report(outcome, keep, &dir, cx), cx);
    }

    /// Takes what is in the chosen archives out, beside each of them.
    fn extract(&mut self, cx: &mut Context<Self>) {
        let files: Vec<_> = self.chosen().into_iter().filter(Item::archive).map(|item| item.path).collect();
        if files.is_empty() { return }
        self.close_look(cx);
        self.note = None;
        for file in files {
            let Some(dir) = file.parent().map(Path::to_owned) else { continue };
            let name = display_name(&file);
            self.job(format!("Extracting “{name}”"), move |_, progress| archive::extract(&file, &dir, progress), move |this, result, cx| match result {
                Ok(done) => {
                    this.undo.push(Undo::Created(done.to.clone()));
                    let made = quoted(std::slice::from_ref(&done.to));
                    match done.left_out {
                        0 => this.say(Tone::Good, format!("Extracted to {made}"), true, cx),
                        n => this.say(Tone::Warning, format!("Extracted to {made}. {} left out: {} not safe to create", items_of(n), if n == 1 { "it was" } else { "they were" }), true, cx),
                    }
                    this.reload(vec![done.to], cx);
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => this.say(Tone::Info, "Stopped. Nothing was extracted".into(), false, cx),
                Err(e) => this.fail(format!("“{name}” could not be extracted: {}", plain(&e)), cx),
            }, cx);
        }
    }

    fn compress(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        let chosen = self.chosen();
        let name = match &chosen[..] {
            [] => return,
            [one] if one.folder => one.name.clone(),
            [one] => one.path.file_stem().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default(),
            _ => "Archive".into(),
        };
        let sources: Vec<_> = chosen.into_iter().map(|item| item.path).collect();
        self.note = None;
        self.job(format!("Compressing {}", quoted(&sources)), move |_, progress| archive::compress(&sources, &dir, &name, progress), |this, result, cx| match result {
            Ok(to) => {
                this.undo.push(Undo::Created(to.clone()));
                this.say(Tone::Good, format!("Compressed to {}", quoted(std::slice::from_ref(&to))), true, cx);
                this.reload(vec![to], cx);
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => this.say(Tone::Info, "Stopped. Nothing was compressed".into(), false, cx),
            Err(e) => this.fail(format!("Nothing was compressed: {}", plain(&e)), cx),
        }, cx);
    }

    fn trash(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if paths.is_empty() { return }
        let label = format!("Moving {} to the trash", quoted(&paths));
        self.note = None;
        self.job(label, move |bin, _| {
            let mut put = Vec::new();
            let mut failed = Vec::new();
            for path in paths {
                match bin.put(&path) {
                    Ok(item) => put.push(item),
                    Err(e) => failed.push((path, plain(&e))),
                }
            }
            (put, failed)
        }, |this, (put, failed), cx| {
            let names: Vec<_> = put.iter().map(|item| item.original.clone()).collect();
            if !put.is_empty() { this.undo.push(Undo::Trashed(put)) }
            match failed.first() {
                Some((path, why)) => this.fail(format!("“{}” could not go to the trash: {why}", display_name(path)), cx),
                None => this.say(Tone::Good, format!("Moved {} to the trash", quoted(&names)), true, cx),
            }
            this.selected.clear();
            this.reload(vec![], cx);
        }, cx);
    }

    fn delete(&mut self, items: Vec<Item>, cx: &mut Context<Self>) {
        let paths: Vec<_> = items.iter().map(|item| item.path.clone()).collect();
        self.job(format!("Deleting {}", quoted(&paths)), move |bin, _| {
            items.into_iter().filter_map(|item| {
                let result = match &item.trashed { Some(trashed) => bin.purge(trashed), None => transfer::remove(&item.path) };
                result.err().map(|e| (item.name, plain(&e)))
            }).collect::<Vec<_>>()
        }, |this, failed, cx| {
            if let Some((name, why)) = failed.first() { this.fail(format!("“{name}” could not be deleted: {why}"), cx) }
            this.selected.clear();
            this.reload(vec![], cx);
        }, cx);
    }

    fn restore(&mut self, cx: &mut Context<Self>) {
        let items: Vec<_> = self.chosen().into_iter().filter_map(|item| item.trashed).collect();
        if items.is_empty() { return }
        self.job("Restoring".into(), move |bin, _| {
            let mut back = Vec::new();
            let mut failed = None;
            for item in items {
                match bin.restore(&item) {
                    Ok(path) => back.push(path),
                    Err(e) => { failed.get_or_insert((display_name(&item.original), plain(&e))); }
                }
            }
            (back, failed)
        }, |this, (back, failed), cx| {
            match failed {
                Some((name, why)) => this.fail(format!("“{name}” could not be restored: {why}"), cx),
                None => {
                    let place = back.first().and_then(|path| path.parent()).map(|dir| this.name_of(dir)).unwrap_or_default();
                    this.say(Tone::Good, if back.len() == 1 { format!("{} is back in {place}", quoted(&back)) } else { format!("{} are back where they were", items_of(back.len())) }, false, cx);
                }
            }
            this.selected.clear();
            this.reload(vec![], cx);
        }, cx);
    }

    fn undo(&mut self, cx: &mut Context<Self>) {
        let Some(last) = self.undo.pop() else { return };
        self.note = None;
        self.job("Undoing".into(), move |bin, progress| {
            let mut back = Vec::new();
            let mut failed = None;
            let mut step = |path: PathBuf, result: std::io::Result<()>| match result {
                Ok(()) => back.push(path),
                Err(e) => { failed.get_or_insert(format!("“{}” could not go back: {}", display_name(&path), plain(&e))); }
            };
            match last {
                Undo::Moved(all) => for done in all.into_iter().rev() {
                    let result = transfer::move_back(&done, bin, progress);
                    step(done.from, result);
                },
                Undo::Copied(all) => for done in all.into_iter().rev() {
                    let result = transfer::copy_back(&done, bin);
                    step(done.from, result);
                },
                Undo::Trashed(all) => for item in all {
                    let result = bin.restore(&item).map(drop);
                    step(item.original, result);
                },
                Undo::Renamed { from, to } => {
                    let result = transfer::rename(&to, &from.file_name().unwrap_or_default().to_string_lossy()).map(drop);
                    step(from, result);
                }
                Undo::Created(path) => {
                    let result = bin.put(&path).map(drop);
                    step(path, result);
                }
            }
            (back, failed)
        }, |this, (back, failed), cx| {
            match failed {
                Some(why) => this.fail(why, cx),
                None => this.say(Tone::Info, "Undone".into(), false, cx),
            }
            this.reload(back, cx);
        }, cx);
    }

    fn create(&mut self, folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        let At::Folder(dir) = &self.at else { return };
        let dir = dir.clone();
        let path = transfer::free_name(&dir, if folder { "New folder" } else { "New file.txt" }.as_ref(), folder);
        let made = if folder { std::fs::create_dir(&path) } else { std::fs::OpenOptions::new().write(true).create_new(true).open(&path).map(drop) };
        if let Err(e) = made {
            self.fail(format!("Nothing can be created here: {}", plain(&e)), cx);
            return;
        }
        self.undo.push(Undo::Created(path.clone()));
        // It is in the list at once, ready for its name: the list is read again when it has one.
        self.stop_search();
        self.search = None;
        // What was being read does not have it yet.
        self.turn += 1;
        self.loading = false;
        self.items.insert(0, Item::read(path));
        self.select(0, cx);
        self.start_rename(window, cx);
    }

    // ---- Names and places

    fn edit_text(&mut self, edit: Edit, text: String, select: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.edit = Some(edit);
        self.input.update(cx, |input, cx| {
            let end = select.unwrap_or(text.len());
            input.set_value(text, window, cx);
            input.focus(window, cx);
            input.set_selected_range(0..end, cx);
        });
        cx.notify();
    }

    fn start_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let [item] = &self.chosen()[..] else { return };
        let Some(name) = item.path.file_name().and_then(|name| name.to_str()) else {
            self.fail("This name is not text and cannot be changed here".into(), cx);
            return;
        };
        // The ending says what the file is: only the rest is ready to be typed over.
        let stem = if item.folder { name.len() } else { name.rfind('.').filter(|at| *at > 0).unwrap_or(name.len()) };
        self.edit_text(Edit::Rename(item.path.clone()), name.to_owned(), Some(stem), window, cx);
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let value = self.input.read(cx).value().to_string();
        match self.edit.take() {
            Some(Edit::Location) => {
                self.focus.focus(window, cx);
                let here = if let At::Folder(dir) = &self.at { dir.clone() } else { self.home.clone() };
                self.go(location(&value, &here, &self.home), false, cx);
            }
            Some(Edit::Rename(path)) => {
                self.focus.focus(window, cx);
                match transfer::rename(&path, &value) {
                    Ok(to) => {
                        if path.file_name() != to.file_name() {
                            self.undo.push(Undo::Renamed { from: path.clone(), to: to.clone() });
                            for pin in &mut self.pinned { if let Ok(rest) = pin.strip_prefix(&path) { *pin = to.join(rest) } }
                            self.keep(cx);
                        }
                        self.reload(vec![path.with_file_name(to.file_name().unwrap_or_default())], cx);
                    }
                    Err(e) => {
                        self.fail(format!("It keeps its name: {}", plain(&e)), cx);
                        self.reload(vec![path], cx);
                    }
                }
            }
            None => {}
        }
        cx.notify();
    }

    fn name_of(&self, dir: &Path) -> String {
        self.personal.iter().chain(&self.disks).find(|place| place.path == dir).map(|place| place.name.clone()).unwrap_or_else(|| display_name(dir))
    }

    fn keep(&mut self, cx: &mut Context<Self>) {
        let name = Sort::ALL.iter().find(|(sort, _)| *sort == self.sort).map(|(_, name)| *name);
        let mut value = store::load("files");
        if !value.is_object() { value = json!({}) }
        (value["grid"], value["sort"], value["reversed"], value["hidden"]) = (json!(self.grid), json!(name), json!(self.down), json!(self.show_hidden));
        value["pinned"] = json!(self.pinned.iter().map(|path| encode(path)).collect::<Vec<_>>());
        if let Err(e) = store::save("files", &value) { self.fail(format!("Your choice was not saved: {}", plain(&e)), cx) }
    }

    fn unpin(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.pinned.retain(|pinned| pinned != path);
        self.keep(cx);
        cx.notify();
    }

    fn order(&mut self, sort: Sort, cx: &mut Context<Self>) {
        self.down = self.sort == sort && !self.down;
        self.sort = sort;
        arrange(&mut self.items, self.sort, self.down);
        self.cursor = self.items.iter().position(|item| self.selected.contains(&item.path)).unwrap_or_default();
        self.anchor = self.cursor;
        self.keep(cx);
        cx.notify();
    }

    // ---- Looking and opening

    fn look(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.items.get(self.cursor).cloned() else { return self.close_look(cx) };
        if self.quick.as_ref().is_some_and(|quick| quick.path == item.path) { return }
        self.close_look(cx);
        let stop = Arc::new(AtomicBool::new(false));
        self.quick = Some(Quick { path: item.path.clone(), content: Content::Loading, stop: stop.clone() });
        self.quick_scroll.set_offset(point(px(0.), px(0.)));
        let path = item.path.clone();
        let task = cx.background_executor().spawn(async move { quick::look(&item, &stop) });
        cx.spawn(async move |this, cx| {
            let content = task.await;
            let _ = this.update(cx, |this, cx| {
                match &mut this.quick {
                    Some(quick) if quick.path == path => quick.content = content,
                    _ => if let Content::Picture(image, _) = content { this.retired.push(image) },
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn close_look(&mut self, cx: &mut Context<Self>) {
        if let Some(quick) = self.quick.take() {
            quick.stop.store(true, Relaxed);
            if let Content::Picture(image, _) = quick.content { self.retired.push(image) }
        }
        cx.notify();
    }

    fn launch(&mut self, mut command: std::process::Command, what: &str, cx: &mut Context<Self>) {
        match command.spawn() {
            Ok(mut child) => { std::thread::spawn(move || child.wait()); }
            Err(e) => self.fail(format!("{what} did not open: {}", plain(&e)), cx),
        }
    }

    fn applications(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        if paths.len() > 1 || paths.first().is_some_and(|path| !appimage::matches(path)) {
            return self.fail("Choose one .AppImage file to install".into(), cx);
        }
        let mut command = program("varco-files");
        command.arg("--applications").args(paths);
        self.places = false;
        self.launch(command, "My Apps", cx);
    }

    fn open(&mut self, item: &Item, cx: &mut Context<Self>) {
        if appimage::matches(&item.path) {
            return self.applications(std::slice::from_ref(&item.path), cx);
        }
        // An installer, as it comes from a download: a question first.
        if item.bytes.is_some() && item.trashed.is_none() && varco_programs::executable(&item.path) {
            let mut command = program("varco-files");
            command.arg("--applications").arg(&item.path);
            return self.launch(command, "My Apps", cx);
        }
        let chosen = item.bytes.is_some() && varco_preferences::defaults::elsewhere(&item.path);
        let (app, what) = match item.kind() {
            _ if item.bytes.is_none() => return self.fail(format!("“{}” cannot be opened: {}", item.name, if item.link { "what it points to is not there" } else { "it is not a regular file" }), cx),
            Some(Kind::Html) if !chosen => ("varco", "The browser"),
            Some(Kind::Image | Kind::Pdf | Kind::Audio | Kind::Video) if !chosen => ("varco-viewer", "Viewer"),
            _ if !chosen && quick::read_text(&item.path, 4096).is_ok_and(|text| text.is_some()) => ("varco-notepad", "Notepad"),
            _ => {
                // Something for a program that was added. It says itself whether there is one.
                let (path, name) = (item.path.clone(), item.name.clone());
                let task = cx.background_executor().spawn(async move { std::process::Command::new("gio").arg("open").arg(path).output().is_ok_and(|out| out.status.success()) });
                cx.spawn(async move |this, cx| if !task.await {
                    let _ = this.update(cx, |this, cx| this.fail(format!("No application here opens “{name}”"), cx));
                }).detach();
                return;
            }
        };
        let mut command = program(app);
        command.arg(&item.path);
        self.launch(command, what, cx);
    }

    fn open_chosen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = self.chosen();
        match &chosen[..] {
            [] => {}
            [one] if one.trashed.is_some() => self.look(cx),
            [one] if one.folder => {
                let path = one.path.clone();
                self.close_look(cx);
                self.show(At::Folder(path), Step::Visit, vec![], false, cx);
            }
            _ if self.choose.is_some() => self.choose_now(window, cx),
            [one] if appimage::matches(&one.path) => self.open(one, cx),
            // What is in it first, and Enter again takes it out.
            [one] if one.archive() => if self.quick.is_some() { self.extract(cx) } else { self.look(cx) },
            many => {
                let files: Vec<_> = many.iter().filter(|item| !item.folder && item.trashed.is_none()).collect();
                if files.len() > 12 { return self.fail("Select up to 12 files to open them together".into(), cx) }
                for item in files { self.open(item, cx) }
            }
        }
    }

    // ---- Answering another program

    /// What the button at the bottom would answer now.
    fn answer(&self, cx: &App) -> Vec<PathBuf> {
        let chosen = self.chosen();
        let here = if let At::Folder(dir) = &self.at { dir } else { return vec![] };
        match self.choose {
            Some(Choose::Folder) => vec![chosen.first().filter(|item| item.folder).map_or(here.clone(), |item| item.path.clone())],
            Some(Choose::Save) => {
                let name = self.name_input.read(cx).value().trim().to_owned();
                if transfer::valid_name(&name).is_ok() { vec![here.join(name)] } else { vec![] }
            }
            _ => chosen.into_iter().filter(|item| !item.folder).map(|item| item.path).collect(),
        }
    }

    fn choose_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let answer = self.answer(cx);
        let Some(first) = answer.first() else { return };
        if self.choose == Some(Choose::Save) && first.symlink_metadata().is_ok() {
            if first.is_dir() {
                self.fail("A folder has this name".into(), cx);
            } else {
                self.focus.focus(window, cx);
                self.ask = Some(Ask::Overwrite(first.clone()));
                cx.notify();
            }
            return;
        }
        self.give(&answer, cx);
    }

    fn give(&mut self, answer: &[PathBuf], cx: &mut Context<Self>) {
        use std::os::unix::ffi::OsStrExt;
        let mut out = std::io::stdout().lock();
        let written = answer.iter().try_for_each(|path| out.write_all(path.as_os_str().as_bytes()).and_then(|()| out.write_all(b"\0"))).and_then(|()| out.flush());
        match written {
            Ok(()) => cx.quit(),
            Err(e) => self.fail(format!("The answer did not arrive: {}", plain(&e)), cx),
        }
    }

    fn reply(&mut self, clash: Option<Clash>, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        match self.ask.take() {
            Some(Ask::Clash { sources, dir, keep, folders, .. }) => self.transfer(sources, dir, keep, clash.or(Some(if folders { Clash::Merge } else { Clash::KeepBoth })), cx),
            Some(Ask::Delete(items)) => self.delete(items, cx),
            Some(Ask::EmptyTrash) => {
                let items = self.items.clone();
                self.delete(items, cx);
            }
            Some(Ask::Overwrite(path)) => self.give(&[path], cx),
            None => {}
        }
        cx.notify();
    }

    // ---- Commands

    fn act(&mut self, act: Act, window: &mut Window, cx: &mut Context<Self>) {
        let folder = if let At::Folder(dir) = &self.at { Some(dir.clone()) } else { None };
        match act {
            Act::Open => self.open_chosen(window, cx),
            Act::Look if self.quick.is_some() => self.close_look(cx),
            Act::Look => self.look(cx),
            Act::Edit => if let [item] = &self.chosen()[..] && !item.folder && item.trashed.is_none() {
                let mut command = program("varco-notepad");
                command.arg(&item.path);
                self.launch(command, "Notepad", cx);
            },
            Act::Rename if folder.is_some() => self.start_rename(window, cx),
            Act::Copy | Act::Cut if folder.is_some() => {
                let paths = self.chosen_paths();
                if paths.is_empty() { return }
                let text = clip::write(&paths, act == Act::Cut);
                if let Err(e) = clip::remember((act == Act::Cut).then_some(&*text)) && act == Act::Cut {
                    return self.fail(format!("These cannot be cut now: {}", plain(&e)), cx);
                }
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.say(Tone::Info, format!("{} {}. Go to a folder and paste", quoted(&paths), if act == Act::Cut { "ready to move" } else { "copied" }), false, cx);
                self.cut = if act == Act::Cut { paths.into_iter().collect() } else { HashSet::new() };
            }
            Act::Paste => {
                let Some(dir) = folder else { return };
                let text = cx.read_from_clipboard().and_then(|item| item.text());
                match text.as_deref().and_then(|text| clip::read(text, clip::remembered().as_deref())) {
                    Some((paths, cut)) => {
                        // Once moved, they are no longer where the clipboard says.
                        if cut {
                            let _ = clip::remember(None);
                            cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
                        }
                        self.cut.clear();
                        self.transfer(paths, dir, !cut, None, cx);
                    }
                    None => self.say(Tone::Info, "There are no files to paste. Copy some first".into(), false, cx),
                }
            }
            Act::Duplicate => if let Some(dir) = folder {
                let paths = self.chosen_paths();
                self.transfer(paths, dir, true, Some(Clash::KeepBoth), cx);
            },
            Act::Extract if folder.is_some() && self.choose.is_none() => self.extract(cx),
            Act::Compress => if let Some(dir) = folder && self.choose.is_none() { self.compress(dir, cx) },
            Act::Trash if folder.is_some() => self.trash(self.chosen_paths(), cx),
            Act::Trash | Act::Delete => {
                let items = self.chosen();
                if !items.is_empty() { self.ask = Some(Ask::Delete(items)) }
            }
            Act::Restore => self.restore(cx),
            Act::EmptyTrash => if self.at == At::Trash && !self.items.is_empty() { self.ask = Some(Ask::EmptyTrash) },
            Act::Undo => self.undo(cx),
            Act::SelectAll => if !matches!(self.choose, Some(Choose::File | Choose::Folder | Choose::Save)) {
                self.selected = self.items.iter().map(|item| item.path.clone()).collect();
            },
            Act::NewFolder | Act::NewFile => self.create(act == Act::NewFolder, window, cx),
            Act::NewWindow => {
                let mut command = program("varco-files");
                command.args(folder);
                self.launch(command, "Files", cx);
            }
            Act::Terminal => if let Some(dir) = folder {
                let dir = match &self.chosen()[..] { [item] if item.folder => item.path.clone(), _ => dir };
                let mut command = program("varco-terminal");
                command.arg("--directory").arg(dir);
                self.launch(command, "Terminal", cx);
            },
            Act::CopyPath => {
                let paths = match (self.chosen_paths(), folder) { (paths, Some(dir)) if paths.is_empty() => vec![dir], (paths, _) => paths };
                let text = paths.iter().map(|path| path.to_string_lossy()).collect::<Vec<_>>().join("\n");
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.say(Tone::Info, "Path copied".into(), false, cx);
            }
            Act::Pin => {
                for item in self.chosen() { if item.folder && !self.pinned.contains(&item.path) { self.pinned.push(item.path) } }
                self.keep(cx);
            }
            Act::Unpin => {
                for path in self.selected.clone() { self.unpin(&path, cx) }
            }
            Act::Reveal => if let [item] = &self.chosen()[..] {
                let path = item.path.clone();
                if let Some(dir) = path.parent().map(Path::to_owned) {
                    self.stop_search();
                    self.search = None;
                    self.show(At::Folder(dir), Step::Visit, vec![path], false, cx);
                }
            },
            Act::Back => if let Some(at) = self.back.last().cloned() { self.show(at, Step::Back, vec![], false, cx) },
            Act::Forward => if let Some(at) = self.forward.last().cloned() { self.show(at, Step::Forward, vec![], false, cx) },
            Act::Up => if let Some(dir) = folder.as_deref().and_then(Path::parent) { self.show(At::Folder(dir.to_owned()), Step::Visit, vec![], false, cx) },
            Act::Home => self.show(At::Folder(self.home.clone()), Step::Visit, vec![], false, cx),
            Act::Location => {
                let text = folder.unwrap_or_else(|| self.home.clone()).to_string_lossy().into_owned();
                self.edit_text(Edit::Location, text, None, window, cx);
            }
            Act::Search => if folder.is_some() {
                if self.quick.is_some() { self.close_look(cx) }
                if self.search.is_none() {
                    self.search = Some(Search { words: String::new(), stop: Arc::default(), running: false, more: false });
                    let hint = format!("Search in {}", folder.as_deref().map(|dir| self.name_of(dir)).unwrap_or_default());
                    self.search_input.update(cx, |input, cx| {
                        input.set_placeholder(hint, window, cx);
                        input.set_value("", window, cx);
                    });
                }
                self.search_input.update(cx, |input, cx| input.focus(window, cx));
            },
            Act::Refresh => self.reload(vec![], cx),
            Act::Hidden => {
                self.show_hidden = !self.show_hidden;
                self.keep(cx);
                self.reload(vec![], cx);
            }
            Act::Grid | Act::List => {
                self.grid = act == Act::Grid;
                self.scroll_to(self.cursor);
                self.keep(cx);
            }
            Act::Order(sort) => self.order(sort, cx),
            Act::Menu => self.menu_at_cursor(window, cx),
            Act::Rename | Act::Copy | Act::Cut | Act::Extract => {}
        }
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let m = event.keystroke.modifiers;
        if varco_ui::menu::is_open(window, cx) { return }
        // Tab goes round the buttons of a question; Enter on one of them presses it.
        let list = self.focus.is_focused(window);
        if self.ask.is_some() {
            match key {
                "escape" => { self.ask = None; self.focus.focus(window, cx); cx.notify() }
                "enter" if list && !matches!(self.ask, Some(Ask::Delete(_) | Ask::EmptyTrash)) => self.reply(None, window, cx),
                "tab" | "enter" | "space" if !list || key == "tab" => return,
                _ => {}
            }
            return cx.stop_propagation();
        }
        let writing = self.edit.is_some() || self.search_input.focus_handle(cx).is_focused(window) || self.name_input.focus_handle(cx).is_focused(window);
        let act = match key {
            "w" if m.control => return self.leave(cx),
            "escape" => {
                if self.edit.take().is_some() { self.focus.focus(window, cx); self.reload(vec![], cx) }
                else if self.places { self.places = false }
                else if self.quick.is_some() { self.close_look(cx) }
                else if self.search.is_some() { self.close_search(window, cx) }
                else if self.choose.is_some() { self.leave(cx) }
                else if self.note.take().is_none() { self.selected.clear() }
                cx.notify();
                return cx.stop_propagation();
            }
            "down" if writing && self.edit.is_none() => { self.to_list(window, cx); return cx.stop_propagation() }
            "f" if m.control => Act::Search,
            "l" if m.control => Act::Location,
            _ if writing => return,
            "left" if m.alt => Act::Back,
            "right" if m.alt => Act::Forward,
            "up" if m.alt => Act::Up,
            "home" if m.alt => Act::Home,
            "a" if m.control && m.shift => Act::Compress,
            "a" if m.control => Act::SelectAll,
            "c" if m.control && m.shift => Act::CopyPath,
            "c" if m.control => Act::Copy,
            "x" if m.control => Act::Cut,
            "v" if m.control => Act::Paste,
            "d" if m.control => Act::Duplicate,
            "e" if m.control && m.shift => Act::Extract,
            "e" if m.control => Act::Edit,
            "z" if m.control => Act::Undo,
            "n" if m.control && m.shift => Act::NewFolder,
            "n" if m.control && m.alt => Act::NewFile,
            "n" if m.control => Act::NewWindow,
            "t" if m.control => Act::Terminal,
            "h" if m.control => Act::Hidden,
            "r" if m.control => Act::Refresh,
            "1" if m.control => Act::List,
            "2" if m.control => Act::Grid,
            "f5" => Act::Refresh,
            "f2" => Act::Rename,
            "delete" if m.shift => Act::Delete,
            "delete" => Act::Trash,
            "menu" => return self.menu_at_cursor(window, cx),
            "f10" if m.shift => return self.menu_at_cursor(window, cx),
            // From here on the keys of the list. On a button they are the button's.
            _ if !list => return,
            "backspace" => Act::Up,
            "enter" => Act::Open,
            "space" if self.typed.is_empty() || self.typed_at.elapsed() > Duration::from_millis(1000) => Act::Look,
            "up" | "down" | "left" | "right" | "home" | "end" | "pageup" | "pagedown" if !m.control && !m.alt => {
                self.arrow(key, m.shift, cx);
                return cx.stop_propagation();
            }
            _ => {
                if !m.control && !m.alt && !m.platform && let Some(text) = event.keystroke.key_char.clone().filter(|text| !text.chars().any(char::is_control)) {
                    self.type_ahead(&text, cx);
                    cx.stop_propagation();
                }
                return;
            }
        };
        self.act(act, window, cx);
        cx.stop_propagation();
    }

    fn arrow(&mut self, key: &str, extend: bool, cx: &mut Context<Self>) {
        let Some(last) = self.items.len().checked_sub(1) else { return };
        let (across, page) = self.tiles.map_or((1, 12), |grid| (grid.columns, grid.columns * 4));
        let at = self.cursor;
        let index = match key {
            // The first arrow after opening a folder goes to its first item.
            _ if self.selected.is_empty() => if key == "end" { last } else { at.min(last) },
            "up" => if at >= across { at - across } else { at },
            "down" => if at + across <= last { at + across } else if at / across < last / across { last } else { at },
            "left" if self.grid || self.quick.is_some() => at.saturating_sub(1),
            "right" if self.grid || self.quick.is_some() => (at + 1).min(last),
            "home" => 0,
            "end" => last,
            "pageup" => at.saturating_sub(page),
            "pagedown" => (at + page).min(last),
            _ => return,
        };
        let many = !matches!(self.choose, Some(Choose::File | Choose::Folder | Choose::Save));
        if extend && many { self.reach(index, cx) } else { self.select(index, cx) }
    }

    /// Closing in the middle of a copy would leave it undone without a word.
    fn leave(&mut self, cx: &mut Context<Self>) {
        if self.jobs.is_empty() { return cx.quit() }
        for job in &self.jobs { job.progress.cancel.store(true, Relaxed) }
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(50)).await;
            if this.update(cx, |this, cx| if this.jobs.is_empty() { cx.quit() }).is_err() { break }
        }).detach();
    }
}

fn main() {
    let mut args = std::env::args_os().skip(1).peekable();
    if args.next_if(|arg| arg == "--bring").is_some() { return applications::ask() }
    if args.next_if(|arg| arg == "--applications").is_some() {
        return applications::show(args.next().map(PathBuf::from), None);
    }
    if args.next_if(|arg| arg == "--run-app").is_some() {
        let id = args.next().unwrap_or_default();
        if let Err(e) = appimage::Store::user().and_then(|store| store.launch(&id.to_string_lossy())) {
            applications::show(None, Some(e.to_string()));
        }
        return;
    }
    let mut name = String::new();
    let choose = match args.peek().and_then(|arg| arg.to_str()) {
        Some("--choose-file") => Some(Choose::File),
        Some("--choose-files") => Some(Choose::Files),
        Some("--choose-folder") => Some(Choose::Folder),
        Some("--choose-save") => Some(Choose::Save),
        _ => None,
    };
    if choose.is_some() { args.next(); }
    if choose == Some(Choose::Save) { name = args.next().unwrap_or_default().to_string_lossy().into_owned() }
    // From another application: the file in its folder, without looking inside.
    let look = args.next_if(|arg| arg == "--show").is_none() && choose.is_none();
    args.next_if(|arg| arg == "--");
    let start = args.next().filter(|path| !path.is_empty()).map(PathBuf::from);
    if look && start.as_deref().is_some_and(|path| appimage::matches(path) && !path.is_dir()) {
        return applications::show(start, None);
    }
    let title = match choose {
        None => "Files",
        Some(Choose::File) => "Open a file",
        Some(Choose::Files) => "Open files",
        Some(Choose::Folder) => "Choose a folder",
        Some(Choose::Save) => "Save as",
    };
    varco_ui::run(move |cx| {
        let options = WindowOptions {
            app_id: Some("varco-files".into()),
            window_bounds: if choose.is_some() { titlebar::sized("varco-files-dialog", size(px(820.), px(560.)), cx) } else { titlebar::sized("varco-files", size(px(980.), px(660.)), cx) },
            window_min_size: Some(size(px(400.), px(300.))),
            ..titlebar::options(title)
        };
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        open_window(options, cx, move |window, cx| {
            window.set_window_title(title);
            cx.new(|cx| {
                cx.observe_window_appearance(window, |_, _, cx| cx.notify()).detach();
                let files: WeakEntity<Files> = cx.entity().downgrade();
                window.on_window_should_close(cx, move |_, cx| files.update(cx, |files: &mut Files, cx| {
                    let free = files.jobs.is_empty();
                    if !free { files.leave(cx) }
                    free
                }).unwrap_or(true));
                Files::new(choose, name, start, look, window, cx)
            })
        }).expect("open Files");
        cx.activate(true);
    });
}

//! Varco Mail: the account's own folders on its own server, and nothing kept on this computer but the way in.
mod compose;
mod setup;
mod vault;
mod view;

use compose::{Compose, Kind, Leaving, Start};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;
use setup::Setup;
use std::{path::PathBuf, sync::Arc, time::Duration};
use varco_documents::{choose::{Choice, choose, landed}, trash::Bin};
use varco_mail_core::{Account, Action, Attachment, Find, Folder, Header, Id, Listing, Mark, Message, Outcome, Person, Role};
use varco_ui::{controls::FOOT, notify, time, titlebar};
use vault::Vault;

const TITLE: &str = "Mail";
const LOOK: Duration = Duration::from_secs(60);

type Answer = Result<Outcome, &'static str>;
type Job = (Action, async_channel::Sender<Answer>);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    /// Reading what the system keeps.
    Opening,
    Setup,
    Mail,
}

struct Opened {
    header: Header,
    message: Option<Message>,
    quoted: bool,
}

enum Undo {
    Send,
    Compose(Box<Compose>),
    /// Opens what could not leave, with the account it is of.
    Kept,
    Move { from: String, to: String, message_ids: Vec<String> },
}

struct Notice {
    text: SharedString,
    error: bool,
    undo: Option<Undo>,
    /// A file just saved.
    file: Option<PathBuf>,
}

impl Notice {
    fn new(text: impl Into<SharedString>) -> Self {
        Self { text: text.into(), error: false, undo: None, file: None }
    }
}

enum Ask {
    Delete(Vec<Id>),
    SignOut,
}

struct Mail {
    title: String,
    page: Page,
    vault: Vault,
    can_keep: bool,
    setup: Option<Setup>,
    account: Option<Arc<Account>>,
    jobs: Option<async_channel::Sender<Job>>,
    /// Answers for an account that is no longer open are dropped.
    epoch: u64,
    folders: Vec<Folder>,
    folder: String,
    find: Find,
    rows: Vec<Header>,
    total: u32,
    more: bool,
    /// The list being read: an older answer does not take its place.
    reading: u64,
    loading: bool,
    /// The last try to read the folder did not work.
    unreachable: bool,
    /// The number of the next message to arrive in the inbox.
    next: u32,
    selected: Vec<Id>,
    opened: Option<Opened>,
    compose: Option<Compose>,
    leaving: Option<Leaving>,
    leavings: u64,
    /// Messages on their way out. The window waits for them.
    closing: usize,
    quitting: bool,
    /// What could neither be sent nor saved, while another account or another message was open.
    kept: Vec<Compose>,
    /// What was unsaved when the person was told that closing again loses it.
    asked: Option<String>,
    /// The account to leave once nothing of it is on its way.
    signing_out: Option<String>,
    composes: u64,
    keeps: u64,
    people: Vec<Person>,
    search: Entity<InputState>,
    list: UniformListScrollHandle,
    body: ScrollHandle,
    /// The search is open, in place of the title of the list.
    searching: bool,
    /// The folders of a narrow window, over the list.
    drawer: bool,
    /// The list and the message take turns.
    single: bool,
    /// The message under the pointer.
    over: Option<Id>,
    question: Option<Ask>,
    help: bool,
    notice: Option<Notice>,
    notices: u64,
    focus: FocusHandle,
    window: AnyWindowHandle,
}

fn day_line(seconds: i64) -> String {
    time::full(seconds)
}

impl Mail {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        cx.subscribe_in(&search, window, |this, search, event: &InputEvent, window, cx| match event {
            InputEvent::Change => {
                let words = search.read(cx).value().to_string();
                cx.spawn(async move |this, cx| {
                    // The server looks through every message: once the word is whole.
                    cx.background_executor().timer(Duration::from_millis(500)).await;
                    let _ = this.update(cx, |this, cx| {
                        if *this.search.read(cx).value() == *words && this.find.words != words {
                            this.find.words = words;
                            this.fresh(cx);
                        }
                    });
                })
                .detach();
            }
            InputEvent::PressEnter { .. } => {
                this.focus.focus(window, cx);
                if this.selected.is_empty() {
                    this.step(0, cx);
                }
            }
            _ => {}
        })
        .detach();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LOOK).await;
                if this.update(cx, |this, cx| this.look(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        let view = cx.entity();
        window.on_window_should_close(cx, move |_, cx| view.update(cx, |this, cx| this.may_close(cx)));
        let mut this = Self {
            title: TITLE.into(),
            page: Page::Opening,
            vault: Vault::default(),
            can_keep: true,
            setup: None,
            account: None,
            jobs: None,
            epoch: 0,
            folders: Vec::new(),
            folder: "INBOX".into(),
            find: Find::default(),
            rows: Vec::new(),
            total: 0,
            more: false,
            reading: 0,
            loading: false,
            unreachable: false,
            next: 0,
            selected: Vec::new(),
            opened: None,
            compose: None,
            leaving: None,
            leavings: 0,
            closing: 0,
            quitting: false,
            kept: Vec::new(),
            asked: None,
            signing_out: None,
            composes: 0,
            keeps: 0,
            people: Vec::new(),
            search,
            list: UniformListScrollHandle::new(),
            body: ScrollHandle::new(),
            searching: false,
            drawer: false,
            single: false,
            over: None,
            question: None,
            help: false,
            notice: None,
            notices: 0,
            focus: cx.focus_handle(),
            window: window.window_handle(),
        };
        this.focus.focus(window, cx);
        this.start(window, cx);
        this
    }

    /// Opens the account the system keeps, or asks for one.
    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.page = Page::Opening;
        let load = Vault::load(cx);
        cx.spawn_in(window, async move |this, cx| {
            let (vault, can_keep) = load.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.can_keep = can_keep;
                if can_keep {
                    this.vault = vault;
                }
                this.open_current(window, cx);
            });
        })
        .detach();
    }

    fn open_current(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let settings = self.vault.accounts.get(self.vault.current).or(self.vault.accounts.first()).cloned();
        match settings.map(|s| (Account::new(s.clone()), s)) {
            Some((Ok(account), _)) => self.open_account(account, window, cx),
            Some((Err(_), settings)) => self.open_setup(Some(settings), window, cx),
            None => self.open_setup(None, window, cx),
        }
    }

    fn open_setup(&mut self, editing: Option<varco_mail_core::Settings>, window: &mut Window, cx: &mut Context<Self>) {
        self.put_away(cx);
        self.setup = Some(Setup::new(editing, window, cx));
        self.page = Page::Setup;
        cx.notify();
    }

    /// Makes a change here and in what the system keeps, which may hold more than this window has read:
    /// another window adds accounts too, and the storage may not have answered at the start.
    fn keep(&mut self, change: impl Fn(&mut Vault) + Send + 'static, cx: &mut Context<Self>) {
        change(&mut self.vault);
        self.keeps += 1;
        let number = self.keeps;
        let unsaved = if self.can_keep { Vec::new() } else { self.vault.accounts.clone() };
        let save = Vault::change(
            move |vault| {
                vault.add_missing(unsaved);
                change(vault);
            },
            cx,
        );
        cx.spawn(async move |this, cx| {
            let kept = save.await;
            let _ = this.update(cx, |this, cx| {
                if this.can_keep && kept.is_none() {
                    this.fail("Your system's secret storage did not keep the account. Mail will ask for it again next time.");
                }
                this.can_keep = kept.is_some();
                if let Some(vault) = kept && this.keeps == number {
                    let address = this.address();
                    this.vault = vault;
                    this.vault.choose(&address);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_account(&mut self, account: Account, window: &mut Window, cx: &mut Context<Self>) {
        // What it would undo is of the account before.
        self.notice = self.notice.take().filter(|n| !matches!(n.undo, Some(Undo::Move { .. } | Undo::Compose(_))));
        self.put_away(cx);
        self.flush(cx);
        self.signing_out = None;
        let account = Arc::new(account);
        let (jobs, queue) = async_channel::unbounded::<Job>();
        let worker = account.clone();
        std::thread::spawn(move || {
            while let Ok((action, answer)) = queue.recv_blocking() {
                let _ = answer.send_blocking(worker.run(action));
            }
        });
        self.account = Some(account);
        self.jobs = Some(jobs);
        self.epoch += 1;
        self.setup = None;
        (self.searching, self.drawer) = (false, false);
        self.page = Page::Mail;
        self.folders.clear();
        self.people.clear();
        self.folder = "INBOX".into();
        self.find = Find::default();
        self.next = 0;
        self.search.update(cx, |s, cx| s.set_value("", window, cx));
        self.focus.focus(window, cx);
        self.ask_folders(cx);
        self.fresh(cx);
        self.look(cx);
        let address = self.address();
        if let Some(at) = self.kept.iter().position(|c| c.from.eq_ignore_ascii_case(&address)) {
            self.compose = Some(self.kept.remove(at));
        }
    }

    /// One request after another, away from the window. The answer counts while its account is open.
    fn ask(&mut self, action: Action, cx: &mut Context<Self>, then: impl FnOnce(&mut Self, Answer, &mut Context<Self>) + 'static) {
        let epoch = self.epoch;
        self.ask_anyway(action, cx, move |this, result, cx| {
            if this.epoch == epoch {
                then(this, result, cx);
            }
        });
    }

    /// The answer comes whatever is open by then.
    fn ask_anyway(&mut self, action: Action, cx: &mut Context<Self>, then: impl FnOnce(&mut Self, Answer, &mut Context<Self>) + 'static) {
        let (tx, rx) = async_channel::bounded(1);
        if let Some(jobs) = &self.jobs {
            let _ = jobs.try_send((action, tx));
        }
        cx.spawn(async move |this, cx| {
            let result = rx.recv().await.unwrap_or(Err("Mail could not do this. Try again."));
            let _ = this.update(cx, |this, cx| {
                then(this, result, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn ask_folders(&mut self, cx: &mut Context<Self>) {
        self.ask(Action::Folders, cx, |this, result, cx| match result {
            Ok(Outcome::Folders(folders)) => {
                this.folders = folders;
                this.count(cx);
            }
            Ok(_) => {}
            Err(why) => this.fail(why),
        });
    }

    fn say(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.notice = Some(Notice::new(text));
        self.notices += 1;
        let number = self.notices;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(FOOT).await;
            let _ = this.update(cx, |this, cx| {
                if this.notices == number && this.leaving.is_none() && this.notice.as_ref().is_some_and(|n| !n.error) {
                    this.notice = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Stays until it is read.
    fn fail(&mut self, why: &'static str) {
        self.notice = Some(Notice { error: true, ..Notice::new(why) });
    }

    fn address(&self) -> String {
        self.account.as_ref().map(|a| a.settings().address.clone()).unwrap_or_default()
    }

    fn role(&self) -> Role {
        self.folders.iter().find(|f| f.path == self.folder).map_or(if self.folder == "INBOX" { Role::Inbox } else { Role::Other }, |f| f.role)
    }

    /// The account's folder for a use, or the name of the one to make.
    fn folder_for(&self, role: Role) -> String {
        let find = |role| self.folders.iter().find(|f| f.role == role).map(|f| f.path.clone());
        let name = match role {
            Role::Drafts => "Drafts",
            Role::Sent => "Sent",
            Role::Archive => "Archive",
            Role::Junk => "Junk",
            Role::Trash => "Trash",
            _ => "INBOX",
        };
        // Some servers keep every folder inside the inbox.
        let inside = self.folders.iter().any(|f| f.path.starts_with("INBOX."));
        find(role)
            .or_else(|| (role == Role::Archive).then(|| find(Role::All)).flatten())
            .unwrap_or_else(|| if inside && name != "INBOX" { format!("INBOX.{name}") } else { name.into() })
    }

    fn count(&mut self, cx: &mut Context<Self>) {
        let folders = self.folders.iter().filter(|f| matches!(f.role, Role::Inbox | Role::Junk | Role::Other)).take(24).map(|f| f.path.clone()).collect();
        self.ask(Action::Unread(folders), cx, |this, result, _| {
            if let Ok(Outcome::Unread(counts)) = result {
                for (path, unread) in counts {
                    if let Some(folder) = this.folders.iter_mut().find(|f| f.path == path) {
                        folder.unread = unread;
                    }
                }
            }
        });
    }

    fn enter(&mut self, folder: String, window: &mut Window, cx: &mut Context<Self>) {
        self.put_away(cx);
        (self.searching, self.drawer) = (false, false);
        self.folder = folder;
        self.find = Find::default();
        self.search.update(cx, |s, cx| s.set_value("", window, cx));
        self.focus.focus(window, cx);
        self.fresh(cx);
    }

    /// Another list: nothing of the one before stays.
    fn fresh(&mut self, cx: &mut Context<Self>) {
        self.rows.clear();
        self.selected.clear();
        self.opened = None;
        self.total = 0;
        self.more = false;
        self.list.scroll_to_item(0, ScrollStrategy::Top);
        self.read(0, cx);
    }

    /// Shows all of the folder, or only some of it.
    fn narrow(&mut self, unread: bool, starred: bool, cx: &mut Context<Self>) {
        if (self.find.unread, self.find.starred) != (unread, starred) {
            (self.find.unread, self.find.starred) = (unread, starred);
            self.fresh(cx);
        }
    }

    fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.searching = true;
        // The list has to be there.
        if self.single {
            self.put_away(cx);
            self.opened = None;
        }
        self.search.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.searching = false;
        self.search.update(cx, |s, cx| s.set_value("", window, cx));
        self.focus.focus(window, cx);
        // Setting the text says nothing to who listens.
        if !std::mem::take(&mut self.find.words).is_empty() {
            self.fresh(cx);
        }
        cx.notify();
    }

    fn check_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.notice = None;
        let settings = self.account.as_ref().map(|a| a.settings().clone());
        self.open_setup(settings, window, cx);
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.read(0, cx);
    }

    fn read_more(&mut self, cx: &mut Context<Self>) {
        if self.more && !self.loading {
            self.read(self.rows.len() as u32, cx);
        }
    }

    fn read(&mut self, loaded: u32, cx: &mut Context<Self>) {
        self.reading += 1;
        let reading = self.reading;
        self.loading = true;
        self.ask(Action::List { folder: self.folder.clone(), find: self.find.clone(), loaded }, cx, move |this, result, _| {
            if this.reading != reading {
                return;
            }
            this.loading = false;
            let back = std::mem::replace(&mut this.unreachable, result.is_err()) && !this.unreachable;
            // What it said when the server did not answer is over.
            if back && this.notice.as_ref().is_some_and(|n| n.error && n.undo.is_none()) { this.notice = None }
            match result {
                Ok(Outcome::Listed(listing)) => this.listed(listing, loaded > 0),
                Ok(_) => {}
                Err(why) => {
                    this.more = false;
                    this.fail(why);
                }
            }
        });
        cx.notify();
    }

    fn listed(&mut self, listing: Listing, further: bool) {
        self.total = listing.total;
        for row in &listing.rows {
            for person in std::iter::once(&row.from).chain(&row.to) {
                if !person.address.is_empty() && !self.people.iter().any(|p| p.address.eq_ignore_ascii_case(&person.address)) {
                    self.people.push(person.clone());
                }
            }
        }
        let before = self.rows.len();
        merge(&mut self.rows, listing.rows, further);
        // A page that adds nothing is the end, whatever the server counts.
        self.more = self.total as usize > self.rows.len() && !(further && self.rows.len() == before);
        self.selected.retain(|id| self.rows.iter().any(|r| r.id == *id));
    }

    /// Whether anything arrived.
    fn look(&mut self, cx: &mut Context<Self>) {
        if self.page != Page::Mail {
            return;
        }
        let inbox = self.folder_for(Role::Inbox);
        self.ask(Action::Peek(inbox.clone()), cx, move |this, result, cx| {
            let Ok(Outcome::Peek { next, unread }) = result else { return };
            // The connection is back.
            if this.unreachable {
                if this.folders.is_empty() {
                    this.ask_folders(cx);
                }
                this.reload(cx);
            }
            if let Some(folder) = this.folders.iter_mut().find(|f| f.path == inbox) {
                folder.unread = unread;
            }
            let before = std::mem::replace(&mut this.next, next);
            if before == 0 || next <= before {
                return;
            }
            this.ask(Action::List { folder: inbox.clone(), find: Find::default(), loaded: 0 }, cx, move |this, result, cx| {
                let Ok(Outcome::Listed(listing)) = result else { return };
                let new: Vec<&Header> = listing.rows.iter().filter(|r| r.id.uid >= before && !r.seen).collect();
                this.announce(&new, cx);
                if this.folder == inbox && this.find.is_all() {
                    this.listed(listing, false);
                }
            });
        });
    }

    fn announce(&self, new: &[&Header], cx: &mut Context<Self>) {
        let active = cx.active_window().is_some_and(|w| w == self.window);
        if new.is_empty() || self.vault.silent || active {
            return;
        }
        match new {
            [one] => notify::show("varco-mail", TITLE, one.from.label(), if one.subject.is_empty() { "No subject" } else { &one.subject }),
            many => {
                let mut names: Vec<&str> = many.iter().map(|r| r.from.label()).collect();
                names.dedup();
                notify::show("varco-mail", TITLE, &format!("{} new messages", many.len()), &names.join(", "));
            }
        }
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let at = self.opened.as_ref().map(|o| o.header.id).or(self.selected.last().copied()).and_then(|id| self.rows.iter().position(|r| r.id == id));
        let next = at.map_or(0, |i| i.saturating_add_signed(by));
        if let Some(row) = self.rows.get(next) {
            let id = row.id;
            self.list.scroll_to_item(next, ScrollStrategy::Nearest);
            // Where the message would take the place of the list, it opens with Enter.
            if self.single && self.opened.is_none() && by != 0 {
                self.selected = vec![id];
                return cx.notify();
            }
            self.open(id, cx);
        }
    }

    fn open(&mut self, id: Id, cx: &mut Context<Self>) {
        let Some(header) = self.rows.iter().find(|r| r.id == id).cloned() else { return };
        self.selected = vec![id];
        if self.opened.as_ref().is_some_and(|o| o.header.id == id && o.message.is_some()) && self.compose.is_none() {
            return cx.notify();
        }
        self.put_away(cx);
        self.opened = Some(Opened { header, message: None, quoted: false });
        self.body.set_offset(point(px(0.), px(0.)));
        cx.spawn(async move |this, cx| {
            // Going quickly down the list reads only where it stops.
            cx.background_executor().timer(Duration::from_millis(120)).await;
            let _ = this.update(cx, |this, cx| {
                if let Some(opened) = this.opened.as_ref().filter(|o| o.header.id == id && o.message.is_none()) {
                    let size = opened.header.size;
                    this.fetch(id, size, cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn fetch(&mut self, id: Id, size: u32, cx: &mut Context<Self>) {
        let folder = self.folder.clone();
        self.ask(Action::Read { folder: folder.clone(), id, size }, cx, move |this, result, cx| {
            if this.folder != folder {
                return;
            }
            match result {
                Ok(Outcome::Message(message)) => {
                    this.seen(&[id], true);
                    if this.opened.as_ref().is_none_or(|o| o.header.id != id) {
                        return;
                    }
                    if this.role() == Role::Drafts {
                        this.opened = None;
                        this.go_on(*message, id, cx);
                    } else if let Some(opened) = &mut this.opened {
                        opened.message = Some(*message);
                    }
                }
                Ok(_) => {}
                Err(why) => {
                    this.opened = None;
                    this.fail(why);
                }
            }
        });
    }

    /// A draft opens where it was left.
    fn go_on(&mut self, message: Message, id: Id, cx: &mut Context<Self>) {
        let list = |people: &[Person]| people.iter().map(Person::to_string).collect::<Vec<_>>().join(", ");
        let start = Start {
            to: list(&message.to),
            cc: list(&message.cc),
            bcc: list(&message.bcc),
            subject: message.subject,
            body: message.plain.trim_end().to_owned(),
            quote: None,
            in_reply_to: message.references.last().cloned(),
            references: message.references,
            files: message.attachments,
            formatted: message.formatted,
        };
        let draft = Some((self.folder.clone(), id));
        let (window, view) = (self.window, cx.entity());
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| view.update(cx, |this, cx| this.open_compose(Kind::New, start, draft, window, cx)));
        });
    }

    fn seen(&mut self, ids: &[Id], on: bool) {
        let mut changed = 0;
        for row in self.rows.iter_mut().filter(|r| ids.contains(&r.id) && r.seen != on) {
            row.seen = on;
            changed += 1;
        }
        if let Some(folder) = self.folders.iter_mut().find(|f| f.path == self.folder) {
            folder.unread = if on { folder.unread.saturating_sub(changed) } else { folder.unread + changed };
        }
        if let Some(opened) = self.opened.as_mut().filter(|o| ids.contains(&o.header.id)) {
            opened.header.seen = on;
        }
    }

    /// What the buttons act on: every message chosen.
    fn chosen(&self) -> Vec<&Header> {
        self.rows.iter().filter(|r| self.selected.contains(&r.id)).collect()
    }

    fn mark(&mut self, mark: Mark, cx: &mut Context<Self>) {
        let ids: Vec<Id> = self.chosen().iter().map(|r| r.id).collect();
        self.mark_all(ids, mark, cx);
    }

    /// The star of a line, whatever is chosen.
    fn star(&mut self, id: Id, cx: &mut Context<Self>) {
        self.mark_all(vec![id], Mark::Starred, cx);
    }

    fn mark_all(&mut self, ids: Vec<Id>, mark: Mark, cx: &mut Context<Self>) {
        let chosen: Vec<&Header> = self.rows.iter().filter(|r| ids.contains(&r.id)).collect();
        if chosen.is_empty() {
            return;
        }
        let on = match mark {
            Mark::Seen => chosen.iter().all(|r| !r.seen),
            Mark::Starred => chosen.iter().any(|r| !r.starred),
        };
        match mark {
            Mark::Seen => self.seen(&ids, on),
            Mark::Starred => {
                self.rows.iter_mut().filter(|r| ids.contains(&r.id)).for_each(|r| r.starred = on);
                if let Some(opened) = self.opened.as_mut().filter(|o| ids.contains(&o.header.id)) {
                    opened.header.starred = on;
                }
            }
        }
        self.ask(Action::Mark { folder: self.folder.clone(), ids, mark, on }, cx, |this, result, cx| {
            if let Err(why) = result {
                this.fail(why);
                this.reload(cx);
            }
        });
        cx.notify();
    }

    fn move_to(&mut self, to: String, done: &'static str, cx: &mut Context<Self>) {
        let chosen = self.chosen();
        if chosen.is_empty() || to == self.folder {
            return;
        }
        let ids: Vec<Id> = chosen.iter().map(|r| r.id).collect();
        let message_ids: Vec<String> = chosen.iter().map(|r| r.message_id.clone()).filter(|id| !id.is_empty()).collect();
        let whole = message_ids.len() == ids.len();
        let from = self.folder.clone();
        self.drop_rows(&ids, cx);
        self.say(if ids.len() == 1 { done.to_owned() } else { format!("{done} {} messages.", ids.len()) }, cx);
        if let Some(notice) = self.notice.as_mut().filter(|_| whole) {
            notice.undo = Some(Undo::Move { from: from.clone(), to: to.clone(), message_ids });
        }
        let new = !self.folders.iter().any(|f| f.path == to);
        self.ask(Action::Move { folder: from, ids, to }, cx, move |this, result, cx| match result {
            Err(why) => {
                this.fail(why);
                this.reload(cx);
            }
            // The folder was made for it.
            Ok(_) if new => this.ask(Action::Folders, cx, |this, result, cx| {
                if let Ok(Outcome::Folders(folders)) = result {
                    this.folders = folders;
                    this.count(cx);
                }
            }),
            Ok(_) => {}
        });
        cx.notify();
    }

    /// Takes them out of the list, and leaves the place where they were.
    fn drop_rows(&mut self, ids: &[Id], cx: &mut Context<Self>) {
        let first = self.rows.iter().position(|r| ids.contains(&r.id)).unwrap_or_default();
        let unread = self.rows.iter().filter(|r| ids.contains(&r.id) && !r.seen).count() as u32;
        self.rows.retain(|r| !ids.contains(&r.id));
        self.total = self.total.saturating_sub(ids.len() as u32);
        if let Some(folder) = self.folders.iter_mut().find(|f| f.path == self.folder) {
            folder.unread = folder.unread.saturating_sub(unread);
        }
        let reading = self.opened.take().is_some();
        self.selected = self.rows.get(first.min(self.rows.len().saturating_sub(1))).map(|r| r.id).into_iter().collect();
        // Who was reading goes on with the next. A draft would open to be written.
        if let Some(next) = self.selected.first().copied().filter(|_| reading && self.role() != Role::Drafts) {
            self.open(next, cx);
        }
    }

    fn archive(&mut self, cx: &mut Context<Self>) {
        self.move_to(self.folder_for(Role::Archive), "Archived.", cx);
    }

    fn junk(&mut self, cx: &mut Context<Self>) {
        if self.role() == Role::Junk {
            self.move_to(self.folder_for(Role::Inbox), "Moved to the inbox.", cx);
        } else {
            self.move_to(self.folder_for(Role::Junk), "Moved to junk.", cx);
        }
    }

    fn delete(&mut self, cx: &mut Context<Self>) {
        if self.role() == Role::Trash {
            let ids: Vec<Id> = self.chosen().iter().map(|r| r.id).collect();
            if !ids.is_empty() {
                self.question = Some(Ask::Delete(ids));
                cx.notify();
            }
        } else {
            self.move_to(self.folder_for(Role::Trash), "Moved to the trash.", cx);
        }
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.question.take() {
            Some(Ask::Delete(ids)) => {
                self.drop_rows(&ids, cx);
                self.ask(Action::Delete { folder: self.folder.clone(), ids }, cx, |this, result, cx| {
                    if let Err(why) = result {
                        this.fail(why);
                        this.reload(cx);
                    }
                });
            }
            Some(Ask::SignOut) => {
                self.sign_out(window, cx);
            }
            None => {}
        }
        cx.notify();
    }

    /// Once what was being written is safe on the server.
    fn sign_out(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let address = self.address();
        self.put_away(cx);
        self.flush(cx);
        if self.closing > 0 {
            self.signing_out = Some(address);
            return cx.notify();
        }
        if self.kept.iter().any(|c| c.from.eq_ignore_ascii_case(&address)) {
            return self.offer("A message of this account could neither be sent nor saved. Send or discard it before you sign out.");
        }
        let gone = address.clone();
        self.keep(move |vault| vault.remove(&gone), cx);
        (self.account, self.jobs) = (None, None);
        self.epoch += 1;
        self.rows.clear();
        self.opened = None;
        self.open_current(window, cx);
        cx.notify();
    }

    fn undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(undo) = self.notice.take().and_then(|n| n.undo) else { return };
        match undo {
            Undo::Send => self.unsend(cx),
            Undo::Compose(compose) => {
                self.put_away(cx);
                self.compose = Some(*compose);
            }
            Undo::Kept => {
                let Some(compose) = self.kept.pop() else { return };
                if compose.from.eq_ignore_ascii_case(&self.address()) && self.page == Page::Mail {
                    self.put_away(cx);
                    self.compose = Some(compose);
                } else {
                    let address = compose.from.clone();
                    self.kept.insert(0, compose);
                    // It comes back with its account.
                    self.keep(move |vault| vault.choose(&address), cx);
                    self.open_current(window, cx);
                }
            }
            Undo::Move { from, to, message_ids } => {
                let back = from.clone();
                self.ask(Action::Restore { from: to, message_ids, to: from }, cx, move |this, result, cx| match result {
                    Ok(_) => {
                        this.say("Moved back.", cx);
                        this.count(cx);
                        if this.folder == back {
                            this.reload(cx);
                        }
                    }
                    Err(why) => this.fail(why),
                });
            }
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Asks where, starting from Downloads.
    fn save_file_as(&mut self, file: Attachment, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let name = varco_mail_core::file_name(&file.name);
            let folder = downloads().filter(|f| f.is_dir()).or_else(dirs::home_dir).unwrap_or_default();
            let job = cx.background_executor().spawn({
                let (name, folder) = (name.clone(), folder.clone());
                async move { choose(Choice::Save(&name), Some(&folder)) }
            });
            let mut answer = job.await.map(|paths| paths.into_iter().next());
            // Without Varco Files, the window of the desktop this runs on.
            if answer.is_err() && let Ok(ask) = cx.update(|_, cx| cx.prompt_for_new_path(&folder, Some(&name))) && let Ok(Ok(path)) = ask.await {
                answer = Ok(path);
            }
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok(Some(path)) => this.save_file(file, Some(path), cx),
                    Ok(None) => {}
                    Err(_) => this.fail("No window to choose the place could be opened. A click on the file saves it in Downloads."),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Without a place, in Downloads.
    fn save_file(&mut self, file: Attachment, place: Option<PathBuf>, cx: &mut Context<Self>) {
        let job = cx.background_executor().spawn(async move {
            match place {
                Some(path) => save_as(&file, path, &Bin::user().ok()?),
                None => save(&varco_mail_core::file_name(&file.name), &file.bytes, &downloads()?),
            }
        });
        cx.spawn(async move |this, cx| {
            let saved = job.await;
            let _ = this.update(cx, |this, cx| {
                match saved {
                    Some(path) => {
                        this.say(landed(&path), cx);
                        if let Some(notice) = &mut this.notice {
                            notice.file = Some(path);
                        }
                    }
                    None => this.fail("The file could not be saved."),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn may_close(&mut self, cx: &mut Context<Self>) -> bool {
        let unsaved = self.unsaved(cx);
        if self.closing == 0 && self.leaving.is_none() && !unsaved.is_empty() && self.asked.as_ref() == Some(&unsaved) {
            return true;
        }
        self.put_away(cx);
        self.flush(cx);
        self.quitting = self.closing > 0;
        if !self.quitting && !self.kept.is_empty() {
            self.offer("A message could neither be sent nor saved. Close again to leave without it.");
            self.asked = Some(self.unsaved(cx));
            return false;
        }
        !self.quitting
    }

    /// Says that something waits here, and opens it.
    fn offer(&mut self, why: impl Into<SharedString>) {
        self.notice = Some(Notice { error: true, undo: Some(Undo::Kept), ..Notice::new(why) });
    }

    /// Ends the wait of a window that was closed, or of an account that was left, while something was on its way.
    fn leave(&mut self, cx: &mut Context<Self>) {
        if self.closing > 0 {
            return;
        }
        let (window, view) = (self.window, cx.entity());
        if self.quitting {
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, cx| {
                    // Something new may have been written meanwhile.
                    if view.update(cx, |this, cx| this.may_close(cx)) {
                        window.remove_window();
                    }
                });
            });
        } else if let Some(address) = self.signing_out.take()
            && address == self.address()
        {
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, cx| view.update(cx, |this, cx| this.sign_out(window, cx)));
            });
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if varco_ui::menu::is_open(window, cx) { return }
        let key = event.keystroke.key.as_str();
        let m = event.keystroke.modifiers;
        if key == "w" && m.control {
            if self.may_close(cx) { window.remove_window() }
            return cx.stop_propagation();
        }
        if self.page != Page::Mail {
            return;
        }
        let over = self.question.is_some() || self.help;
        if over {
            match key {
                "escape" => (self.question, self.help) = (None, false),
                "enter" if self.help => self.help = false,
                "enter" if self.question.is_some() => self.confirm(window, cx),
                _ => return,
            }
            cx.stop_propagation();
            return cx.notify();
        }
        let writing = !self.focus.is_focused(window);
        let one = self.selected.len() == 1;
        match key {
            "enter" if m.control && self.compose.is_some() => self.send(window, cx),
            "n" if m.control => self.write(Kind::New, window, cx),
            "f" if m.control => self.open_search(window, cx),
            "/" if m.control => self.help = true,
            "r" if m.control => self.refresh(cx),
            "f5" => self.refresh(cx),
            "z" if m.control && !writing => self.undo(window, cx),
            "a" if m.control && !writing => self.selected = self.rows.iter().map(|r| r.id).collect(),
            "escape" if self.drawer => self.drawer = false,
            "escape" if self.compose.is_some() => {
                self.put_away(cx);
                self.focus.focus(window, cx);
            }
            "escape" if self.searching && (writing || self.opened.is_none()) => self.close_search(window, cx),
            "escape" => {
                self.opened = None;
                self.selected.truncate(1);
            }
            _ if writing || m.control || m.alt || m.platform => return,
            "down" | "j" => self.step(1, cx),
            "up" | "k" => self.step(-1, cx),
            "enter" => self.step(0, cx),
            "delete" | "backspace" => self.delete(cx),
            "/" => self.open_search(window, cx),
            "m" => self.move_menu(point(window.viewport_size().width * 0.4, px(52.)), window, cx),
            "?" => self.help = true,
            "n" | "c" => self.write(Kind::New, window, cx),
            "r" if one => self.write(Kind::Reply, window, cx),
            "a" if one => self.write(Kind::ReplyAll, window, cx),
            "f" if one => self.write(Kind::Forward, window, cx),
            "e" => self.archive(cx),
            "s" => self.mark(Mark::Starred, cx),
            "u" => self.mark(Mark::Seen, cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.folders.is_empty() {
            self.ask_folders(cx);
        }
        self.reload(cx);
        self.count(cx);
        self.look(cx);
    }
}

/// The first page again, or the one after what is here. Rows between those of a page that it no longer has are gone.
fn merge(rows: &mut Vec<Header>, page: Vec<Header>, further: bool) {
    if !further {
        match page.last() {
            Some(last) => rows.retain(|r| r.id.uid < last.id.uid && !page.iter().any(|p| p.id == r.id)),
            None => rows.clear(),
        }
    } else {
        rows.retain(|r| !page.iter().any(|p| p.id == r.id));
    }
    rows.extend(page);
    rows.sort_by_key(|r| std::cmp::Reverse(r.id.uid));
}

fn downloads() -> Option<PathBuf> {
    dirs::download_dir().or_else(|| Some(dirs::home_dir()?.join("Downloads")))
}

/// What is there, which the person agreed to replace, goes to the trash once the new file is whole.
fn save_as(file: &Attachment, path: PathBuf, bin: &Bin) -> Option<PathBuf> {
    let part = save("Saving.part", &file.bytes, path.parent()?)?;
    bin.land(&part, &path).ok()?;
    Some(path)
}

/// Never over a file that is there.
fn save(name: &str, bytes: &[u8], folder: &std::path::Path) -> Option<PathBuf> {
    use std::io::Write;
    std::fs::create_dir_all(folder).ok()?;
    let (stem, ending) = name.rsplit_once('.').filter(|(s, _)| !s.is_empty()).map_or((name, String::new()), |(s, e)| (s, format!(".{e}")));
    for n in 1..1000 {
        let path = folder.join(if n == 1 { name.to_owned() } else { format!("{stem} ({n}){ending}") });
        match std::fs::File::options().write(true).create_new(true).open(&path) {
            Ok(mut out) => {
                if out.write_all(bytes).is_err() {
                    let _ = std::fs::remove_file(&path);
                    return None;
                }
                return Some(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) => return None,
        }
    }
    None
}

fn main() {
    varco_ui::run(|cx| {
        let options = WindowOptions {
            app_id: Some("varco-mail".into()),
            window_bounds: titlebar::sized("varco-mail", size(px(1100.), px(720.)), cx),
            window_min_size: Some(size(px(400.), px(300.))),
            ..titlebar::options(TITLE)
        };
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        open_window(options, cx, |window, cx| {
            window.set_window_title(TITLE);
            cx.new(|cx| {
                cx.observe_window_appearance(window, |_, _, cx| cx.notify()).detach();
                Mail::new(window, cx)
            })
        })
        .expect("open mail");
        cx.activate(true);
    });
}

#[cfg(test)]
mod tests {
    use super::{Attachment, Bin, Header, Id, Person, merge, save, save_as};

    fn row(uid: u32) -> Header {
        Header {
            id: Id::new(1, uid),
            from: Person::default(),
            to: Vec::new(),
            subject: String::new(),
            preview: String::new(),
            date: 0,
            seen: true,
            starred: false,
            answered: false,
            attachments: false,
            message_id: String::new(),
            size: 0,
        }
    }

    #[test]
    fn a_page_read_again_keeps_the_older_ones_and_drops_the_deleted() {
        let numbers = |rows: &[Header]| rows.iter().map(|r| r.id.uid).collect::<Vec<_>>();
        let mut rows: Vec<Header> = [9, 8, 7, 3, 2].map(row).into();
        merge(&mut rows, [10, 9, 7].map(row).into(), false);
        assert_eq!(numbers(&rows), [10, 9, 7, 3, 2]);
        merge(&mut rows, [2, 1].map(row).into(), true);
        assert_eq!(numbers(&rows), [10, 9, 7, 3, 2, 1]);
        merge(&mut rows, Vec::new(), false);
        assert!(rows.is_empty());
    }

    #[test]
    fn a_saved_file_never_takes_the_place_of_another() {
        let dir = tempfile::tempdir().unwrap();
        let file = Attachment { name: "../notes.txt".into(), kind: "text/plain".into(), bytes: b"new"[..].into() };
        std::fs::write(dir.path().join("notes.txt"), "old").unwrap();
        let saved = save(&varco_mail_core::file_name(&file.name), &file.bytes, dir.path()).unwrap();
        assert_eq!(saved, dir.path().join("notes (2).txt"));
        assert_eq!(std::fs::read(dir.path().join("notes.txt")).unwrap(), b"old");
        // In its place only where the person agreed to, and the old one can be had back.
        let bin = Bin::at(dir.path().join("trash"));
        save_as(&file, dir.path().join("notes.txt"), &bin).unwrap();
        assert_eq!(std::fs::read(dir.path().join("notes.txt")).unwrap(), b"new");
        assert_eq!(std::fs::read(&bin.list()[0].path).unwrap(), b"old");
        assert!(!dir.path().join("Saving.part").exists());
    }
}

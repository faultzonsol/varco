//! Sites' notifications: the person's answers, told to the engine, and what the sites say, given to the system.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::*;
use varco_view::PageView;
use varco_view::api::{NotifyNews, SiteNote};

use crate::address;
#[cfg(target_os = "linux")]
use crate::bus;
use crate::shell::Shell;

/// The kind of the answers kept that are about notifications.
pub const KIND: &str = "Notifications";
/// The most a site has on the screen, and how many it shows in a minute.
const AT_ONCE: usize = 8;
const IN_A_MINUTE: usize = 20;
/// The longest title and text, in characters.
const TITLE_MOST: usize = 120;
const TEXT_MOST: usize = 400;

/// By site, whether it may show notifications.
pub type Answers = HashMap<String, bool>;
type AnswersCallback = Box<dyn Fn(Answers)>;

/// The answers of the person, that the engine must know before a page asks: it starts after
/// they were read, and some change while it runs.
#[derive(Clone, Default)]
pub struct Choices(Rc<Told>);

#[derive(Default)]
struct Told {
    answers: RefCell<Answers>,
    tell: RefCell<Option<AnswersCallback>>,
}

impl Choices {
    pub fn set(&self, permissions: &BTreeMap<String, BTreeMap<String, bool>>) {
        let answers: Answers = permissions.iter().filter_map(|(site, kinds)| Some((site.clone(), *kinds.get(KIND)?))).collect();
        self.0.answers.replace(answers.clone());
        if let Some(tell) = &*self.0.tell.borrow() {
            tell(answers);
        }
    }

    /// Who is told, now and at every change.
    #[cfg_attr(not(feature = "engine"), allow(dead_code))]
    pub fn tell(&self, tell: impl Fn(Answers) + 'static) {
        tell(self.0.answers.borrow().clone());
        self.0.tell.replace(Some(Box::new(tell)));
    }
}

struct Shown {
    /// Its name here and for the system.
    key: String,
    /// Which one it is of all those shown.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    number: u64,
    id: u64,
    origin: String,
    page: WeakEntity<PageView>,
    shell: WeakEntity<Shell>,
    window: AnyWindowHandle,
}

impl Shown {
    fn say(&self, news: NotifyNews, cx: &mut App) {
        let id = self.id;
        let _ = self.page.update(cx, |page, cx| page.notify_news(id, news, cx));
    }
}

#[derive(Default)]
struct Notes {
    shown: Vec<Shown>,
    /// When each site showed its last ones.
    lately: HashMap<String, VecDeque<Instant>>,
    next: u64,
    #[cfg(target_os = "linux")]
    bus: Option<async_channel::Sender<bus::Ask>>,
}

impl Global for Notes {}

/// What the system says of the notifications it was given.
pub fn listen(cx: &mut App) {
    #[cfg(target_os = "linux")]
    {
        let (ask, asks) = async_channel::unbounded();
        let (says, said) = async_channel::unbounded();
        cx.default_global::<Notes>().bus = Some(ask);
        cx.background_executor().spawn(bus::run(asks, says)).detach();
        cx.spawn(async move |cx| {
            while let Ok(said) = said.recv().await {
                cx.update(|cx| match said {
                    bus::Said::Shown(key) => {
                        if let Some(shown) = cx.default_global::<Notes>().shown.iter().find(|shown| shown.key == key) {
                            let (page, id) = (shown.page.clone(), shown.id);
                            let _ = page.update(cx, |page, cx| page.notify_news(id, NotifyNews::Shown, cx));
                        }
                    }
                    bus::Said::Clicked(key) => clicked(&key, cx),
                    bus::Said::Gone(key) => closed(key, cx),
                    bus::Said::Failed(key) => {
                        if let Some(shown) = take(cx, |shown| shown.key == key) {
                            shown.say(NotifyNews::Failed, cx);
                        }
                    }
                });
            }
        })
        .detach();
    }
    #[cfg(not(target_os = "linux"))]
    cx.on_system_notification_response(|response, cx| clicked(&response.tag, cx));
}

/// A click on a notification brings its page to the front.
fn clicked(key: &str, cx: &mut App) {
    let Some(shown) = take(cx, |shown| shown.key == key) else { return };
    shown.say(NotifyNews::Clicked, cx);
    shown.say(NotifyNews::Closed, cx);
    dismiss(&shown.key, cx);
    let _ = shown.window.update(cx, |_, window, cx| {
        let _ = shown.shell.update(cx, |shell, cx| shell.show_page(&shown.page, window, cx));
        window.activate_window();
    });
    cx.activate(true);
}

/// The desktop closed it: for a click, unless none is said in a moment.
#[cfg(target_os = "linux")]
fn closed(key: String, cx: &mut App) {
    let Some(number) = cx.default_global::<Notes>().shown.iter().find(|shown| shown.key == key).map(|shown| shown.number) else { return };
    cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_millis(300)).await;
        cx.update(|cx| {
            if let Some(shown) = take(cx, |shown| shown.number == number) {
                shown.say(NotifyNews::Closed, cx);
            }
        });
    })
    .detach();
}

fn dismiss(key: &str, cx: &mut App) {
    #[cfg(target_os = "linux")]
    if let Some(bus) = &cx.default_global::<Notes>().bus {
        let _ = bus.try_send(bus::Ask::Close(key.to_owned()));
    }
    #[cfg(not(target_os = "linux"))]
    cx.dismiss_system_notification(key);
}

pub fn show(note: SiteNote, page: &Entity<PageView>, shell: WeakEntity<Shell>, window: AnyWindowHandle, cx: &mut App) {
    let notes = cx.default_global::<Notes>();
    let now = Instant::now();
    let lately = notes.lately.entry(note.origin.clone()).or_default();
    lately.retain(|then| now.duration_since(*then) < Duration::from_secs(60));
    if lately.len() >= IN_A_MINUTE {
        page.update(cx, |page, cx| page.notify_news(note.id, NotifyNews::Failed, cx));
        return;
    }
    lately.push_back(now);
    notes.next += 1;
    let number = notes.next;
    let key = if note.tag.is_empty() { number.to_string() } else { format!("{} {}", note.origin, note.tag) };
    // The new one takes the place of one with the same name, and the oldest goes when a site has many.
    if let Some(before) = take(cx, |shown| shown.key == key) {
        before.say(NotifyNews::Closed, cx);
    } else if cx.default_global::<Notes>().shown.iter().filter(|shown| shown.origin == note.origin).count() >= AT_ONCE
        && let Some(oldest) = take(cx, |shown| shown.origin == note.origin)
    {
        dismiss(&oldest.key, cx);
        oldest.say(NotifyNews::Closed, cx);
    }
    let (title, text) = words(&note);
    let id = note.id;
    let origin = note.origin;
    #[cfg(target_os = "linux")]
    if let Some(bus) = &cx.default_global::<Notes>().bus {
        let _ = bus.try_send(bus::Ask::Show { key: key.clone(), title, text, icon: note.icon, silent: note.silent, sticky: note.sticky });
    }
    #[cfg(not(target_os = "linux"))]
    cx.show_system_notification(SystemNotification { tag: key.clone().into(), title: title.into(), body: text.into(), actions: Vec::new() });
    let shown = Shown { key, number, id, origin, page: page.downgrade(), shell, window };
    // GPUI does not say whether the system took it.
    #[cfg(not(target_os = "linux"))]
    shown.say(NotifyNews::Shown, cx);
    cx.default_global::<Notes>().shown.push(shown);
}

/// The page took it back.
pub fn close(id: u64, page: &Entity<PageView>, cx: &mut App) {
    let page = page.downgrade();
    if let Some(shown) = take(cx, |shown| shown.id == id && shown.page == page) {
        dismiss(&shown.key, cx);
        shown.say(NotifyNews::Closed, cx);
    }
}

fn take(cx: &mut App, which: impl Fn(&Shown) -> bool) -> Option<Shown> {
    let shown = &mut cx.default_global::<Notes>().shown;
    let at = shown.iter().position(which)?;
    Some(shown.remove(at))
}

/// The title and the text: whose it is comes first, where a long text can't push it out.
fn words(note: &SiteNote) -> (String, String) {
    let cut = |text: &str, most: usize| match text.char_indices().nth(most) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    };
    let site = varco_view::name_end(&address::host(&note.origin), 60);
    let title = if note.title.trim().is_empty() { site.clone() } else { cut(note.title.trim(), TITLE_MOST) };
    let text = cut(note.body.trim(), TEXT_MOST);
    // On Linux the text can have marks in it, links and pictures: a site's are only text.
    let text = if cfg!(target_os = "linux") { text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;") } else { text };
    (title, if text.is_empty() { site } else { format!("{site}\n{text}") })
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::rc::Rc;

    use varco_view::api::SiteNote;

    use super::{Answers, Choices, KIND, TITLE_MOST, words};

    #[test]
    fn whose_it_is_comes_first() {
        let note = |title: &str, body: &str| SiteNote { origin: "https://chat.example".into(), title: title.into(), body: body.into(), ..Default::default() };
        assert_eq!(words(&note("Ann", "Hello")), ("Ann".into(), "chat.example\nHello".into()));
        assert_eq!(words(&note(" ", "")), ("chat.example".into(), "chat.example".into()));
        assert_eq!(words(&note(&"x".repeat(500), "")).0.chars().count(), TITLE_MOST + 1);
        #[cfg(target_os = "linux")]
        assert_eq!(words(&note("a", "<a href='x'>b</a> &")).1, "chat.example\n&lt;a href='x'&gt;b&lt;/a&gt; &amp;");
    }

    #[test]
    fn the_engine_hears_the_answers_kept_and_the_new_ones() {
        let choices = Choices::default();
        let mut all = BTreeMap::from([("https://a.example".to_owned(), BTreeMap::from([(KIND.to_owned(), true), ("Camera".to_owned(), false)]))]);
        choices.set(&all);
        let heard = Rc::new(RefCell::new(Vec::new()));
        choices.tell({
            let heard = heard.clone();
            move |answers| heard.borrow_mut().push(answers)
        });
        all.insert("https://b.example".into(), BTreeMap::from([(KIND.to_owned(), false)]));
        choices.set(&all);
        let heard = heard.borrow();
        assert_eq!(heard[0], Answers::from([("https://a.example".into(), true)]));
        assert_eq!(heard[1], Answers::from([("https://a.example".into(), true), ("https://b.example".into(), false)]));
    }
}

//! The search among the tabs open in every window, and those closed last.

use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::address;
use crate::shell::{Panel, Shell};
use crate::store::{Saved, store};
use crate::theme::size;
use crate::ui::{heading, icon, panel, row, site_icon, small};

const CLOSED_MOST: usize = 6;

/// A tab found: where it is, or what it was.
#[derive(Clone)]
enum Found {
    Open { shell: WeakEntity<Shell>, window: AnyWindowHandle, id: u64, here: bool },
    Closed,
}

impl Shell {
    pub fn search_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel == Some(Panel::Tabs) {
            return self.close_panel(window, cx);
        }
        self.open_panel(Panel::Tabs, window, cx);
        self.tabs_chosen = 0;
        self.tabs_text.update(cx, |text, cx| {
            text.set_value("", window, cx);
            text.focus(window, cx);
        });
    }

    /// The tabs what is typed fits: this window's, the other ones', and those closed.
    fn found_tabs(&self, cx: &Context<Self>) -> Vec<(Found, Saved)> {
        let typed = self.tabs_text.read(cx).value().to_lowercase();
        let fits = |saved: &Saved| {
            let text = format!("{} {}", saved.title, address::short(&saved.url)).to_lowercase();
            typed.split_whitespace().all(|word| text.contains(word))
        };
        let me = cx.weak_entity();
        let mut found = Vec::new();
        let mut take = |shell: &Shell, weak: &WeakEntity<Shell>, window: AnyWindowHandle, here: bool| {
            for (n, tab) in shell.tabs.iter().enumerate() {
                // The one on screen is where one is already.
                if here && n == shell.active {
                    continue;
                }
                let saved = Saved { title: tab.shown_title(), ..tab.saved() };
                if fits(&saved) {
                    found.push((Found::Open { shell: weak.clone(), window, id: tab.id, here }, saved));
                }
            }
        };
        let shells = store(cx).read(cx).shells.clone();
        if let Some((_, window)) = shells.iter().find(|(shell, _)| *shell == me) {
            take(self, &me, *window, true);
        }
        for (weak, window) in shells.iter().filter(|(shell, _)| *shell != me) {
            // What is private is seen from private windows alone.
            if let Some(shell) = weak.upgrade().filter(|shell| shell.read(cx).private == self.private) {
                take(shell.read(cx), weak, *window, false);
            }
        }
        found.extend(self.closed().filter(|saved| fits(saved)).take(CLOSED_MOST).map(|saved| (Found::Closed, saved.clone())));
        found
    }

    pub fn open_found_tab(&mut self, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some((found, saved)) = self.found_tabs(cx).into_iter().nth(n) else { return };
        self.close_panel(window, cx);
        match found {
            Found::Open { id, here: true, .. } => self.show_id(id, window, cx),
            Found::Open { shell, window, id, .. } => cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, cx| {
                    window.activate_window();
                    let _ = shell.update(cx, |shell, cx| shell.show_id(id, window, cx));
                });
            }),
            Found::Closed => {
                self.open_tab(&saved.url, 0, false, window, cx);
            }
        }
    }

    pub fn render_tabs(&mut self, wide: Pixels, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let found = self.found_tabs(cx);
        let n = found.len();
        self.tabs_chosen = self.tabs_chosen.min(n.saturating_sub(1));
        store(cx).update(cx, |store, _| store.load_icons(found.iter().map(|(_, saved)| saved.url.clone())));
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut group = "";
        for (at, (found, saved)) in found.into_iter().enumerate() {
            let (name, tag) = match &found {
                Found::Open { here: true, .. } => ("Open tabs", ""),
                Found::Open { .. } => ("Open tabs", "Other window"),
                Found::Closed => ("Recently closed", ""),
            };
            if name != group {
                rows.push(heading(name, &p).px(px(10.0)).pt(px(if group.is_empty() { 2.0 } else { 12.0 })).pb(px(4.0)).into_any_element());
                group = name;
            }
            let chosen = at == self.tabs_chosen;
            let close = match found {
                Found::Open { id, here: true, .. } => Some(id),
                _ => None,
            };
            rows.push(
                row(("found-tab", at), chosen, &p)
                    .tab_stop(false)
                    .group("found")
                    .h(px(36.0))
                    .child(if saved.url.is_empty() { icon("app-window", 16.0, p.muted).into_any_element() } else { site_icon(store(cx).read(cx).icon(&saved.url), &address::host(&saved.url), 16.0, &p) })
                    .child(div().flex_none().max_w(relative(0.6)).truncate().child(if saved.title.is_empty() { address::short(&saved.url) } else { saved.title.clone() }))
                    .child(div().flex_1().min_w_0().truncate().text_color(p.muted).child(address::short(&saved.url)))
                    .when(!tag.is_empty(), |el| el.child(div().flex_none().text_size(px(size::SMALL)).text_color(p.muted).child(tag)))
                    .children(close.map(|id| {
                        small("found-close", "x", "Close tab", &p).tab_stop(false).when(!chosen, |el| el.invisible().group_hover("found", |s| s.visible())).on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.close(id, window, cx);
                            // Closing a tab shows the page: the search stays.
                            this.panel = Some(Panel::Tabs);
                            this.tabs_text.update(cx, |text, cx| text.focus(window, cx));
                        }))
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| this.open_found_tab(at, window, cx)))
                    .into_any_element(),
            );
        }
        panel(&p)
            .w(wide)
            .p(px(5.0))
            .child(div().flex().flex_none().items_center().h(px(40.0)).px(px(10.0)).child(icon("search", 16.0, p.muted)).child(div().flex_1().min_w_0().child(Input::new(&self.tabs_text).appearance(false).text_size(px(size::TEXT)))))
            .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                match event.keystroke.key.as_str() {
                    _ if n == 0 => return,
                    "down" => this.tabs_chosen = (this.tabs_chosen + 1) % n,
                    "up" => this.tabs_chosen = (this.tabs_chosen + n - 1) % n,
                    _ => return,
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .map(|el| {
                if rows.is_empty() {
                    let typed = !self.tabs_text.read(cx).value().is_empty();
                    return el.child(div().pt(px(12.0)).pb(px(20.0)).text_center().text_color(p.muted).child(if typed { "No matching tabs" } else { "No other tabs open" }));
                }
                el.child(div().id("found-tabs").flex().flex_col().max_h(window.viewport_size().height * 0.55).overflow_y_scroll().children(rows))
            })
    }
}

//! The menus a page opens: the options of a `<select>`, the times of a time field, and what
//! the right button offers.

use std::rc::Rc;

use gpui_kit::component::{ActiveTheme as _, Theme};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_api::{Command, EditAction, SelectOption};

use crate::view::{PageEvent, PageView};

/// The plate every menu and panel of the page lies on.
pub(crate) fn card(theme: &Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .p(px(5.0))
        .rounded(px(10.0))
        .border_1()
        .border_color(theme.border)
        .bg(theme.popover)
        .text_color(theme.popover_foreground)
        .text_size(px(13.0))
        .shadow(shadow(theme))
        .occlude()
}

pub(crate) fn shadow(theme: &Theme) -> Vec<BoxShadow> {
    let dark = theme.is_dark();
    let layer = |y: f32, blur: f32, a: f32| BoxShadow {
        color: hsla(0.0, 0.0, 0.0, a),
        offset: point(px(0.0), px(y)),
        blur_radius: px(blur),
        spread_radius: px(0.0),
        inset: false,
    };
    vec![layer(8.0, 28.0, if dark { 0.45 } else { 0.14 }), layer(1.0, 3.0, if dark { 0.3 } else { 0.06 })]
}

/// `card` with its corner at `at`, moved to stay in the window.
pub(crate) fn floating(at: Point<Pixels>, card: impl IntoElement) -> AnyElement {
    deferred(anchored().position(at).snap_to_window_with_margin(px(8.0)).child(card)).with_priority(2).into_any_element()
}

fn row(id: impl Into<ElementId>, theme: &Theme) -> Stateful<Div> {
    div().id(id).flex().flex_none().items_center().h(px(28.0)).px(px(10.0)).gap(px(24.0)).rounded(px(6.0)).cursor_default()
        .hover({
            let hover = theme.accent;
            move |s| s.bg(hover)
        })
}

pub(crate) struct SelectMenu {
    pub options: Vec<SelectOption>,
    pub selected: Option<usize>,
    /// Under the control, in window coordinates.
    pub at: Point<Pixels>,
    pub width: Pixels,
    pub scroll: ScrollHandle,
    /// They are times, for a time field: the answer is the label.
    pub times: bool,
}

impl SelectMenu {
    /// The option `by` steps from the one chosen (disabled ones skipped), kept in sight.
    pub fn step(&mut self, by: isize) {
        let free: Vec<usize> = self.options.iter().filter(|o| !o.disabled).map(|o| o.id).collect();
        let at = free.iter().position(|id| Some(*id) == self.selected);
        let to = at.map_or(0, |at| at.saturating_add_signed(by).min(free.len().saturating_sub(1)));
        self.selected = free.get(to).copied().or(self.selected);
        self.reveal();
    }

    /// The first option after the chosen one that begins with `letter`.
    pub fn jump(&mut self, letter: &str) {
        let at = self.options.iter().position(|o| Some(o.id) == self.selected).map_or(0, |i| i + 1);
        let (before, after) = self.options.split_at(at.min(self.options.len()));
        let letter = letter.to_lowercase();
        let begins = |o: &&SelectOption| !o.disabled && o.label.trim_start().to_lowercase().starts_with(&letter);
        if let Some(found) = after.iter().chain(before).find(begins) {
            self.selected = Some(found.id);
            self.reveal();
        }
    }

    /// Scroll to the chosen option (the groups' titles are rows too).
    pub fn reveal(&self) {
        let mut row = 0;
        let mut group: Option<&str> = None;
        for option in &self.options {
            if option.group.as_deref() != group {
                group = option.group.as_deref();
                row += usize::from(group.is_some());
            }
            if Some(option.id) == self.selected {
                self.scroll.scroll_to_item(row);
                return;
            }
            row += 1;
        }
    }
}

/// What was under the pointer when the right button was pressed.
pub(crate) struct ContextMenu {
    pub at: Point<Pixels>,
    pub link: Option<String>,
    pub image: Option<String>,
    pub selection: String,
    pub editable: bool,
    /// The one the arrows are on.
    pub chosen: Option<usize>,
}

type Act = Rc<dyn Fn(&mut PageView, &mut Context<PageView>)>;
type Offer = (&'static str, &'static str, bool, Act);

impl PageView {
    pub(crate) fn choose(&mut self, chosen: Option<usize>, cx: &mut Context<Self>) {
        let Some(menu) = self.select.take() else { return };
        if menu.times {
            let time = menu.options.into_iter().find(|o| Some(o.id) == chosen);
            return self.date_done(time.map(|o| o.label), cx);
        }
        self.send(Command::SelectDone { tab: self.tab, chosen }, cx);
        cx.notify();
    }

    pub(crate) fn select_key(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(menu) = &mut self.select else { return };
        match key {
            "escape" => self.choose(None, cx),
            "enter" | "space" | "tab" => {
                let chosen = menu.selected;
                self.choose(chosen, cx);
            }
            "down" => menu.step(1),
            "up" => menu.step(-1),
            "pagedown" => menu.step(10),
            "pageup" => menu.step(-10),
            "home" => menu.step(isize::MIN / 2),
            "end" => menu.step(isize::MAX / 2),
            letter if letter.chars().count() == 1 => menu.jump(letter),
            _ => {}
        }
        cx.notify();
    }

    pub(crate) fn render_select(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.select.as_ref()?;
        // A list not drawn yet does not know where its rows are: asked again once it is.
        if menu.selected.is_some() && menu.scroll.bounds().size.height == px(0.0) {
            cx.on_next_frame(window, |this, _, cx| {
                if let Some(menu) = &this.select {
                    menu.reveal();
                    cx.notify();
                }
            });
        }
        let theme = cx.theme().clone();
        let mut list = div().id("select-list").flex().flex_col().gap(px(1.0)).max_h(px(320.0)).overflow_y_scroll().track_scroll(&menu.scroll);
        let mut group: Option<&str> = None;
        for option in &menu.options {
            if option.group.as_deref() != group {
                group = option.group.as_deref();
                if let Some(label) = group {
                    let title = div().flex_none().px(px(10.0)).pt(px(8.0)).pb(px(3.0)).text_size(px(11.5)).text_color(theme.muted_foreground);
                    list = list.child(title.child(label.to_owned()));
                }
            }
            let id = option.id;
            list = list.child(
                row(("select-option", id), &theme)
                    .when(menu.selected == Some(id), |el| el.bg(theme.accent).font_weight(FontWeight::MEDIUM))
                    .child(option.label.clone())
                    .when(option.disabled, |el| el.opacity(0.4))
                    .when(!option.disabled, |el| el.on_click(cx.listener(move |this, _, _, cx| this.choose(Some(id), cx)))),
            );
        }
        let card = card(&theme)
            .min_w(menu.width.max(px(140.0)))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.choose(None, cx)))
            .child(list);
        Some(floating(menu.at, card))
    }

    /// What the menu offers, in groups: the label, the key, whether it can be done, and doing it.
    fn context_groups(&self) -> Vec<Vec<Offer>> {
        let Some(menu) = &self.context else { return Vec::new() };
        let command = |command: Command| -> Act { Rc::new(move |this, cx| this.send(command.clone(), cx)) };
        let copy = |text: &str| -> Act {
            let text = text.to_owned();
            Rc::new(move |_, cx| cx.write_to_clipboard(ClipboardItem::new_string(text.clone())))
        };
        let open = |url: &str| -> Act {
            let url = url.to_owned();
            Rc::new(move |_, cx| cx.emit(PageEvent::OpenTab { url: url.clone(), sandbox: 0, background: true }))
        };
        let apart = |url: &str, private: bool| -> Act {
            let url = url.to_owned();
            Rc::new(move |_, cx| cx.emit(PageEvent::OpenWindow { url: url.clone(), private }))
        };
        let opens = |url: &str| may_open(self.url(), url);
        let tab = self.tab;
        let edit = |action| command(Command::Edit { tab, action });
        let mut groups: Vec<Vec<Offer>> = Vec::new();
        if let Some(link) = &menu.link {
            let mut group = vec![("Open link in new tab", "", opens(link), open(link))];
            if self.opens_windows {
                group.push(("Open link in new window", "", opens(link), apart(link, false)));
                group.push(("Open link in private window", "", opens(link), apart(link, true)));
            }
            group.push(("Save link as…", "", true, command(Command::Download { tab, url: link.clone() })));
            group.push(("Copy link address", "", true, copy(link)));
            groups.push(group);
        }
        if let Some(image) = &menu.image {
            groups.push(vec![
                ("Open image in new tab", "", opens(image), open(image)),
                ("Save image as…", "", true, command(Command::Download { tab, url: image.clone() })),
                ("Copy image address", "", true, copy(image)),
            ]);
        }
        let selected = !menu.selection.is_empty();
        if menu.editable {
            groups.push(vec![
                ("Undo", "Z", true, edit(EditAction::Undo)),
                ("Cut", "X", selected, edit(EditAction::Cut)),
                ("Copy", "C", selected, edit(EditAction::Copy)),
                ("Paste", "V", true, edit(EditAction::Paste)),
                ("Select all", "A", true, edit(EditAction::SelectAll)),
            ]);
        } else if selected {
            let text = menu.selection.clone();
            groups.push(vec![
                ("Copy", "C", true, edit(EditAction::Copy)),
                ("Search for selected text", "", true, Rc::new(move |_, cx| cx.emit(PageEvent::Search(text.clone())))),
            ]);
        }
        if groups.is_empty() {
            groups.push(vec![
                ("Back", "", self.can_back, Rc::new(|this, cx| this.back(cx))),
                ("Forward", "", self.can_forward, Rc::new(|this, cx| this.forward(cx))),
                ("Reload", "R", true, command(Command::Reload { tab })),
            ]);
            let mut group: Vec<Offer> = vec![("Copy page address", "", true, copy(self.url())), ("Select all", "A", true, edit(EditAction::SelectAll))];
            if self.saves_pages {
                group.insert(0, ("Save page", "S", true, Rc::new(|this, cx| this.save(cx))));
            }
            groups.push(group);
        }
        groups
    }

    /// The arrows go through what can be done, Enter does it.
    pub(crate) fn context_key(&mut self, key: &str, cx: &mut Context<Self>) {
        let offers: Vec<Offer> = self.context_groups().into_iter().flatten().collect();
        let free: Vec<usize> = (0..offers.len()).filter(|n| offers[*n].2).collect();
        let Some(menu) = &mut self.context else { return };
        let at = menu.chosen.and_then(|chosen| free.iter().position(|n| *n == chosen));
        match key {
            "escape" => self.context = None,
            "down" => menu.chosen = free.get(at.map_or(0, |at| (at + 1) % free.len())).copied(),
            "up" => menu.chosen = free.get(at.map_or(free.len(), |at| at + free.len()).wrapping_sub(1) % free.len().max(1)).copied(),
            "enter" | "space" => {
                if let Some(chosen) = menu.chosen {
                    self.context = None;
                    (offers[chosen].3)(self, cx);
                }
            }
            _ => {}
        }
        cx.notify();
    }

    pub(crate) fn render_context_menu(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (at, chosen) = self.context.as_ref().map(|menu| (menu.at, menu.chosen))?;
        let theme = cx.theme().clone();
        let mut card = card(&theme).min_w(px(220.0)).on_mouse_down_out(cx.listener(|this, _, _, cx| {
            this.context = None;
            cx.notify();
        }));
        let mut n = 0;
        for (g, group) in self.context_groups().into_iter().enumerate() {
            if g > 0 {
                card = card.child(div().h(px(1.0)).mx(px(-5.0)).my(px(5.0)).bg(theme.border));
            }
            for (label, key, enabled, act) in group {
                card = card.child(
                    row(("context", n), &theme)
                        .justify_between()
                        .when(chosen == Some(n), |el| el.bg(theme.accent))
                        .child(label.to_owned())
                        .when(!key.is_empty(), |el| {
                            let keys = if cfg!(target_os = "macos") { format!("⌘{key}") } else { format!("Ctrl+{key}") };
                            el.child(div().text_size(px(12.0)).text_color(theme.muted_foreground).child(keys))
                        })
                        .when(!enabled, |el| el.opacity(0.4))
                        .when(enabled, |el| {
                            el.on_click(cx.listener(move |this, _, _, cx| {
                                this.context = None;
                                act(this, cx);
                                cx.notify();
                            }))
                        }),
                );
                n += 1;
            }
        }
        Some(floating(at, card))
    }
}

/// Whether the menu of the page at `page` opens `url`, which is the page's to choose: a file of
/// the person's only from another one, and no script nor page of the app's own.
fn may_open(page: &str, url: &str) -> bool {
    match url.split_once(':').map_or("", |(scheme, _)| scheme) {
        "http" | "https" | "blob" | "data" => true,
        "file" => page.starts_with("file:"),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    fn menu(labels: &[(&str, bool)]) -> SelectMenu {
        let option = |(id, (label, disabled)): (usize, &(&str, bool))| SelectOption {
            id,
            label: label.to_string(),
            disabled: *disabled,
            group: None,
        };
        SelectMenu {
            options: labels.iter().enumerate().map(option).collect(),
            selected: Some(0),
            at: Point::default(),
            width: px(0.0),
            scroll: ScrollHandle::new(),
            times: false,
        }
    }

    #[test]
    fn keys_move_in_a_select_past_what_is_disabled() {
        let mut menu = menu(&[("Italy", false), ("Japan", true), ("Kenya", false), ("Iceland", false)]);
        menu.step(1);
        assert_eq!(menu.selected, Some(2));
        menu.step(10);
        assert_eq!(menu.selected, Some(3));
        menu.jump("i");
        assert_eq!(menu.selected, Some(0));
        menu.jump("j");
        assert_eq!(menu.selected, Some(0), "disabled");
    }

    #[test]
    fn a_site_opens_no_file_from_its_menu() {
        assert!(may_open("https://a.org/", "https://b.org/"));
        assert!(!may_open("https://a.org/", "file:///etc/passwd"));
        assert!(may_open("file:///home/a/index.html", "file:///home/a/b.html"));
        assert!(!may_open("https://a.org/", "javascript:alert(1)") && !may_open("https://a.org/", "varco://settings"));
    }
}

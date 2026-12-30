//! How the window looks.

use crate::{Act, Ask, Pad, Tab, View};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::input::Editor;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::text::TextView;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_documents::Kind;
use varco_documents::choose::program;
use varco_documents::transfer::{display_name, display_place};
use varco_ui::controls::{Tone, banner, button, field, icon, keys, opener, reachable, segmented, small, tip, tool};
use varco_ui::theme::{self, Palette, size};
use varco_ui::titlebar;

impl Pad {
    fn popup(&mut self, rows: Vec<Option<(&'static str, String, &'static str, Row)>>, at: Point<Pixels>, w: &mut Window, cx: &mut Context<Self>) {
        let p = Palette::system(w.appearance());
        let pad = cx.entity();
        let menu = PopupMenu::build(w, cx, |menu, _, _| rows.into_iter().fold(menu.min_w(px(230.)).max_w(px(420.)), |menu, row| {
            let Some((glyph, label, key, what)) = row else { return menu.separator() };
            let pad = pad.clone();
            menu.item(PopupMenuItem::element(move |_, _| {
                div().flex().flex_1().min_w_0().items_center().gap(px(10.)).h(px(28.)).text_size(px(size::TEXT))
                    .child(if glyph.is_empty() { div().flex_none().size(px(16.)).into_any_element() } else { icon(glyph, 16., p.muted).into_any_element() })
                    .child(div().flex_1().min_w_0().truncate().child(label.clone()))
                    .child(div().flex_none().pl(px(20.)).text_size(px(size::SMALL)).text_color(p.muted).child(keys(key)))
            }).on_click(move |_, w, cx| {
                let (pad, what) = (pad.clone(), what.clone());
                w.defer(cx, move |w, cx| pad.update(cx, |pad, cx| {
                    pad.menu = None;
                    match what { Row::Act(act) => pad.act(act, w, cx), Row::Open(path) => pad.open_all(vec![path], w, cx) }
                }));
            }))
        }));
        let closed = cx.subscribe_in(&menu, w, |this, _, _: &DismissEvent, w, cx| {
            this.menu = None;
            if this.line.is_none() { this.to_editor(w, cx) }
        });
        // Once the press that opened it is over: the press gives the focus to what is under it.
        let handle = menu.focus_handle(cx);
        w.defer(cx, move |w, cx| handle.focus(w, cx));
        self.menu = Some((at, menu, closed));
        cx.notify();
    }

    fn more(&mut self, at: Point<Pixels>, w: &mut Window, cx: &mut Context<Self>) {
        let row = |glyph, label: &str, key, act| Some((glyph, label.to_owned(), key, Row::Act(act)));
        let on = |yes: bool| if yes { "check" } else { "" };
        let mut rows = vec![
            row("save", if self.quick { "Save a copy…" } else { "Save as…" }, "Ctrl+Shift+S", Act::SaveAs), None,
            row("undo-2", "Undo", "Ctrl+Z", Act::Undo), row("redo-2", "Redo", "Ctrl+Shift+Z", Act::Redo), None,
            row("search", "Find", "Ctrl+F", Act::Find), row("case-sensitive", "Replace", "Ctrl+H", Act::Replace), row("corner-down-left", "Go to line…", "Ctrl+G", Act::Line), None,
            row(on(self.wrap), "Wrap long lines", "", Act::Wrap), row(on(self.numbers), "Line numbers", "", Act::Numbers),
            row("zoom-in", "Bigger text", "Ctrl++", Act::Bigger), row("zoom-out", "Smaller text", "Ctrl+-", Act::Smaller), None,
        ];
        if !self.quick { rows.push(row("history", "What changed since the last save", "Ctrl+Shift+D", Act::Changes)) }
        if self.tab().doc.is_some() { rows.extend([row("folder", "Show in Files", "", Act::Reveal), row("link", "Copy path", "", Act::CopyPath)]) }
        self.popup(rows, at, w, cx);
    }

    fn recents(&mut self, at: Point<Pixels>, w: &mut Window, cx: &mut Context<Self>) {
        let mut rows: Vec<_> = self.recent.iter().filter(|path| path.is_file()).map(|path| Some(("file-text", display_name(path), "", Row::Open(path.clone())))).collect();
        rows.extend([None, Some(("folder-open", "Another file…".into(), "Ctrl+O", Row::Act(Act::Open)))]);
        self.popup(rows, at, w, cx);
    }

    fn toolbar(&self, wide: bool, p: &Palette, cx: &Context<Self>) -> Div {
        let act = |act: Act| cx.listener(move |this: &mut Pad, _: &ClickEvent, w: &mut Window, cx: &mut Context<Pad>| this.act(act, w, cx));
        let tab = self.tab();
        let views = tab.kind().is_some_and(Kind::rendered);
        let chosen = match tab.view { View::Both => 1, View::Read => 2, View::Write => 0, View::Changes => usize::MAX };
        let pad = cx.entity().downgrade();
        div().flex().flex_none().items_center().gap(px(4.)).h(px(48.)).px(px(12.)).border_b_1().border_color(p.line)
            .child(tool("new", "plus", "New  Ctrl+N", true, p).on_click(act(Act::New)))
            .child(tool("open", "folder-open", "Open  Ctrl+O", true, p).on_click(act(Act::Open)))
            .when(!self.recent.is_empty(), |bar| bar.child(opener("recent", "clock", "Recent files", self.menu.is_some(), p).on_click(cx.listener(|this, event: &ClickEvent, w, cx| this.recents(event.position() + point(px(-20.), px(16.)), w, cx)))))
            .when(!self.quick, |bar| bar.child(tool("save", "save", "Save  Ctrl+S", tab.dirty || tab.doc.is_none(), p).on_click(act(Act::Save))))
            .child(tool("find", "search", "Find  Ctrl+F", true, p).on_click(act(Act::Find)))
            .child(div().flex_1())
            .when(views, |bar| bar.child(segmented("view", if wide { &[("pencil", "Write"), ("columns-2", "Both"), ("eye", "Read")] } else { &[("pencil", ""), ("columns-2", ""), ("eye", "")] }, chosen, p, move |i, w, cx| {
                let _ = pad.update(cx, |this, cx| this.act([Act::Write, Act::Both, Act::Read][i], w, cx));
            })))
            .child(opener("more", "ellipsis", "More", self.menu.is_some(), p).ml(px(4.)).on_click(cx.listener(|this, event: &ClickEvent, w, cx| this.more(event.position() - point(px(230.), px(-16.)), w, cx))))
    }

    fn tab_row(&self, p: &Palette, cx: &Context<Self>) -> Stateful<Div> {
        let names: Vec<String> = self.tabs.iter().map(Tab::name).collect();
        div().id("tabs").flex().flex_none().items_center().gap(px(2.)).h(px(40.)).px(px(8.)).bg(p.bar).border_b_1().border_color(p.line).overflow_x_scroll()
            .children(self.tabs.iter().enumerate().map(|(i, tab)| {
                let on = i == self.active;
                let hover = p.hover;
                // Two files with one name are told apart by their folder.
                let folder = tab.path().and_then(|path| path.parent()).filter(|_| names.iter().filter(|name| **name == names[i]).count() > 1).map(display_name);
                reachable(div().id(("tab", tab.id)), p).role(Role::Tab).aria_label(names[i].clone()).aria_selected(on)
                    .flex().flex_none().items_center().gap(px(7.)).h(px(30.)).max_w(px(220.)).pl(px(11.)).pr(px(4.)).rounded(px(size::RADIUS)).text_size(px(13.))
                    .when(on, |el| el.bg(p.tab).font_weight(FontWeight::MEDIUM)).when(!on, |el| el.text_color(p.muted).hover(move |s| s.bg(hover)))
                    .when(tab.dirty, |el| el.child(div().flex_none().size(px(7.)).rounded_full().bg(p.accent)))
                    .child(div().min_w_0().truncate().child(names[i].clone()))
                    .when_some(folder, |el, folder| el.child(div().flex_none().text_size(px(size::SMALL)).text_color(p.muted).child(folder)))
                    .child(small(("close", tab.id), "x", "Close  Ctrl+W", p).on_click(cx.listener(move |this, _, w, cx| { cx.stop_propagation(); this.close(i, w, cx) })))
                    .on_mouse_down(MouseButton::Middle, cx.listener(move |this, _, w, cx| this.close(i, w, cx)))
                    .on_click(cx.listener(move |this, _, w, cx| this.go(i, w, cx)))
            }))
    }

    fn banners(&self, p: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        let tab = self.tab();
        match &tab.ask {
            Some(Ask::Close { window }) => {
                let window = *window;
                out.push(banner(Tone::Warning, format!("Save “{}” before closing?", tab.name()), p)
                    .child(button("discard", "Don't save", false, p).on_click(cx.listener(move |this, _, w, cx| this.drop_and_close(window, w, cx))))
                    .child(button("stay", "Cancel", false, p).on_click(cx.listener(|this, _, w, cx| {
                        let index = this.active;
                        this.tabs[index].ask = None;
                        this.to_editor(w, cx);
                    })))
                    .child(button("save-close", "Save", true, p).on_click(cx.listener(move |this, _, w, cx| this.save_and_close(window, w, cx)))).into_any_element());
            }
            Some(Ask::Changed { gone }) => {
                let gone = *gone;
                out.push(banner(Tone::Warning, if gone { "This file was moved or deleted by another program." } else { "Another program changed this file." }, p)
                    .when(!gone, |el| el.child(button("theirs", "Show the new one", false, p).on_click(cx.listener(|this, _, w, cx| {
                        let index = this.active;
                        this.take_theirs(index, w, cx);
                    }))))
                    .child(button("mine", if gone { "Save it again" } else { "Save mine" }, true, p).tooltip(tip(if gone { "Same place" } else { "Theirs goes to the trash" })).on_click(cx.listener(|this, _, _, cx| {
                        let index = this.active;
                        this.tabs[index].mine = true;
                        this.tabs[index].ask = None;
                        this.save(index, cx);
                    }))).into_any_element());
            }
            None => {}
        }
        if !self.left.is_empty() {
            let count = self.left.len();
            out.push(banner(Tone::Info, if count == 1 { format!("There is a text you had not saved: “{}”", beginning(&self.left[0].text)) } else { format!("There are {count} texts you had not saved.") }, p)
                .child(button("forget", "Delete", false, p).on_click(cx.listener(|this, _, _, cx| this.forget(cx))))
                .child(button("recover", "Bring back", true, p).on_click(cx.listener(|this, _, w, cx| this.recover_all(w, cx)))).into_any_element());
        }
        if let Some((tone, text)) = &self.note {
            out.push(banner(*tone, text.clone(), p).child(small("dismiss", "x", "Dismiss", p).on_click(cx.listener(|this, _, _, cx| { this.note = None; cx.notify() }))).into_any_element());
        }
        if let Some(line) = &self.line {
            out.push(div().flex().items_center().gap(px(8.)).child("Go to line").child(field(line, None, true, p).w(px(140.))).into_any_element());
        }
        out
    }

    /// What is on the page and not in the file, line by line.
    fn changes(&self, p: &Palette, cx: &Context<Self>) -> Div {
        const LINES: usize = 2000;
        let patch = &self.tab().rich;
        let rows = patch.lines().take(LINES).filter_map(|line| {
            let row = div().px(px(12.)).min_h(px(self.text * 1.55)).font_family(cx.theme().mono_font_family.clone());
            Some(match line.split_at_checked(1)? {
                ("@", rest) => {
                    let at = rest.split('+').nth(1)?.split([',', ' ']).next()?;
                    div().px(px(12.)).pt(px(14.)).pb(px(4.)).text_size(px(size::SMALL)).text_color(p.muted).child(format!("Line {at}"))
                }
                ("+", text) => row.bg(p.success.opacity(0.16)).child(format!("+ {text}")),
                ("-", text) => row.bg(p.danger.opacity(0.14)).child(format!("- {text}")),
                (" ", text) => row.text_color(p.muted).child(format!("  {text}")),
                _ => return None,
            })
        });
        div().flex_1().min_w_0().h_full().flex().flex_col()
            .child(div().flex().flex_none().items_center().gap(px(12.)).px(px(24.)).pt(px(12.))
                .child(div().flex_1().min_w_0().child(if patch.is_empty() { "Nothing has changed since the last save" } else { "Changed since the last save" }))
                .child(button("back", "Back to writing", false, p).on_click(cx.listener(|this, _, w, cx| this.act(Act::Write, w, cx)))))
            .child(div().id("changes").flex_1().min_h_0().overflow_y_scroll().px(px(12.)).pb(px(18.)).text_size(px(self.text)).children(rows)
                .when(patch.lines().nth(LINES).is_some(), |el| el.child(div().p(px(12.)).text_color(p.muted).child("There is more: only the beginning is shown"))))
    }

    fn reader(&self, p: &Palette) -> Stateful<Div> {
        let tab = self.tab();
        div().id("reader").flex_1().min_w_0().h_full().overflow_y_scroll().px(px(24.)).py(px(18.)).text_size(px(self.text)).line_height(relative(1.55)).child(
            div().max_w(px(820.)).child(if tab.rich.trim().is_empty() {
                div().text_color(p.muted).child("Nothing to read yet").into_any_element()
            } else {
                TextView::markdown("formatted", tab.rich.clone()).selectable(true).on_link_click(|url, _, _, cx| {
                    if (url.starts_with("https://") || url.starts_with("http://")) && let Ok(mut child) = program("varco").arg(url.as_ref()).spawn() {
                        cx.background_executor().spawn(async move { let _ = child.wait(); }).detach();
                    }
                }).into_any_element()
            }))
    }

    fn status(&self, p: &Palette, cx: &Context<Self>) -> Div {
        let tab = self.tab();
        let editor = tab.editor.read(cx);
        let at = editor.cursor_position();
        let marked = editor.selected_value();
        let count = if marked.is_empty() { if tab.words == 1 { "1 word".into() } else { format!("{} words", tab.words) } } else { format!("{} characters selected", marked.chars().count()) };
        let state = if tab.dirty { if self.quick { "Saving…" } else { "Not saved" } } else if self.quick { "Saved by itself" } else if tab.doc.is_some() { "Saved" } else { "New" };
        let place = if self.quick { String::new() } else { tab.path().and_then(|path| path.parent()).map(display_place).unwrap_or_default() };
        div().flex().flex_none().items_center().gap(px(16.)).h(px(30.)).px(px(18.)).border_t_1().border_color(p.line).text_size(px(size::SMALL)).text_color(p.muted)
            .child(div().flex_none().when(tab.dirty && !self.quick, |el| el.text_color(p.accent)).child(state))
            .child(div().flex_1().min_w_0().truncate().child(place))
            .child(div().flex_none().child(count))
            .child(div().id("line").flex_none().cursor_pointer().child(format!("Line {}, column {}", at.line + 1, at.character + 1)).tooltip(tip("Go to line  Ctrl+G"))
                .on_click(cx.listener(|this, _, w, cx| this.act(Act::Line, w, cx))))
    }
}

/// The first words, for a line that names a text without a name.
fn beginning(text: &str) -> String {
    let line = text.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or("empty");
    if line.chars().count() > 40 { format!("{}…", line.chars().take(40).collect::<String>().trim_end()) } else { line.to_owned() }
}

#[derive(Clone)]
enum Row {
    Act(Act),
    Open(std::path::PathBuf),
}

impl Render for Pad {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::system(w.appearance());
        theme::apply(&p, cx);
        let tab = self.tab();
        let title = if self.quick { crate::QUICK.to_owned() } else { format!("{}{} - Notepad", if tab.dirty { "• " } else { "" }, tab.name()) };
        let view = tab.view;
        let editor = (view == View::Write || view == View::Both).then(|| div().flex_1().min_w_0().h_full().pl(px(if self.numbers { 4. } else { 14. })).py(px(8.)).child(
            Editor::new(&tab.editor).appearance(false).bordered(false).h(relative(1.)).text_size(px(self.text))));
        if title != self.title {
            w.set_window_title(&title);
            self.title = title.clone();
        }
        let wide = titlebar::content_bounds(w).size.width >= px(640.);
        let (wash, close) = (p.wash, cx.listener(|this, _, w, cx| if this.leave(w, cx) { w.remove_window() }));
        let banners = self.banners(&p, cx);
        let menu = self.menu.as_ref().map(|(at, menu, _)| deferred(anchored().position(*at).snap_to_window_with_margin(px(8.)).child(menu.clone())).with_priority(2));
        div().id("pad").track_focus(&self.focus).capture_key_down(cx.listener(Self::key))
            .size_full().flex().flex_col().bg(p.page).text_color(p.text).font_family(varco_ui::assets::FONT).text_size(px(size::TEXT))
            .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(wash))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, w, cx| this.open_all(paths.paths().to_vec(), w, cx)))
            .when(titlebar::visible(w), |el| el.child(titlebar::bar_with_close(w, cx, &p, "notebook-pen", title, None, close)))
            .when(self.tabs.len() > 1, |el| el.child(self.tab_row(&p, cx)))
            .child(self.toolbar(wide, &p, cx))
            .when(!banners.is_empty(), |el| el.child(div().flex().flex_none().flex_col().gap(px(8.)).px(px(12.)).pt(px(10.)).children(banners)))
            .child(div().flex_1().min_h_0().flex().bg(p.card).children(editor)
                .when(view == View::Both, |el| el.child(div().flex_none().w(px(1.)).h_full().bg(p.line)))
                .when(view == View::Changes, |el| el.child(self.changes(&p, cx)))
                .when(matches!(view, View::Both | View::Read), |el| el.child(self.reader(&p))))
            .child(self.status(&p, cx))
            .children(menu)
            .children(titlebar::resize_handles(w))
    }
}

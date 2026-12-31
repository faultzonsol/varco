//! How the window looks.

use crate::{Act, Ask, Pad, Tab, View};
use gpui_kit::base::input::{Copy, Cut, Editor, InputContextMenuCapabilities, InputEditorStyle, NativeMenu, Paste, SelectAll};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::text::TextView;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::rc::Rc;
use varco_documents::Kind;
use varco_documents::choose::program;
use varco_documents::transfer::{display_name, display_place};
use varco_ui::controls::{Tone, banner, button, danger, dialog, field, foot_held, icon, opener, plain, reachable, small, tip, tool, tool_on};
use varco_ui::menu::{self, Row};
use varco_ui::theme::{self, Palette, size};
use varco_ui::titlebar;

/// How wide a text is that one reads. In a larger window it stands in the middle.
const COLUMN: f32 = 640.;
/// The line of the words, at the foot.
const FOOT: f32 = 30.;

type TextMenu = Rc<dyn Fn(NativeMenu, InputContextMenuCapabilities, Point<Pixels>, &mut Window, &mut App)>;

/// The right click on the text. The keys do the same.
pub fn text_menu() -> TextMenu {
    Rc::new(|_, can, at, w, cx| {
        let some = can.is_copyable();
        menu::show(vec![
            Some(menu::row("scissors", "Cut", "Ctrl+X", |w, cx| w.dispatch_action(Box::new(Cut), cx)).off(!some)),
            Some(menu::row("copy", "Copy", "Ctrl+C", |w, cx| w.dispatch_action(Box::new(Copy), cx)).off(!some)),
            Some(menu::row("clipboard-paste", "Paste", "Ctrl+V", |w, cx| w.dispatch_action(Box::new(Paste), cx))),
            None,
            Some(menu::row("check-check", "Select all", "Ctrl+A", |w, cx| w.dispatch_action(Box::new(SelectAll), cx))),
        ], at, w, cx);
    })
}

/// Words for people, and not code or a table, where every letter has its place.
fn prose(tab: &Tab) -> bool {
    tab.kind() == Some(Kind::Markdown) || tab.path().and_then(|path| path.extension()).is_some_and(|end| end.eq_ignore_ascii_case("txt") || end.eq_ignore_ascii_case("text"))
}

impl Pad {
    fn row(&self, glyph: &'static str, label: impl Into<SharedString>, key: &'static str, act: Act, cx: &Context<Self>) -> Row {
        let pad = cx.entity();
        menu::row(glyph, label, key, move |w, cx| pad.update(cx, |pad, cx| pad.act(act, w, cx)))
    }

    /// Everything that has no place in the bar.
    fn more(&self, cx: &Context<Self>) -> Vec<Option<Row>> {
        let row = |glyph, label: &'static str, key, act| Some(self.row(glyph, label, key, act, cx));
        let mut rows = vec![row("folder-open", "Open…", "Ctrl+O", Act::Open)];
        if !self.recent.is_empty() { rows.push(row("clock", "Recent files…", "", Act::Recent)) }
        if !self.quick { rows.push(row("save", "Save", "Ctrl+S", Act::Save)) }
        rows.extend([
            row("save", if self.quick { "Save a copy…" } else { "Save as…" }, "Ctrl+Shift+S", Act::SaveAs), None,
            row("undo-2", "Undo", "Ctrl+Z", Act::Undo), row("redo-2", "Redo", "Ctrl+Shift+Z", Act::Redo),
            row("pencil", "Find and replace", "Ctrl+H", Act::Replace), row("corner-down-left", "Go to a line", "Ctrl+G", Act::Line), None,
            Some(self.row("", "Wrap long lines", "", Act::Wrap, cx).checked(self.wrap)), Some(self.row("", "Line numbers", "", Act::Numbers, cx).checked(self.numbers)),
            row("zoom-in", "Bigger text", "Ctrl++", Act::Bigger), row("zoom-out", "Smaller text", "Ctrl+-", Act::Smaller),
        ]);
        if self.zoom != 0. { rows.push(row("", "Usual size", "Ctrl+0", Act::Usual)) }
        rows.push(None);
        if !self.quick { rows.push(row("history", "What changed since the last save", "Ctrl+Shift+D", Act::Changes)) }
        if self.tab().doc.is_some() { rows.extend([row("folder", "Show in Files", "", Act::Reveal), row("link", "Copy path", "", Act::CopyPath)]) }
        rows
    }

    /// In place of the menu that asked for them.
    pub fn recents(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let mut rows: Vec<_> = self.recent.iter().filter(|path| path.is_file()).map(|path| {
            let (pad, path) = (cx.entity(), path.clone());
            Some(menu::row("file-text", display_name(&path), "", move |w, cx| pad.update(cx, |pad, cx| pad.open_all(vec![path.clone()], w, cx))))
        }).collect();
        rows.extend([None, Some(self.row("folder-open", "Another file…", "Ctrl+O", Act::Open, cx))]);
        menu::under(self.dots.get(), rows, w, cx);
    }

    /// The words at the foot stand over the page while the text ends above them, and under it from there on.
    fn reaches_foot(&self, w: &Window, cx: &App) -> bool {
        if self.tab().view != View::Write { return self.page.max_offset().y > px(0.) }
        let foot = titlebar::content_bounds(w).bottom() - px(FOOT);
        let editor = self.tab().editor.read(cx);
        let end = editor.text().len();
        editor.scroll_offset().y < px(-1.) || editor.range_to_bounds(&(end..end)).is_none_or(|last| last.bottom() > foot)
    }

    /// The three ways of a text that can also be read as a page.
    fn ways(&self, cx: &Context<Self>) -> Vec<Option<Row>> {
        let now = self.tab().view;
        [("Write", "", Act::Write, View::Write), ("Both", "Ctrl+Shift+P", Act::Both, View::Both), ("Read", "Ctrl+P", Act::Read, View::Read)]
            .map(|(label, key, act, view)| Some(self.row("", label, key, act, cx).checked(now == view))).into()
    }

    /// The one bar: the names of what is open, or the words to find.
    fn bar(&self, p: &Palette, w: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let bar = titlebar::bar("bar", w, cx);
        let (more_open, ways_open, wide) = (menu::opened("more", w, cx), menu::opened("ways", w, cx), titlebar::content_bounds(w).size.width >= px(560.));
        let cx = &*cx;
        let act = |act: Act| cx.listener(move |this: &mut Pad, _: &ClickEvent, w: &mut Window, cx: &mut Context<Pad>| this.act(act, w, cx));
        let captions = titlebar::captions(w, p, cx.listener(|this, _, w, cx| if this.leave(w, cx) { w.remove_window() }));
        let (dots, seen) = (cx.entity(), self.dots.clone());
        let more = menu::opens(opener("more", "ellipsis", "More", more_open, p), move |_, cx| { let pad = dots.clone(); pad.update(cx, |pad, cx| pad.more(cx)) })
            .child(canvas(move |bounds, _, _| seen.set(bounds), |_, _, _, _| {}).absolute().inset_0());
        if let Some(find) = &self.find {
            let session = self.tab().editor.read(cx).search_session();
            let (at, count) = (session.matcher.current_match_index(), session.matcher.len());
            let words = find.words.read(cx).value();
            let label = if words.is_empty() { String::new() } else if count == 0 { "Nothing".into() } else { format!("{} of {count}", at + 1) };
            return bar.child(field(&find.words, Some("search"), find.words.focus_handle(cx).is_focused(w), p).flex_1().min_w_0()
                    .child(div().flex_none().pr(px(10.)).text_size(px(size::SMALL)).text_color(p.muted).child(label)))
                .child(tool("before", "chevron-up", "Before  Shift+Enter", count > 0, p).on_click(cx.listener(|this, _, _, cx| this.another_match(true, cx))))
                .child(tool("after", "chevron-down", "Next  Enter", count > 0, p).on_click(cx.listener(|this, _, _, cx| this.another_match(false, cx))))
                .child(tool_on("exact", "case-sensitive", "Capitals count", find.exact, p).on_click(cx.listener(|this, _, _, cx| {
                    if let Some(find) = &mut this.find { find.exact = !find.exact }
                    this.look_for(cx);
                })))
                .child(tool("end", "x", "Close  Esc", true, p).on_click(cx.listener(|this, _, w, cx| this.end_finding(w, cx))))
                .when(wide, |bar| bar.child(more)).children(captions);
        }
        let views = self.tab().kind().is_some_and(Kind::rendered);
        let pad = cx.entity();
        let many = self.tabs.len() > 1;
        bar.map(|bar| if many && wide { bar.child(self.names(p, w, cx)) } else if many { bar.child(self.pile(p, w, cx)) } else { bar.child(self.name(p, w)) })
            .when(wide || !many, |bar| bar.child(tool("new", "plus", "New  Ctrl+N", true, p).on_click(act(Act::New))))
            .child(div().flex_1())
            .when(views, |bar| bar.child(menu::opens(opener("ways", "book-open", "Write or read  Ctrl+P", ways_open, p), move |_, cx| { let pad = pad.clone(); pad.update(cx, |pad, cx| pad.ways(cx)) })))
            .child(tool("find", "search", "Find  Ctrl+F", true, p).on_click(act(Act::Find)))
            .child(more).children(captions)
    }

    fn where_it_is(&self, tab: &Tab) -> Option<String> {
        let path = tab.path().filter(|_| !self.quick)?;
        Some(format!("{}/{}", path.parent().map(display_place).unwrap_or_default().trim_end_matches('/'), tab.name()).replace("  ", " "))
    }

    /// One file alone is a title.
    fn name(&self, p: &Palette, w: &Window) -> Stateful<Div> {
        let tab = self.tab();
        div().id("name").flex().items_center().min_w_0()
            .child(titlebar::title(if self.quick { "Quick notes".into() } else { tab.name() }, w, p))
            .when(tab.dirty && !self.quick, |el| el.child(dot(p).mr(px(8.))))
            .when_some(self.where_it_is(tab), |el, place| el.tooltip(tip(place)))
    }

    /// Where the names do not fit in the bar: the one in sight, and the others under it.
    fn pile(&self, p: &Palette, w: &Window, cx: &Context<Self>) -> Stateful<Div> {
        let (tab, pad, hover) = (self.tab(), cx.entity(), p.hover);
        let name = reachable(div().id("names"), p).role(Role::Button).aria_label("Open files").flex().min_w_0().items_center().h(px(size::CONTROL)).pr(px(6.)).rounded(px(size::RADIUS))
            .hover(move |s| s.bg(hover)).child(titlebar::title(tab.name(), w, p)).when(tab.dirty, |el| el.child(dot(p).mr(px(6.)))).child(icon("chevron-down", 14., p.muted));
        menu::opens(name, move |_, cx| pad.update(cx, |pad, cx| {
            let mut rows: Vec<_> = pad.tabs.iter().enumerate().map(|(i, tab)| {
                let other = cx.entity();
                Some(menu::row("", tab.name(), if tab.dirty { "Not saved" } else { "" }, move |w, cx| other.update(cx, |pad, cx| pad.go(i, w, cx))).checked(i == pad.active))
            }).collect();
            rows.extend([None, Some(pad.row("plus", "New", "Ctrl+N", Act::New, cx)), Some(pad.row("x", "Close this one", "Ctrl+W", Act::Close, cx))]);
            rows
        }))
    }

    fn names(&self, p: &Palette, w: &Window, cx: &Context<Self>) -> Stateful<Div> {
        let names: Vec<String> = self.tabs.iter().map(Tab::name).collect();
        let active = w.is_window_active();
        div().id("tabs").flex().flex_shrink(1.).min_w_0().items_center().gap(px(2.)).ml(px(-2.)).overflow_x_scroll().track_scroll(&self.names)
            .children(self.tabs.iter().enumerate().map(|(i, tab)| {
                let on = i == self.active;
                let (hover, group) = (p.hover, SharedString::from(format!("tab-{}", tab.id)));
                // Two files with one name are told apart by their folder.
                let folder = tab.path().and_then(|path| path.parent()).filter(|_| names.iter().filter(|name| **name == names[i]).count() > 1).map(display_name);
                // Over the end of the name, where the dot is: nothing moves when the pointer comes.
                let close = div().absolute().right(px(3.)).rounded(px(size::RADIUS)).bg(p.page).invisible().group_hover(group.clone(), |el| el.visible())
                    .child(div().rounded(px(size::RADIUS)).bg(if on { p.selected } else { p.hover }).child(small(("close", tab.id), "x", "Close  Ctrl+W", p)
                        .on_click(cx.listener(move |this, _, w, cx| { cx.stop_propagation(); this.close(i, w, cx) }))));
                reachable(div().id(("tab", tab.id)), p).group(group).role(Role::Tab).aria_label(names[i].clone()).aria_selected(on)
                    .relative().flex().flex_none().items_center().gap(px(8.)).h(px(size::CONTROL)).max_w(px(190.)).px(px(12.)).rounded(px(size::RADIUS))
                    .when(on, |el| el.bg(p.selected).font_weight(FontWeight::MEDIUM)).when(!on || !active, |el| el.text_color(p.muted)).when(!on, |el| el.hover(move |s| s.bg(hover)))
                    .child(div().min_w_0().truncate().child(names[i].clone()))
                    .when_some(folder, |el, folder| el.child(div().flex_none().max_w(px(80.)).truncate().text_size(px(size::SMALL)).text_color(p.muted).child(folder)))
                    .when(tab.dirty, |el| el.pr(px(9.)).child(dot(p)))
                    .child(close)
                    .when_some(self.where_it_is(tab), |el, place| el.tooltip(tip(place)))
                    .on_mouse_down(MouseButton::Middle, cx.listener(move |this, _, w, cx| this.close(i, w, cx)))
                    .on_click(cx.listener(move |this, _, w, cx| this.go(i, w, cx)))
            }))
    }

    /// What there is to say about the file, a line for each.
    fn notices(&self, p: &Palette, cx: &Context<Self>) -> Vec<Div> {
        let mut out = Vec::new();
        if let Some(Ask::Changed { gone }) = self.tab().ask {
            out.push(banner(Tone::Warning, if gone { "This file was moved or deleted by another program." } else { "Another program changed this file." }, p)
                .when(!gone, |el| el.child(plain("theirs", "Show the new one", p).on_click(cx.listener(|this, _, w, cx| {
                    let index = this.active;
                    this.take_theirs(index, w, cx);
                }))))
                .child(plain("mine", if gone { "Save it again" } else { "Save mine" }, p).tooltip(tip(if gone { "Same place" } else { "Theirs goes to the trash" })).on_click(cx.listener(|this, _, _, cx| {
                    let index = this.active;
                    this.tabs[index].mine = true;
                    this.tabs[index].ask = None;
                    this.save(index, cx);
                }))));
        }
        if !self.left.is_empty() {
            let count = self.left.len();
            out.push(banner(Tone::Info, if count == 1 { format!("There is a text you had not saved: “{}”", beginning(&self.left[0].text)) } else { format!("There are {count} texts you had not saved.") }, p)
                .child(plain("forget", "Delete", p).on_click(cx.listener(|this, _, _, cx| this.forget(cx))))
                .child(plain("recover", "Bring back", p).on_click(cx.listener(|this, _, w, cx| this.recover_all(w, cx)))));
        }
        if let Some((tone, text)) = &self.note {
            out.push(banner(*tone, text.clone(), p).child(small("dismiss", "x", "Dismiss", p).on_click(cx.listener(|this, _, _, cx| { this.note = None; cx.notify() }))));
        }
        out
    }

    fn instead(&self, p: &Palette, w: &Window, cx: &Context<Self>) -> Option<Div> {
        let find = self.find.as_ref().filter(|find| find.replace)?;
        Some(div().flex().flex_none().items_center().gap(px(2.)).h(px(40.)).px(px(size::GAP)).pb(px(8.))
            .child(field(&find.with, Some("pencil"), find.with.focus_handle(cx).is_focused(w), p).flex_1().min_w_0())
            .child(plain("replace", "Replace", p).on_click(cx.listener(|this, _, w, cx| this.put_instead(false, w, cx))))
            .child(plain("replace-all", "Replace all", p).on_click(cx.listener(|this, _, w, cx| this.put_instead(true, w, cx)))))
    }

    /// The text itself. Its margins are part of it: there too a click finds the nearest line, and the wheel turns.
    fn paper(&self, room: f32, both: bool, p: &Palette, w: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let tab = self.tab();
        let reading = prose(tab) && !both;
        let side = if reading { ((room - COLUMN) / 2.).max(24.) } else { 24. };
        // The toolkit leaves 6 before a line and 10 after it, and the numbers stand in the margin.
        let numbers = if self.numbers { 44. } else { 6. };
        let style = InputEditorStyle {
            foreground: p.text, muted_foreground: p.muted, background: p.page, border: p.line, selection: cx.theme().selection, caret: p.accent,
            highlight_styles: cx.theme().highlight_theme.clone(),
            ..Default::default()
        };
        tab.editor.update(cx, |editor, _| {
            editor.set_editor_style(style);
            editor.set_editor_paddings(Edges { top: px(if both { 10. } else { 14. }), right: px(side - 10.), bottom: px(8.), left: px((side - numbers).max(4.)) });
        });
        let (letter, line) = if reading { (14. + self.zoom, 23. / 14.) } else { (13. + self.zoom, if both { 21. / 13. } else { 20. / 13. }) };
        let value = w.is_a11y_active().then(|| tab.editor.read(cx).value());
        div().id("paper").role(Role::MultilineTextInput).aria_label(tab.name()).when_some(value, |el, value| el.aria_value(value))
            .flex_1().min_w_0().min_h_0().flex().font_family(if reading { varco_ui::assets::FONT } else { varco_ui::assets::MONO })
            .text_size(px(letter)).line_height(px((letter * line).round())).child(Editor::new(&tab.editor))
    }

    /// What is on the page and not in the file, line by line.
    fn changes(&self, p: &Palette, cx: &Context<Self>) -> Div {
        const LINES: usize = 2000;
        let patch = &self.tab().rich;
        let rows = patch.lines().take(LINES).filter_map(|line| {
            let row = div().px(px(12.)).min_h(px(20. + self.zoom * 1.5)).font_family(cx.theme().mono_font_family.clone());
            Some(match line.split_at_checked(1)? {
                ("@", rest) => {
                    let at = rest.split('+').nth(1)?.split([',', ' ']).next()?;
                    div().px(px(12.)).pt(px(12.)).pb(px(4.)).font_family(varco_ui::assets::FONT).text_size(px(size::SMALL)).text_color(p.muted).child(format!("Line {at}"))
                }
                ("+", text) => row.bg(p.success.opacity(0.16)).child(format!("+ {text}")),
                ("-", text) => row.bg(p.danger.opacity(0.14)).child(format!("- {text}")),
                (" ", text) => row.text_color(p.muted).child(format!("  {text}")),
                _ => return None,
            })
        });
        div().flex_1().min_w_0().min_h_0().flex().flex_col()
            .child(div().flex_none().px(px(size::GAP)).child(banner(Tone::Info, if patch.is_empty() { "Nothing has changed since the last save" } else { "Changed since the last save" }, p)
                .child(plain("back", "Back to writing", p).tooltip(tip("Back to writing  Esc")).on_click(cx.listener(|this, _, w, cx| this.act(Act::Write, w, cx))))))
            .child(div().id("changes").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.page).px(px(12.)).pt(px(4.)).pb(px(40.)).text_size(px(13. + self.zoom)).line_height(px(20. + self.zoom * 1.5)).children(rows)
                .when(patch.lines().nth(LINES).is_some(), |el| el.child(div().p(px(12.)).text_color(p.muted).child("There is more: only the beginning is shown"))))
    }

    fn reader(&self, both: bool, p: &Palette, cx: &Context<Self>) -> Stateful<Div> {
        let tab = self.tab();
        let letter = 14. + self.zoom;
        let table = matches!(tab.kind(), Some(Kind::Table(_)));
        div().id("reader").flex_1().min_w_0().min_h_0().overflow_y_scroll().track_scroll(&self.page).flex().flex_col().items_center()
            .px(px(if both { 28. } else { 24. })).pt(px(12.)).pb(px(48.)).text_size(px(letter)).line_height(px((letter * 22. / 14.).round())).child(
                div().w_full().when(!table, |el| el.max_w(px(COLUMN))).child(if tab.rich.trim().is_empty() {
                    div().text_color(p.muted).child("Nothing to read yet").into_any_element()
                } else {
                    TextView::markdown("formatted", tab.rich.clone()).style(theme::reading(letter, p, cx)).selectable(true).on_link_click(|url, _, _, cx| {
                        if (url.starts_with("https://") || url.starts_with("http://")) && let Ok(mut child) = program("varco").arg(url.as_ref()).spawn() {
                            cx.background_executor().spawn(async move { let _ = child.wait(); }).detach();
                        }
                    }).into_any_element()
                }))
    }

    /// Where one is and how much there is, in the corner of the page. Pressed, it takes the number of a line.
    fn words(&self, p: &Palette, cx: &Context<Self>) -> Div {
        let corner = div().absolute().right(px(12.)).bottom(px(8.));
        if let Some(line) = &self.line { return corner.child(div().rounded(px(size::RADIUS)).bg(p.page).child(field(line, None, true, p).w(px(140.)))) }
        let tab = self.tab();
        let editor = tab.editor.read(cx);
        let at = editor.cursor_position();
        let marked = editor.selected_value();
        let count = if marked.is_empty() { if tab.words == 1 { "1 word".into() } else { format!("{} words", tab.words) } } else { format!("{} characters selected", marked.chars().count()) };
        let place = matches!(tab.view, View::Write | View::Both).then(|| format!("Ln {}, Col {}", at.line + 1, at.character + 1));
        let kept = self.quick.then(|| if tab.dirty { "Saving…" } else { "Saved by itself" }.to_owned());
        let text = kept.into_iter().chain(place).chain([count]).collect::<Vec<_>>().join("  ·  ");
        let hover = p.text;
        corner.child(reachable(div().id("line"), p).role(Role::Button).aria_label("Go to a line").px(px(4.)).py(px(2.)).rounded(px(4.)).bg(p.page).cursor_pointer()
            .text_size(px(size::SMALL)).line_height(px(16.)).text_color(p.muted).hover(move |s| s.text_color(hover)).child(text)
            .tooltip(tip("Go to a line  Ctrl+G")).on_click(cx.listener(|this, _, w, cx| this.act(Act::Line, w, cx))))
    }

    fn question(&self, p: &Palette, cx: &Context<Self>) -> Option<Div> {
        let Some(Ask::Close { window }) = self.tab().ask else { return None };
        Some(dialog(format!("Save “{}”?", self.tab().name()), "If you don't, what you wrote since the last time it was saved is lost.", None, [
            button("stay", "Cancel", false, p).on_click(cx.listener(|this, _, w, cx| this.stay(w, cx))),
            danger("discard", "Don't save", p).on_click(cx.listener(move |this, _, w, cx| this.drop_and_close(window, w, cx))),
            button("save-close", "Save", true, p).on_click(cx.listener(move |this, _, w, cx| this.save_and_close(window, w, cx))),
        ], p))
    }
}

/// Not saved yet.
fn dot(p: &Palette) -> Div {
    div().flex_none().size(px(6.)).rounded_full().bg(p.muted)
}

/// The first words, for a line that names a text without a name.
fn beginning(text: &str) -> String {
    let line = text.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or("empty");
    if line.chars().count() > 40 { format!("{}…", line.chars().take(40).collect::<String>().trim_end()) } else { line.to_owned() }
}

impl Render for Pad {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::system(w.appearance());
        theme::apply(&p, cx);
        let tab = self.tab();
        let title = if self.quick { crate::QUICK.to_owned() } else { format!("{}{} - Notepad", if tab.dirty { "• " } else { "" }, tab.name()) };
        if title != self.title {
            w.set_window_title(&title);
            self.title = title;
        }
        let view = self.tab().view;
        let room = f32::from(titlebar::content_bounds(w).size.width);
        let (both, beside) = (view == View::Both, room >= 560.);
        // What is under the words is known once it is laid out.
        cx.on_next_frame(w, |this, w, cx| {
            let long = this.reaches_foot(w, cx);
            if long != this.long { this.long = long; cx.notify() }
        });
        let low = px(if self.long { FOOT } else { 0. });
        let paper = matches!(view, View::Write | View::Both).then(|| self.paper(room, both, &p, w, cx).when(!both, |el| el.mb(low)));
        let scrolled = match view {
            View::Write | View::Both => self.tab().editor.read(cx).scroll_offset().y < px(-1.),
            _ => titlebar::scrolled(&self.page),
        };
        let notices = self.notices(&p, cx);
        let wash = p.selected;
        let foot = self.foot.as_ref().map(|foot| foot_held(foot.text.clone(), [], &p, cx.listener(|this, over: &bool, _, _| if let Some(foot) = &mut this.foot { foot.held = *over })));
        let line = scrolled && notices.is_empty() && view != View::Changes;
        let bar = self.bar(&p, w, cx).when(line, |bar| bar.border_color(p.line));
        div().id("pad").track_focus(&self.focus).capture_key_down(cx.listener(Self::key))
            .relative().size_full().flex().flex_col().bg(p.page).text_color(p.text).font_family(varco_ui::assets::FONT).text_size(px(size::TEXT))
            .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(wash))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, w, cx| this.open_all(paths.paths().to_vec(), w, cx)))
            .child(bar).children(self.instead(&p, w, cx))
            .when(!notices.is_empty(), |el| el.child(div().flex().flex_none().flex_col().gap(px(4.)).px(px(size::GAP)).pb(px(4.)).children(notices)))
            .child(div().relative().flex_1().min_h_0().flex().when(!beside, |el| el.flex_col()).children(paper)
                .when(both, |el| el.child(div().flex_none().bg(p.line).map(|el| if beside { el.w(px(1.)).h_full() } else { el.h(px(1.)).w_full() })))
                .when(view == View::Changes, |el| el.child(self.changes(&p, cx).mb(low)))
                .when(matches!(view, View::Both | View::Read), |el| el.child(self.reader(both, &p, cx).mb(low)))
                .child(self.words(&p, cx)).children(foot))
            .children(self.question(&p, cx))
            .children(titlebar::frame(w, cx, &p))
    }
}

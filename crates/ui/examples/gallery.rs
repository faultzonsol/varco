//! Every shared control in one window, to look at after a change:
//! `VARCO_APPEARANCE=dark cargo run -p varco-ui --example gallery -- lists`. An argument begins at
//! `lists`, `looks`, `menu` or `dialog`.

use gpui_kit::component::input::InputState;
use gpui_kit::*;
use varco_ui::assets::{FONT, MONO};
use varco_ui::controls::*;
use varco_ui::theme::{self, Palette, size};
use varco_ui::{menu, titlebar};

const PAGES: [(&str, &str); 3] = [("palette", "Controls"), ("list", "Lists and messages"), ("type", "Type, colours, icons")];
const APPS: [&str; 10] = ["varco", "varco-files", "varco-mail", "varco-chat", "varco-notepad", "varco-viewer", "varco-monitor", "varco-terminal", "varco-settings", "other"];

struct Gallery {
    text: Entity<InputState>,
    name: Entity<InputState>,
    page: usize,
    view: usize,
    look: usize,
    volume: f32,
    on: bool,
    tick: bool,
    preview: bool,
    line: usize,
    ask: bool,
    place: Point<Pixels>,
    menu: bool,
}

type Flip = fn(&mut Gallery);

impl Gallery {
    fn act(&self, cx: &Context<Self>, act: Flip) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        cx.listener(move |this, _, _, cx| {
            act(this);
            cx.notify();
        })
    }

    fn more() -> Vec<Option<menu::Row>> {
        vec![
            Some(menu::row("external-link", "Open", "Enter", |_, _| {})),
            Some(menu::row("pencil", "Rename", "F2", |_, _| {})),
            Some(menu::row("clipboard-paste", "Paste", "Ctrl+V", |_, _| {}).off(true)),
            None,
            Some(menu::row("", "Sort by name", "", |_, _| {}).checked(true)),
            Some(menu::row("", "Sort by date", "", |_, _| {}).checked(false)),
            None,
            Some(menu::row("trash", "Delete for good", "Shift+Delete", |_, _| {}).danger()),
        ]
    }

    fn controls(&self, p: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let this = cx.entity();
        let line = || div().flex().flex_none().items_center().gap(px(size::GAP));
        let look = choice("look", "Colours", &["Light", "Dark", "Automatic"], self.look, p, {
            let this = this.clone();
            move |i, _, cx| this.update(cx, |this, cx| { this.look = i; cx.notify(); })
        });
        let volume = slider("volume", "Volume", self.volume, p, move |v, _, cx| this.update(cx, |this, cx| { this.volume = v; cx.notify(); }));
        vec![
            heading("Buttons", p).into_any_element(),
            line().child(button("save", "Save", true, p)).child(button("cancel", "Cancel", false, p).on_click(self.act(cx, |this| this.ask = true)))
                .child(plain("reply", "Reply", p)).child(danger("end", "End…", p)).into_any_element(),
            line().child(tool("back", "arrow-left", "Back  Alt+Left", true, p)).child(tool("next", "arrow-right", "Forward  Alt+Right", false, p))
                .child(tool_on("eye", "eye", "Preview", self.preview, p).on_click(self.act(cx, |this| this.preview = !this.preview)))
                .child(small("x", "x", "Close  Ctrl+W", p)).child(checkbox("tick", "Include the message", self.tick, p).on_click(self.act(cx, |this| this.tick = !this.tick)))
                .child(count(3, p)).child(key("Ctrl+K", p)).child(spinner("busy", 16.0, p.muted)).into_any_element(),
            heading("Fields", p).pt(px(8.0)).into_any_element(),
            line().child(field(&self.text, Some("search"), false, p).flex_1()).child(field(&self.name, None, true, p).flex_1()).into_any_element(),
            heading("Settings", p).pt(px(8.0)).into_any_element(),
            group([
                setting("", "Colours", "Of every window and of the panel", look, p),
                setting("", "Volume", "", div().flex().w(px(220.0)).child(volume), p),
                setting("", "Sounds", "A short one when a message arrives", switch("sounds", "Sounds", self.on, p).on_click(self.act(cx, |this| this.on = !this.on)), p),
            ], p).into_any_element(),
        ]
    }

    fn lists(&self, p: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let files = [("folder-filled", "Garden", "Today, 14:02"), ("file-text", "Reading list.txt", "Today, 09:12"), ("table", "Budget 2027.csv", "Today, 08:55"), ("image", "Harbour.jpg", "28 Dec")];
        let rows = files.into_iter().enumerate().map(|(i, (glyph, name, when))| {
            row(("file", i), self.line == i, p).child(icon(glyph, 16.0, if i == 0 { p.folder } else { p.muted })).child(div().flex_1().child(name))
                .child(div().text_color(p.muted).child(when)).on_click(cx.listener(move |this, _, _, cx| { this.line = i; cx.notify(); }))
        });
        vec![
            div().flex().flex_col().children(rows).into_any_element(),
            banner(Tone::Warning, "Another program changed this file.", p).child(plain("theirs", "Show the new one", p)).child(plain("mine", "Save mine", p)).into_any_element(),
            banner(Tone::Info, "This is the text you had not saved.", p).child(small("seen", "x", "Close", p)).into_any_element(),
            div().flex_1().min_h_0().pb(px(50.0)).child(empty("mail-open", "No message open", "Choose one from the list, or press ? for the shortcuts.", p)).into_any_element(),
        ]
    }

    fn looks(&self, p: &Palette) -> Vec<AnyElement> {
        let colours = [("page", p.page), ("side", p.side), ("over", p.over), ("text", p.text), ("muted", p.muted), ("faint", p.faint), ("selected", p.selected), ("field", p.field),
            ("accent", p.accent), ("fill", p.fill), ("danger", p.danger), ("warning", p.warning), ("success", p.success), ("folder", p.folder), ("found", p.found)];
        let say = |size: f32, weight, text: &'static str| div().text_size(px(size)).font_weight(weight).child(text);
        vec![
            say(size::PAGE, FontWeight::SEMIBOLD, "The title of a page, 20").into_any_element(),
            say(size::TITLE, FontWeight::SEMIBOLD, "The title of a dialog, 15").into_any_element(),
            say(size::TEXT, FontWeight::NORMAL, "Text, 13").into_any_element(),
            say(size::SMALL, FontWeight::NORMAL, "A note, 12").text_color(p.muted).into_any_element(),
            say(size::TEXT, FontWeight::NORMAL, "fn main() { println!(\"code, 13\"); }").font_family(MONO).into_any_element(),
            div().flex().flex_wrap().gap(px(10.0)).pt(px(8.0)).children(colours.map(|(name, colour)| {
                div().flex().flex_col().gap(px(4.0)).text_size(px(size::SMALL)).text_color(p.muted)
                    .child(div().w(px(72.0)).h(px(36.0)).rounded(px(size::RADIUS)).border_1().border_color(p.line).bg(colour)).child(name)
            })).into_any_element(),
            div().flex().gap(px(12.0)).pt(px(8.0)).children(APPS.map(|app| app_icon(app, 44.0))).into_any_element(),
            div().flex().gap(px(16.0)).children(APPS.map(|app| app_icon(app, 24.0))).into_any_element(),
        ]
    }
}

impl Render for Gallery {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::system(window.appearance());
        theme::apply(&p, cx);
        if std::mem::take(&mut self.menu) {
            let at = self.place;
            window.defer(cx, move |window, cx| menu::show(Self::more(), at, window, cx));
        }
        let this = cx.entity();
        let pages = PAGES.iter().enumerate().map(|(i, (glyph, name))| {
            side_row(("page", i), glyph, *name, self.page == i, &p).on_click(cx.listener(move |this, _, _, cx| { this.page = i; cx.notify(); }))
        }).collect::<Vec<_>>();
        let view = tabs("view", &[("", "Programs"), ("", "Processes")], self.view, &p, move |i, _, cx| this.update(cx, |this, cx| { this.view = i; cx.notify(); }));
        let bar = titlebar::bar("bar", window, cx)
            .child(titlebar::title(PAGES[self.page].1, window, &p)).child(div().flex_1()).child(view)
            .child(tool("find", "search", "Find  Ctrl+F", true, &p))
            .child(menu::opens(opener("more", "ellipsis", "More", menu::opened("more", window, cx), &p), |_, _| Self::more()))
            .children(titlebar::captions(window, &p, |_, window, _| window.remove_window()));
        let body = match self.page { 0 => self.controls(&p, cx), 1 => self.lists(&p, cx), _ => self.looks(&p) };
        let main = div().flex_1().min_w_0().flex().flex_col().child(bar)
            .child(div().id("body").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().gap(px(10.0)).px(px(16.0)).py(px(8.0)).children(body))
            .on_mouse_down(MouseButton::Right, |event, window, cx| menu::show(Self::more(), event.position, window, cx));
        let question = self.ask.then(|| dialog("Close without sending?", "What you wrote to June is kept only while Chat is open.", None, [
            button("stay", "Cancel", false, &p).on_click(self.act(cx, |this| this.ask = false)),
            button("leave", "Close", true, &p).on_click(self.act(cx, |this| this.ask = false)),
        ], &p));
        let foot = (self.page == 1).then(|| foot("Moved to the trash", [foot_action("undo", "Undo", &p)], &p));
        div().relative().size_full().flex().font_family(FONT).text_size(px(size::TEXT)).bg(p.page).text_color(p.text)
            .child(side(&p).children(pages)).child(main).children(foot).children(question)
            .children(titlebar::frame(window, cx, &p))
    }
}

fn main() {
    let first = std::env::args().nth(1).unwrap_or_default();
    varco_ui::run(move |cx| {
        let bounds = Bounds::centered(None, size(px(860.0), px(560.0)), cx);
        let options = WindowOptions { app_id: Some("varco-gallery".into()), window_bounds: Some(WindowBounds::Windowed(bounds)), ..titlebar::options("Controls") };
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        open_window(options, cx, |window, cx| {
            let text = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
            let name = cx.new(|cx| InputState::new(window, cx).default_value("Ridge map.pdf"));
            let page = match first.as_str() { "menu" | "lists" => 1, "looks" => 2, _ => 0 };
            cx.new(|_| Gallery {
                text, name, page, view: 0, look: 2, volume: 0.6, on: true, tick: true, preview: true, line: 1,
                ask: first == "dialog", place: point(px(330.0), px(90.0)), menu: first == "menu",
            })
        }).expect("open the gallery");
    });
}

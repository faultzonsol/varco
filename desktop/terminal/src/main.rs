//! Varco Terminal. Alacritty owns PTY/VT semantics, GPUI owns input and drawing.
mod display;
mod input;
mod session;

use alacritty_terminal::event::Event;
use alacritty_terminal::grid::{Dimensions as _, Scroll};
use alacritty_terminal::index::{Boundary, Column, Direction, Point as GridPoint, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::term::search::RegexSearch;
use alacritty_terminal::vte::ansi::Rgb;
use display::{Frame, Link, Scheme};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use session::{GridSize, Session, Start};
use varco_ui::controls::{button, danger, field, icon, menu_row, panel, rule, small};
use varco_ui::theme::{self, Palette};
use varco_ui::titlebar;

const TITLE: &str = "Terminal";
const FONT_SIZE: u16 = 15;
const TABS: f32 = 36.;

struct Tab {
    id: u64,
    shell: Session,
    title: Option<String>,
    scroll_remainder: f32,
    /// Something rang while another tab was open.
    rang: bool,
    /// A command asked for by name ended: what it wrote stays until the person is done with it.
    ended: bool,
    stays: bool,
}

impl Tab {
    /// What the program says it is, without the user and host every prompt starts with.
    fn label(&self) -> SharedString {
        if let Some(title) = self.title.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
            let short = title.split_once(": ").filter(|(who, _)| who.contains('@') && !who.contains(' ')).map_or(title, |(_, rest)| rest);
            return short.to_owned().into();
        }
        if let Some(program) = self.shell.running() {
            return program.into();
        }
        let folder = self.shell.folder();
        if folder.is_some() && folder == std::env::home_dir() {
            return "Home".into();
        }
        folder.and_then(|f| Some(f.file_name()?.to_string_lossy().into_owned())).unwrap_or_else(|| TITLE.into()).into()
    }
}

struct Find {
    input: Entity<InputState>,
    missing: bool,
}

/// What waits for a yes.
enum Ask {
    CloseTab(u64, String),
    CloseWindow(usize),
    Paste(String),
}

struct Terminal {
    tabs: Vec<Tab>,
    active: usize,
    next: u64,
    focus: FocusHandle,
    font_size: u16,
    grid: GridSize,
    text: Bounds<Pixels>,
    menu: Option<(Point<Pixels>, Option<Link>)>,
    find: Option<Find>,
    ask: Option<Ask>,
    link: Option<Link>,
    /// The cell and button last told to the program.
    told: Option<(usize, usize, u8)>,
    failure: Option<String>,
}

fn size_file() -> Option<std::path::PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| Some(std::env::home_dir()?.join(".config")))
        .map(|dir| dir.join("varco/terminal-text-size"))
}

fn saved_size() -> u16 {
    size_file().and_then(|f| std::fs::read_to_string(f).ok()?.trim().parse().ok()).filter(|s| (10..=30).contains(s)).unwrap_or(FONT_SIZE)
}

impl Terminal {
    fn new(shell: Session, events: async_channel::Receiver<Event>, font_size: u16, stays: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        cx.observe_window_appearance(window, |_, _, cx| cx.notify()).detach();
        cx.observe_window_activation(window, |this, window, cx| {
            this.tell_focus(window.is_window_active());
            cx.notify();
        }).detach();
        let grid = shell.size;
        let mut this = Self {
            tabs: Vec::new(), active: 0, next: 0, focus, font_size, grid, text: Bounds::default(),
            menu: None, find: None, ask: None, link: None, told: None, failure: None,
        };
        this.add(shell, events, stays, window, cx);
        // The compositor's own way to close, from the panel or the keyboard.
        let view = cx.entity();
        window.on_window_should_close(cx, move |_, cx| view.update(cx, |this, cx| this.may_close(cx)));
        this
    }

    fn add(&mut self, shell: Session, events: async_channel::Receiver<Event>, stays: bool, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.next;
        self.next += 1;
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(event) = events.recv().await {
                if this.update_in(cx, |this, window, cx| this.handle(id, event, window, cx)).is_err() {
                    break;
                }
            }
        }).detach();
        let at = if self.tabs.is_empty() { 0 } else { self.active + 1 };
        self.tabs.insert(at, Tab { id, shell, title: None, scroll_remainder: 0., rang: false, ended: false, stays });
        self.show(at, window, cx);
    }

    fn tab(&self) -> &Tab {
        &self.tabs[self.active]
    }

    fn shell(&self) -> &Session {
        &self.tabs[self.active].shell
    }

    fn show(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.active = index;
        self.tabs[index].rang = false;
        self.menu = None;
        self.link = None;
        self.told = None;
        self.find = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn turn(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.tabs.len();
        self.show((self.active + if forward { 1 } else { count - 1 }) % count, window, cx);
    }

    /// In the folder of the tab it was asked from.
    fn open_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match Session::open(self.grid, &Start { folder: self.shell().folder(), command: Vec::new() }) {
            Ok((shell, events)) => self.add(shell, events, false, window, cx),
            Err(e) => self.failure = Some(format!("A new tab could not start: {e}")),
        }
        cx.notify();
    }

    fn open_window(&mut self, cx: &mut Context<Self>) {
        let mut command = std::process::Command::new(std::env::current_exe().unwrap_or_else(|_| "varco-terminal".into()));
        if let Some(folder) = self.shell().folder() {
            command.arg("--directory").arg(folder);
        }
        match command.spawn() {
            // Waited for apart, so that it does not stay as a dead process.
            Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
            Err(e) => self.failure = Some(format!("A new window could not open: {e}")),
        }
        cx.notify();
    }

    fn ask_close(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let tab = &self.tabs[index];
        match tab.shell.running().filter(|_| !tab.ended) {
            Some(program) => self.ask = Some(Ask::CloseTab(tab.id, program)),
            None => self.close(tab.id, window, cx),
        }
        cx.notify();
    }

    fn close(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.tabs.iter().position(|t| t.id == id) else { return };
        if self.tabs.len() == 1 {
            window.remove_window();
            return;
        }
        self.tabs.remove(index);
        let active = if index < self.active { self.active - 1 } else { self.active.min(self.tabs.len() - 1) };
        self.show(active, window, cx);
    }

    fn may_close(&mut self, cx: &mut Context<Self>) -> bool {
        let running = self.tabs.iter().filter(|t| !t.ended && t.shell.running().is_some()).count();
        if running > 0 {
            self.ask = Some(Ask::CloseWindow(running));
            cx.notify();
        }
        running == 0
    }

    fn handle(&mut self, id: u64, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.tabs.iter().position(|t| t.id == id) else { return };
        let dark = Palette::system(window.appearance()).dark;
        let tab = &mut self.tabs[index];
        match event {
            Event::Exit if tab.stays => tab.ended = true,
            Event::Exit => return self.close(id, window, cx),
            Event::Title(title) => tab.title = Some(title.chars().filter(|c| !c.is_control()).take(200).collect()),
            Event::ResetTitle => tab.title = None,
            Event::Bell => tab.rang = index != self.active,
            Event::PtyWrite(text) => tab.shell.write(text.into_bytes()),
            Event::TextAreaSizeRequest(reply) => tab.shell.write(reply(tab.shell.size.window_size()).into_bytes()),
            Event::ColorRequest(color, reply) => {
                let rgb = display::indexed(color, tab.shell.term.lock().colors(), scheme(dark));
                let [_, r, g, b] = rgb.to_be_bytes();
                tab.shell.write(reply(Rgb { r, g, b }).into_bytes());
            }
            _ => {}
        }
        cx.notify();
    }

    fn mode(&self) -> TermMode {
        *self.shell().term.lock().mode()
    }

    fn tell_focus(&self, focused: bool) {
        if self.mode().contains(TermMode::FOCUS_IN_OUT) {
            self.shell().write(if focused { b"\x1b[I".to_vec() } else { b"\x1b[O".to_vec() });
        }
    }

    fn selected(&self) -> Option<String> {
        self.shell().term.lock().selection_to_string().filter(|s| !s.is_empty())
    }

    fn copy(&self, cx: &mut App) {
        if let Some(text) = self.selected() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.paste_text(text, cx);
        }
    }

    /// A shell that does not know about pastes runs each line as it comes: that is asked about first.
    fn paste_text(&mut self, text: String, cx: &mut Context<Self>) {
        let mode = self.mode();
        if !mode.contains(TermMode::BRACKETED_PASTE) && text.trim_end().contains('\n') {
            self.ask = Some(Ask::Paste(text));
        } else {
            self.shell().input(input::paste(&text, mode));
        }
        cx.notify();
    }

    fn select_all(&mut self, cx: &mut Context<Self>) {
        let mut term = self.shell().term.lock();
        let mut selection = Selection::new(SelectionType::Simple, GridPoint::new(term.topmost_line(), Column(0)), Side::Left);
        selection.update(GridPoint::new(term.bottommost_line(), term.last_column()), Side::Right);
        term.selection = Some(selection);
        drop(term);
        cx.notify();
    }

    fn clear(&mut self, cx: &mut Context<Self>) {
        {
            let mut term = self.shell().term.lock();
            term.selection = None;
            term.grid_mut().clear_history();
            term.scroll_display(Scroll::Bottom);
        }
        // The program draws its own line again.
        self.shell().write(vec![12]);
        cx.notify();
    }

    fn zoom(&mut self, size: u16, cx: &mut Context<Self>) {
        self.font_size = size.clamp(10, 30);
        if let Some(file) = size_file() {
            let _ = file.parent().map(std::fs::create_dir_all);
            let _ = std::fs::write(file, self.font_size.to_string());
        }
        cx.notify();
    }

    fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let words = self.selected().filter(|t| !t.contains('\n') && t.len() < 200).unwrap_or_default();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Find").default_value(words.clone()));
        cx.subscribe(&input, |this, _, event: &InputEvent, cx| match event {
            InputEvent::Change => this.look(None, cx),
            InputEvent::PressEnter { shift, .. } => this.look(Some(*shift), cx),
            _ => {}
        }).detach();
        input.update(cx, |input, cx| input.focus(window, cx));
        self.find = Some(Find { input, missing: false });
        self.menu = None;
        if !words.is_empty() {
            self.look(None, cx);
        }
        cx.notify();
    }

    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// From the newest line up. `down`: to the next place, below or above; None: a new search.
    fn look(&mut self, down: Option<bool>, cx: &mut Context<Self>) {
        let Some(find) = &mut self.find else { return };
        let words = find.input.read(cx).value().to_string();
        let mut term = self.tabs[self.active].shell.term.lock();
        let direction = if down == Some(true) { Direction::Right } else { Direction::Left };
        let place = term.selection.as_ref().and_then(|s| s.to_range(&*term)).filter(|_| down.is_some());
        let (first, last) = (GridPoint::new(term.topmost_line(), Column(0)), GridPoint::new(term.bottommost_line(), term.last_column()));
        let origin = match (place, direction) {
            (Some(range), Direction::Left) if range.start > first => range.start.sub(&*term, Boundary::Grid, 1),
            (Some(range), Direction::Right) if range.end < last => range.end.add(&*term, Boundary::Grid, 1),
            (_, Direction::Right) => first,
            _ => last,
        };
        let side = if direction == Direction::Left { Side::Right } else { Side::Left };
        let plain: String = words.chars().flat_map(|c| {
            let special = c.is_ascii_punctuation().then_some('\\');
            special.into_iter().chain([c])
        }).collect();
        let found = (!words.is_empty()).then(|| RegexSearch::new(&plain).ok()).flatten().and_then(|mut search| term.search_next(&mut search, origin, direction, side, None));
        find.missing = found.is_none() && !words.is_empty();
        term.selection = found.map(|range| {
            let mut selection = Selection::new(SelectionType::Simple, *range.start(), Side::Left);
            selection.update(*range.end(), Side::Right);
            term.scroll_to_point(*range.start());
            selection
        });
        drop(term);
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if varco_ui::menu::is_open(window, cx) { return }
        let key = &event.keystroke;
        let m = key.modifiers;
        let name = key.key.to_lowercase();
        let mut done = true;
        if self.ask.is_some() || self.menu.is_some() {
            match name.as_str() {
                "escape" => (self.ask, self.menu) = (None, None),
                "enter" if self.ask.is_some() => self.answer(window, cx),
                _ => {}
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if m.control && m.shift && !m.alt {
            match name.as_str() {
                "c" => self.copy(cx),
                "v" => self.paste(cx),
                "t" => self.open_tab(window, cx),
                "n" => self.open_window(cx),
                "w" => self.ask_close(self.active, window, cx),
                "f" => self.open_find(window, cx),
                "a" => self.select_all(cx),
                "k" => self.clear(cx),
                "tab" => self.turn(false, window, cx),
                "+" | "=" => self.zoom(self.font_size + 1, cx),
                _ => done = false,
            }
        } else if m.control && !m.alt {
            match name.as_str() {
                "tab" | "pagedown" if self.tabs.len() > 1 => self.turn(true, window, cx),
                "pageup" if self.tabs.len() > 1 => self.turn(false, window, cx),
                "+" | "=" => self.zoom(self.font_size + 1, cx),
                "-" => self.zoom(self.font_size - 1, cx),
                "0" => self.zoom(FONT_SIZE, cx),
                _ => done = false,
            }
        } else {
            done = false;
        }
        if done {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.find.is_some() && !self.focus.is_focused(window) {
            match name.as_str() {
                "escape" => self.close_find(window, cx),
                "up" | "down" => self.look(Some(name == "down"), cx),
                _ => return,
            }
            cx.stop_propagation();
            return;
        }
        let tab = self.tab();
        if tab.ended {
            if name == "enter" {
                self.close(tab.id, window, cx);
            }
            return;
        }
        let scroll = |scroll| self.shell().term.lock().scroll_display(scroll);
        match name.as_str() {
            "insert" if m.shift => self.paste(cx),
            "pageup" if m.shift => scroll(Scroll::PageUp),
            "pagedown" if m.shift => scroll(Scroll::PageDown),
            "home" if m.shift => scroll(Scroll::Top),
            "end" if m.shift => scroll(Scroll::Bottom),
            _ => match input::key_bytes(key, self.mode()) {
                Some(bytes) => self.shell().input(bytes),
                None => return,
            },
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn answer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.ask.take() {
            Some(Ask::CloseTab(id, _)) => self.close(id, window, cx),
            Some(Ask::CloseWindow(_)) => window.remove_window(),
            Some(Ask::Paste(text)) => self.shell().input(input::paste(&text, self.mode())),
            None => {}
        }
        cx.notify();
    }

    fn at(&self, position: Point<Pixels>) -> (GridPoint, Side) {
        let offset = self.shell().term.lock().grid().display_offset();
        self.grid.hit(position - self.text.origin, offset)
    }

    /// Whether the program in front asked for the mouse. Shift keeps it for the terminal.
    fn told_mouse(&self, m: Modifiers) -> Option<TermMode> {
        Some(self.mode()).filter(|mode| mode.intersects(TermMode::MOUSE_MODE) && !m.shift)
    }

    fn tell(&mut self, button: u8, pressed: bool, position: Point<Pixels>, m: Modifiers, mode: TermMode) {
        let (point, _) = self.at(position);
        let offset = self.shell().term.lock().grid().display_offset() as i32;
        let (column, row) = (point.column.0, (point.line.0 + offset) as usize);
        if let Some(bytes) = input::mouse(button, pressed, m, column, row, mode) {
            self.shell().write(bytes);
        }
        self.told = Some((column, row, button));
    }

    fn scroll(&mut self, event: &ScrollWheelEvent, _: &mut Window, cx: &mut Context<Self>) {
        let height = self.grid.height as f32;
        let delta = f32::from(event.delta.pixel_delta(px(height)).y) / height;
        if event.modifiers.control {
            if delta != 0. {
                self.zoom(if delta > 0. { self.font_size + 1 } else { self.font_size - 1 }, cx);
            }
            return;
        }
        let tab = &mut self.tabs[self.active];
        tab.scroll_remainder += delta;
        let lines = (tab.scroll_remainder as i32).clamp(-1000, 1000);
        if lines == 0 {
            return;
        }
        tab.scroll_remainder = tab.scroll_remainder.fract();
        let mode = self.mode();
        if let Some(mode) = self.told_mouse(event.modifiers) {
            for _ in 0..lines.unsigned_abs().min(20) {
                self.tell(if lines > 0 { 64 } else { 65 }, true, event.position, event.modifiers, mode);
            }
        } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
            let key = if lines > 0 { b"\x1bOA" } else { b"\x1bOB" };
            self.shell().input(key.repeat(lines.unsigned_abs() as usize));
        } else {
            self.shell().term.lock().scroll_display(Scroll::Delta(lines));
        }
        cx.notify();
    }

    fn press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        self.menu = None;
        let (point, side) = self.at(event.position);
        if event.button == MouseButton::Left && event.modifiers.control {
            let link = display::link_at(&*self.shell().term.lock(), point);
            if let Some(link) = link {
                cx.open_url(&link.url);
                return;
            }
        }
        if let Some(mode) = self.told_mouse(event.modifiers) {
            let button = match event.button {
                MouseButton::Left => 0,
                MouseButton::Middle => 1,
                MouseButton::Right => 2,
                _ => return,
            };
            return self.tell(button, true, event.position, event.modifiers, mode);
        }
        match event.button {
            MouseButton::Left => {
                let mut term = self.shell().term.lock();
                if event.modifiers.shift && let Some(selection) = &mut term.selection {
                    selection.update(point, side);
                } else {
                    let kind = match event.click_count {
                        1 => SelectionType::Simple,
                        2 => SelectionType::Semantic,
                        _ => SelectionType::Lines,
                    };
                    term.selection = Some(Selection::new(kind, point, side));
                }
            }
            MouseButton::Middle => {
                if let Some(text) = cx.read_from_primary().and_then(|item| item.text()) {
                    self.paste_text(text, cx);
                }
            }
            MouseButton::Right => {
                let link = display::link_at(&*self.shell().term.lock(), point);
                self.menu = Some((event.position, link));
            }
            _ => {}
        }
        cx.notify();
    }

    fn release(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, _, button)) = self.told.take_if(|t| t.2 < 3)
            && let Some(mode) = self.told_mouse(event.modifiers)
        {
            self.tell(button, false, event.position, event.modifiers, mode);
            self.told = None;
        } else if event.button == MouseButton::Left && let Some(text) = self.selected() {
            cx.write_to_primary(ClipboardItem::new_string(text));
        }
    }

    fn drag(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let (point, side) = self.at(event.position);
        let link = event.modifiers.control.then(|| display::link_at(&*self.shell().term.lock(), point)).flatten();
        if link != self.link {
            self.link = link;
            cx.notify();
        }
        if let Some(mode) = self.told_mouse(event.modifiers) {
            let button = match event.pressed_button {
                Some(MouseButton::Left) => 0,
                Some(MouseButton::Middle) => 1,
                Some(MouseButton::Right) => 2,
                _ => 3,
            };
            let wanted = mode.contains(TermMode::MOUSE_MOTION) || button < 3 && mode.contains(TermMode::MOUSE_DRAG);
            let offset = self.shell().term.lock().grid().display_offset() as i32;
            let cell = (point.column.0, (point.line.0 + offset) as usize);
            if wanted && self.told.is_none_or(|t| (t.0, t.1) != cell) {
                self.tell(32 + button, true, event.position, event.modifiers, mode);
                self.told = Some((cell.0, cell.1, button));
            }
        } else if event.pressed_button == Some(MouseButton::Left) {
            let mut term = self.shell().term.lock();
            if event.position.y < self.text.top() {
                term.scroll_display(Scroll::Delta(1));
            } else if event.position.y > self.text.bottom() {
                term.scroll_display(Scroll::Delta(-1));
            }
            if let Some(selection) = &mut term.selection {
                selection.update(point, side);
                cx.notify();
            }
        }
    }

    fn drop_files(&mut self, files: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        let words: Vec<String> = files.paths().iter().map(|p| input::word(&p.to_string_lossy())).collect();
        self.shell().input(input::paste(&format!("{} ", words.join(" ")), self.mode()));
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn tab_strip(&self, p: &Palette, cx: &Context<Self>) -> Div {
        let mut strip = div().flex().flex_none().items_center().h(px(TABS)).px(px(8.)).gap(px(4.)).bg(p.side).border_b_1().border_color(p.line);
        for (i, tab) in self.tabs.iter().enumerate() {
            let active = i == self.active;
            let (hover, id) = (p.hover, tab.id);
            strip = strip.child(
                div().id(("tab", tab.id as usize)).flex().flex_1().min_w_0().max_w(px(240.)).items_center().gap(px(6.))
                    .h(px(28.)).pl(px(12.)).pr(px(4.)).rounded(px(7.)).text_size(px(13.))
                    .when(active, |el| el.bg(p.page)).when(!active, |el| el.text_color(p.muted).hover(move |s| s.bg(hover)))
                    .when(tab.rang, |el| el.child(div().size(px(7.)).flex_none().rounded_full().bg(p.accent)))
                    .child(div().flex_1().min_w_0().truncate().child(tab.label()))
                    .child(small(("close-tab", tab.id as usize), "x", "Close tab (Ctrl+Shift+W)", p).on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        if let Some(i) = this.tabs.iter().position(|t| t.id == id) {
                            this.ask_close(i, window, cx);
                        }
                    })))
                    .on_mouse_down(MouseButton::Middle, cx.listener(move |this, _, window, cx| {
                        if let Some(i) = this.tabs.iter().position(|t| t.id == id) {
                            this.ask_close(i, window, cx);
                        }
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(i) = this.tabs.iter().position(|t| t.id == id) {
                            this.show(i, window, cx);
                        }
                    })),
            );
        }
        strip
    }

    fn menu_view(&self, at: Point<Pixels>, link: &Option<Link>, p: &Palette, cx: &Context<Self>) -> impl IntoElement + use<> {
        let row = |id: &'static str, glyph: &'static str, label: &'static str, key: &'static str, act: fn(&mut Self, &mut Window, &mut Context<Self>)| {
            menu_row(id, Some(glyph), label, key, p).on_click(cx.listener(move |this, _, window, cx| {
                this.menu = None;
                this.focus.focus(window, cx);
                act(this, window, cx);
                cx.notify();
            }))
        };
        let mut menu = panel(p).w(px(256.)).p(px(6.));
        if let Some(link) = link {
            let (open, copy) = (link.url.clone(), link.url.clone());
            menu = menu
                .child(menu_row("open-link", Some("external-link"), "Open link", "Ctrl+Click", p).on_click(cx.listener(move |this, _, _, cx| {
                    this.menu = None;
                    cx.open_url(&open);
                    cx.notify();
                })))
                .child(menu_row("copy-link", Some("link"), "Copy link", "", p).on_click(cx.listener(move |this, _, _, cx| {
                    this.menu = None;
                    cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                    cx.notify();
                })))
                .child(rule(p));
        }
        menu = menu
            .when(self.selected().is_some(), |el| el.child(row("copy", "copy", "Copy", "Ctrl+Shift+C", |this, _, cx| this.copy(cx))))
            .child(row("paste", "clipboard", "Paste", "Ctrl+Shift+V", |this, _, cx| this.paste(cx)))
            .child(row("all", "check", "Select all", "Ctrl+Shift+A", |this, _, cx| this.select_all(cx)))
            .child(rule(p))
            .child(row("find", "search", "Find", "Ctrl+Shift+F", |this, window, cx| this.open_find(window, cx)))
            .child(row("clear", "trash", "Clear", "Ctrl+Shift+K", |this, _, cx| this.clear(cx)))
            .child(rule(p))
            .child(row("tab", "plus", "New tab", "Ctrl+Shift+T", |this, window, cx| this.open_tab(window, cx)))
            .child(row("window", "app-window", "New window", "Ctrl+Shift+N", |this, _, cx| this.open_window(cx)))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.menu = None;
                cx.notify();
            }));
        deferred(anchored().position(at).snap_to_window_with_margin(px(8.)).child(menu)).with_priority(2)
    }

    fn ask_view(&self, ask: &Ask, p: &Palette, cx: &Context<Self>) -> impl IntoElement + use<> {
        let (question, detail, yes, harsh) = match ask {
            Ask::CloseTab(_, program) => (format!("Close the tab while {program} is running?"), "It will be stopped.".to_owned(), "Close tab", true),
            Ask::CloseWindow(1) => ("Close while a program is running?".into(), "It will be stopped.".into(), "Close", true),
            Ask::CloseWindow(count) => (format!("Close while {count} programs are running?"), "They will be stopped.".into(), "Close", true),
            Ask::Paste(text) => {
                let lines = text.trim_end().lines().count();
                (format!("Paste {lines} lines?"), "This program runs each line as soon as it is pasted.".into(), "Paste", false)
            }
        };
        let sample = match ask {
            Ask::Paste(text) => Some(text.lines().take(6).map(|l| l.chars().take(70).collect::<String>()).collect::<Vec<_>>().join("\n")),
            _ => None,
        };
        let confirm = if harsh { danger("yes", yes, p) } else { button("yes", yes, true, p) };
        div().absolute().inset_0().flex().items_center().justify_center().bg(hsla(0., 0., 0., 0.32)).occlude().child(
            panel(p).w(px(400.)).p(px(20.)).gap(px(12.))
                .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(question))
                .child(div().text_color(p.muted).child(detail))
                .children(sample.map(|text| div().p(px(10.)).rounded(px(8.)).bg(p.hover).font_family("DejaVu Sans Mono").text_size(px(12.)).overflow_hidden().child(text)))
                .child(div().flex().justify_end().gap(px(8.)).pt(px(4.))
                    .child(button("no", "Cancel", false, p).on_click(cx.listener(|this, _, window, cx| {
                        this.ask = None;
                        this.focus.focus(window, cx);
                        cx.notify();
                    })))
                    .child(confirm.on_click(cx.listener(|this, _, window, cx| this.answer(window, cx))))),
        )
    }

    fn find_view(&self, find: &Find, p: &Palette, window: &Window, cx: &Context<Self>) -> Div {
        div().absolute().top(px(10.)).right(px(16.)).child(
            panel(p).flex_row().items_center().gap(px(4.)).p(px(6.)).w(px(330.))
                .child(field(&find.input, Some("search"), find.input.read(cx).focus_handle(cx).is_focused(window), p).flex_1().min_w_0())
                .when(find.missing, |el| el.child(div().flex_none().px(px(4.)).text_color(p.danger).child("Not found")))
                .child(small("above", "chevron-up", "Find above (Enter)", p).on_click(cx.listener(|this, _, _, cx| this.look(Some(false), cx))))
                .child(small("below", "chevron-down", "Find below (Shift+Enter)", p).on_click(cx.listener(|this, _, _, cx| this.look(Some(true), cx))))
                .child(small("close-find", "x", "Close (Esc)", p).on_click(cx.listener(|this, _, window, cx| this.close_find(window, cx)))),
        )
    }
}

fn scheme(dark: bool) -> &'static Scheme {
    if dark { &display::DARK } else { &display::LIGHT }
}

impl Render for Terminal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::system(window.appearance());
        theme::apply(&p, cx);
        let bar = titlebar::HEIGHT;
        let strip = if self.tabs.len() > 1 { TABS } else { 0. };
        let inside = titlebar::content_bounds(window);
        self.text = Bounds::new(inside.origin + point(px(0.), px(bar + strip)), size(inside.size.width, inside.size.height - px(bar + strip)));
        self.grid = GridSize::fit(inside.size, bar + strip, self.font_size);
        let grid = self.grid;
        for tab in &mut self.tabs {
            tab.shell.resize(grid);
        }
        let focused = window.is_window_active() && self.focus.is_focused(window);
        let (frame, history) = {
            let term = self.shell().term.lock();
            (Frame::read(term.renderable_content(), scheme(p.dark), focused, self.link.as_ref()), term.history_size())
        };
        let label = self.tab().label();
        let label = if label == TITLE { label } else { format!("{label} - {TITLE}").into() };
        window.set_window_title(&label);
        let offset = frame.offset;
        let tools = div().flex().flex_none().items_center().gap(px(4.)).pr(px(8.))
            .child(small("new-tab", "plus", "New tab (Ctrl+Shift+T)", &p).on_click(cx.listener(|this, _, window, cx| this.open_tab(window, cx))))
            .child(small("find", "search", "Find (Ctrl+Shift+F)", &p).on_click(cx.listener(|this, _, window, cx| {
                if this.find.is_some() { this.close_find(window, cx) } else { this.open_find(window, cx) }
            })))
            .child(small("menu", "menu", "Menu", &p).on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                this.menu = Some((event.position(), None));
                cx.notify();
            })));
        let view = cx.entity();
        let title = titlebar::titled(window, cx, &p, label, Some(tools.into_any_element()), move |_, window, cx| {
            if view.update(cx, |this, cx| this.may_close(cx)) {
                window.remove_window();
            }
        });
        // How far back the person is, drawn only while they are.
        let thumb = (offset > 0).then(|| {
            let height = f32::from(self.text.size.height);
            let share = grid.rows as f32 / (history + grid.rows as usize) as f32;
            let long = (height * share).max(28.);
            let top = (height - long) * (1. - offset as f32 / history.max(1) as f32);
            div().absolute().right(px(3.)).top(px(top)).w(px(5.)).h(px(long)).rounded_full().bg(p.faint)
        });
        div()
            .id("terminal")
            .relative()
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::key))
            .size_full().flex().flex_col().overflow_hidden()
            .font_family(varco_ui::assets::FONT)
            .text_size(px(14.)).text_color(p.text)
            .bg(rgb(frame.background))
            .child(title)
            .when(strip > 0., |el| el.child(self.tab_strip(&p, cx)))
            .child(
                div()
                    .relative().flex_1().min_h_0()
                    .child(
                        div().id("text").size_full().overflow_hidden()
                            .map(|el| if self.link.is_some() { el.cursor_pointer() } else { el.cursor_text() })
                            .on_scroll_wheel(cx.listener(Self::scroll))
                            .on_any_mouse_down(cx.listener(Self::press))
                            .on_mouse_move(cx.listener(Self::drag))
                            .on_mouse_up(MouseButton::Left, cx.listener(Self::release))
                            .on_mouse_up(MouseButton::Middle, cx.listener(Self::release))
                            .on_mouse_up(MouseButton::Right, cx.listener(Self::release))
                            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::release))
                            .on_drop(cx.listener(Self::drop_files))
                            .child(canvas(|_, _, _| (), move |bounds, (), window, cx| {
                                frame.paint(bounds, grid, window, cx);
                            }).size_full()),
                    )
                    .children(thumb)
                    .when(offset > 0, |el| el.child(
                        div().absolute().bottom(px(14.)).right(px(20.)).child(
                            panel(&p).id("latest").flex_row().items_center().gap(px(6.)).px(px(12.)).h(px(32.)).cursor_pointer()
                                .child(icon("chevron-down", 14., p.muted)).child("Back to the latest")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.shell().term.lock().scroll_display(Scroll::Bottom);
                                    this.focus.focus(window, cx);
                                    cx.notify();
                                })),
                        ),
                    ))
                    .children(self.find.as_ref().map(|find| self.find_view(find, &p, window, cx))),
            )
            .when(self.tab().ended, |el| el.child(
                div().flex().flex_none().items_center().gap(px(10.)).px(px(14.)).h(px(40.)).bg(p.side).border_t_1().border_color(p.line)
                    .child(icon("circle-check", 16., p.muted))
                    .child(div().flex_1().child("The command has ended."))
                    .child(button("done", "Close  ·  Enter", false, &p).on_click(cx.listener(|this, _, window, cx| this.close(this.tab().id, window, cx)))),
            ))
            .children(self.failure.clone().map(|why| {
                div().flex().flex_none().items_center().gap(px(10.)).px(px(14.)).py(px(8.)).bg(p.side).text_color(p.danger)
                    .child(div().flex_1().child(why))
                    .child(small("dismiss", "x", "Dismiss", &p).on_click(cx.listener(|this, _, _, cx| {
                        this.failure = None;
                        cx.notify();
                    })))
            }))
            .children(self.menu.as_ref().map(|(at, link)| self.menu_view(*at, link, &p, cx)))
            .children(self.ask.as_ref().map(|ask| self.ask_view(ask, &p, cx)))
            .children(titlebar::frame(window, cx, &p))
    }
}

fn main() {
    let start = match Start::parse(std::env::args().skip(1)) {
        Ok(start) => start,
        Err(why) => {
            eprintln!("varco-terminal: {why}\nUsage: varco-terminal [--directory FOLDER] [-e COMMAND ARGUMENTS...]");
            std::process::exit(2);
        }
    };
    varco_ui::run(move |cx| {
        let initial = size(px(928.), px(632.));
        let font_size = saved_size();
        let (shell, events) = match Session::open(GridSize::fit(initial, titlebar::HEIGHT, font_size), &start) {
            Ok(session) => session,
            Err(error) => {
                eprintln!("Terminal could not start: {error}");
                cx.quit();
                return;
            }
        };
        let bounds = Bounds::centered(None, initial, cx);
        let options = WindowOptions {
            app_id: Some("varco-terminal".into()),
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(400.), px(250.))),
            ..titlebar::options(TITLE)
        };
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let stays = !start.command.is_empty();
        open_window(options, cx, move |window, cx| {
            window.set_window_title(TITLE);
            cx.new(|cx| Terminal::new(shell, events, font_size, stays, window, cx))
        })
        .expect("open Terminal");
        cx.activate(true);
    });
}

//! Varco Terminal. Alacritty owns PTY/VT semantics, GPUI owns input and drawing.
mod display;
mod input;
mod session;

use alacritty_terminal::event::Event;
use alacritty_terminal::grid::Scroll;
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::TermMode;
use alacritty_terminal::vte::ansi::Rgb;
use display::Frame;
use gpui_kit::*;
use session::{GridSize, Session};
use varco_ui::controls::{icon, small};
use varco_ui::theme::{self, Palette};

const FONT_SIZE: u16 = 15;

struct Terminal {
    shell: Session,
    focus: FocusHandle,
    font_size: u16,
    scroll_remainder: f32,
}

impl Terminal {
    fn new(shell: Session, events: async_channel::Receiver<Event>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        cx.spawn(async move |this, cx| {
            while let Ok(event) = events.recv().await {
                if this.update(cx, |this, cx| this.handle(event, cx)).is_err() {
                    break;
                }
            }
        }).detach();
        Self { shell, focus, font_size: FONT_SIZE, scroll_remainder: 0. }
    }

    fn handle(&self, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::Exit => cx.quit(),
            Event::PtyWrite(text) => self.shell.write(text.into_bytes()),
            Event::TextAreaSizeRequest(reply) => self.shell.write(reply(self.shell.size.window_size()).into_bytes()),
            Event::ColorRequest(index, reply) => {
                let rgb = display::indexed(index, self.shell.term.lock().colors());
                let [_, r, g, b] = rgb.to_be_bytes();
                self.shell.write(reply(Rgb { r, g, b }).into_bytes());
            }
            _ => {}
        }
        cx.notify();
    }

    fn copy(&self, cx: &mut App) {
        if let Some(text) = self.shell.term.lock().selection_to_string().filter(|s| !s.is_empty()) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn paste(&self, cx: &mut App) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let mode = *self.shell.term.lock().mode();
            self.shell.input(input::paste(&text, mode));
        }
    }

    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        let m = key.modifiers;
        let mode = *self.shell.term.lock().mode();
        match key.key.as_str() {
            "c" | "C" if m.control && m.shift => self.copy(cx),
            "v" | "V" if m.control && m.shift => self.paste(cx),
            "insert" if m.shift => self.paste(cx),
            "+" | "=" if m.control => self.font_size = (self.font_size + 1).min(30),
            "-" if m.control => self.font_size = (self.font_size - 1).max(10),
            "0" if m.control => self.font_size = FONT_SIZE,
            "pageup" if m.shift => self.shell.term.lock().scroll_display(Scroll::PageUp),
            "pagedown" if m.shift => self.shell.term.lock().scroll_display(Scroll::PageDown),
            "home" if m.shift => self.shell.term.lock().scroll_display(Scroll::Top),
            "end" if m.shift => self.shell.term.lock().scroll_display(Scroll::Bottom),
            _ => match input::key_bytes(key, mode) {
                Some(bytes) => self.shell.input(bytes),
                None => return,
            },
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn scroll(&mut self, event: &ScrollWheelEvent, _: &mut Window, cx: &mut Context<Self>) {
        let height = self.shell.size.height as f32;
        self.scroll_remainder += f32::from(event.delta.pixel_delta(px(height)).y) / height;
        let lines = (self.scroll_remainder as i32).clamp(-1000, 1000);
        if lines == 0 {
            return;
        }
        self.scroll_remainder = self.scroll_remainder.fract();
        let mode = *self.shell.term.lock().mode();
        if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
            let key = if lines > 0 { b"\x1bOA" } else { b"\x1bOB" };
            self.shell.input(key.repeat(lines.unsigned_abs() as usize));
        } else {
            self.shell.term.lock().scroll_display(Scroll::Delta(lines));
        }
        cx.notify();
    }

    fn select(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        let mut term = self.shell.term.lock();
        let (point, side) = self.shell.size.hit(event.position, term.grid().display_offset());
        let kind = match event.click_count {
            1 => SelectionType::Simple,
            2 => SelectionType::Semantic,
            _ => SelectionType::Lines,
        };
        term.selection = Some(Selection::new(kind, point, side));
        cx.notify();
    }

    fn drag(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.pressed_button == Some(MouseButton::Left) {
            let mut term = self.shell.term.lock();
            let (point, side) = self.shell.size.hit(event.position, term.grid().display_offset());
            if let Some(selection) = &mut term.selection {
                selection.update(point, side);
                cx.notify();
            }
        }
    }
}

impl Render for Terminal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::dark();
        theme::apply(&p, cx);
        let grid = GridSize::fit(window.viewport_size(), self.font_size);
        self.shell.resize(grid);
        let frame = Frame::read(self.shell.term.lock().renderable_content());
        let status = if frame.offset == 0 {
            format!("{} × {}", grid.columns, grid.rows)
        } else {
            format!("↑ {} lines", frame.offset)
        };
        div()
            .id("terminal")
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::key))
            .size_full().flex().flex_col().overflow_hidden()
            .font_family(varco_ui::assets::FONT)
            .text_size(px(14.)).text_color(p.text)
            .bg(rgb(frame.background))
            .child(
                div()
                    .flex().flex_none().h(px(display::BAR)).items_center()
                    .px(px(display::PAD)).gap(px(10.)).bg(p.bar).border_b_1().border_color(p.line)
                    .child(icon("mark", 20., p.accent))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Varco Terminal"))
                    .child(div().flex_1().text_size(px(13.)).text_color(p.muted).child("bash"))
                    .child(div().text_size(px(12.)).text_color(p.muted).child(status))
                    .child(div().h(px(16.)).w(px(1.)).bg(p.line))
                    .child(small("copy", "copy", "Copy selection (Ctrl+Shift+C)", &p)
                        .on_click(cx.listener(|this, _, _, cx| this.copy(cx))))
                    .child(small("paste", "clipboard", "Paste (Ctrl+Shift+V)", &p)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.paste(cx);
                            cx.notify();
                        }))),
            )
            .child(
                div()
                    .flex_1().min_h_0().cursor_text().overflow_hidden()
                    .on_scroll_wheel(cx.listener(Self::scroll))
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::select))
                    .on_mouse_move(cx.listener(Self::drag))
                    .child(canvas(|_, _, _| (), move |bounds, (), window, cx| {
                        frame.paint(bounds, grid, window, cx);
                    }).size_full()),
            )
    }
}

fn main() {
    varco_ui::run(|cx| {
        let initial = size(px(928.), px(632.));
        let (shell, events) = match Session::bash(GridSize::fit(initial, FONT_SIZE)) {
            Ok(session) => session,
            Err(error) => {
                eprintln!("Varco Terminal could not start Bash: {error}");
                cx.quit();
                return;
            }
        };
        let bounds = Bounds::centered(None, initial, cx);
        let options = WindowOptions {
            app_id: Some("varco-terminal".into()),
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(400.), px(250.))),
            ..Default::default()
        };
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        open_window(options, cx, move |window, cx| {
            window.set_window_title("Varco Terminal");
            cx.new(|cx| Terminal::new(shell, events, window, cx))
        })
        .expect("open Varco Terminal");
        cx.activate(true);
    });
}

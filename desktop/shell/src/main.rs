//! A launcher that also runs in a window on an existing Linux desktop.

mod status;

use gpui_kit::*;
use std::process::Command;
use varco_ui::controls::{icon, menu_row, small};
use varco_ui::theme::{self, Palette};

struct Entry {
    label: &'static str,
    icon: &'static str,
    target: Target,
}

enum Target {
    Program(&'static str),
    Home,
}

impl Target {
    fn command(&self, home: Option<std::path::PathBuf>) -> Result<Command, &'static str> {
        match self {
            Self::Program(name) => Ok(Command::new(name)),
            Self::Home => {
                let mut command = Command::new("xdg-open");
                command.arg(home.ok_or("Home directory unavailable")?);
                Ok(command)
            }
        }
    }
}

const APPS: &[Entry] = &[
    Entry { label: "Varco Browser", icon: "globe", target: Target::Program("varco") },
    Entry { label: "Files", icon: "folder", target: Target::Home },
    Entry { label: "Terminal", icon: "app-window", target: Target::Program("x-terminal-emulator") },
];

struct Launcher {
    focus: FocusHandle,
    selected: usize,
    error: Option<String>,
}

impl Launcher {
    fn launch(&mut self, index: usize, cx: &mut Context<Self>) {
        let app = &APPS[index];
        let mut command = match app.target.command(std::env::home_dir()) {
            Ok(command) => command,
            Err(error) => {
                self.error = Some(error.into());
                cx.notify();
                return;
            }
        };
        // The launcher exits immediately. The opened app owns its lifetime.
        match command.spawn() {
            Ok(_) => cx.quit(),
            Err(error) => {
                self.error = Some(format!("{}: {error}", command.get_program().to_string_lossy()));
                cx.notify();
            }
        }
    }

    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "escape" => cx.quit(),
            "enter" => self.launch(self.selected, cx),
            "up" | "down" => {
                let step = if event.keystroke.key == "up" { APPS.len() - 1 } else { 1 };
                self.selected = (self.selected + step) % APPS.len();
                self.error = None;
                cx.notify();
            }
            _ => return,
        }
        cx.stop_propagation();
    }
}

impl Render for Launcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::system(window.appearance());
        theme::apply(&p, cx);
        div()
            .id("launcher")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .size_full()
            .flex()
            .flex_col()
            .p(px(18.0))
            .gap(px(12.0))
            .bg(p.page)
            .text_color(p.text)
            .font_family(varco_ui::assets::FONT)
            .text_size(px(14.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(icon("mark", 22.0, p.accent))
                    .child(div().flex_1().font_weight(FontWeight::SEMIBOLD).child("Varco Desktop"))
                    .child(small("close", "x", "Close", &p).on_click(|_, _, cx| cx.quit())),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .p(px(6.0))
                    .rounded(px(12.0))
                    .border_1()
                    .border_color(p.line)
                    .bg(p.card)
                    .children(APPS.iter().enumerate().map(|(index, app)| {
                        let key = if self.selected == index { "↵" } else { "" };
                        let row = menu_row(app.label, Some(app.icon), app.label, key, &p)
                            .on_click(cx.listener(move |this, _, _, cx| this.launch(index, cx)));
                        if self.selected == index { row.bg(p.wash) } else { row }
                    })),
            )
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(if self.error.is_some() { p.danger } else { p.muted })
                    .child(self.error.clone().unwrap_or_else(|| "↑ ↓  Select      Enter  Open      Esc  Close".into())),
            )
    }
}

fn main() {
    match std::env::args_os().nth(1).as_deref().and_then(|arg| arg.to_str()) {
        Some("--status") => return status::run(),
        Some("--toggle") => return status::toggle_launcher(),
        _ => {}
    }
    varco_ui::run(|cx| {
        let bounds = Bounds::centered(None, size(px(400.0), px(244.0)), cx);
        let options = WindowOptions {
            app_id: Some("varco-shell".into()),
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(bounds.size),
            ..Default::default()
        };
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        open_window(options, cx, |window, cx| {
            window.set_window_title("Varco Desktop");
            cx.new(|cx| {
                let focus = cx.focus_handle();
                focus.focus(window, cx);
                cx.observe_window_appearance(window, |_, _, cx| cx.notify()).detach();
                Launcher { focus, selected: 0, error: None }
            })
        })
        .expect("open the launcher");
        cx.activate(true);
    });
}

#[cfg(test)]
mod tests {
    use super::Target;

    #[test]
    fn opening_home_preserves_the_path_as_one_argument() {
        let home = std::path::PathBuf::from("/home/Example User");
        let command = Target::Home.command(Some(home.clone())).unwrap();
        assert_eq!(command.get_program(), "xdg-open");
        assert_eq!(command.get_args().collect::<Vec<_>>(), [home.as_os_str()]);
        assert!(Target::Home.command(None).is_err());
    }

    #[test]
    fn programs_open_without_a_home_directory_or_a_shell() {
        let command = Target::Program("varco").command(None).unwrap();
        assert_eq!(command.get_program(), "varco");
        assert_eq!(command.get_args().len(), 0);
    }
}

//! The PTY reader owns the child. Only the small visible grid snapshot crosses
//! into GPUI's paint path, so a slow frame can't block shell input or output.
use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::{Term, tty};
use std::io;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct GridSize {
    pub columns: u16,
    pub rows: u16,
    pub width: u16,
    pub height: u16,
}

impl GridSize {
    pub fn window_size(self) -> WindowSize {
        WindowSize {
            num_lines: self.rows,
            num_cols: self.columns,
            cell_width: self.width,
            cell_height: self.height,
        }
    }
}

impl Dimensions for GridSize {
    fn total_lines(&self) -> usize {
        self.screen_lines()
    }

    fn screen_lines(&self) -> usize {
        self.rows as usize
    }

    fn columns(&self) -> usize {
        self.columns as usize
    }
}

#[derive(Clone)]
pub struct Listener(async_channel::Sender<Event>);

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        // Never allow escape sequences to read or overwrite the user's clipboard.
        match event {
            Event::Wakeup if !self.0.is_empty() => {}
            Event::Wakeup | Event::Exit | Event::PtyWrite(_) |
            Event::ColorRequest(..) | Event::TextAreaSizeRequest(_) => {
                let _ = self.0.try_send(event);
            }
            _ => {}
        }
    }
}

pub struct Session {
    pub term: Arc<FairMutex<Term<Listener>>>,
    pub size: GridSize,
    sender: EventLoopSender,
}

impl Session {
    pub fn bash(size: GridSize) -> io::Result<(Self, async_channel::Receiver<Event>)> {
        Self::start(size, tty::Options {
            shell: Some(tty::Shell::new("/bin/bash".into(), vec!["-il".into()])),
            working_directory: std::env::home_dir(),
            env: [
                ("TERM".into(), "xterm-256color".into()),
                ("COLORTERM".into(), "truecolor".into()),
            ].into(),
            ..Default::default()
        })
    }

    fn start(size: GridSize, options: tty::Options) -> io::Result<(Self, async_channel::Receiver<Event>)> {
        let (tx, rx) = async_channel::unbounded();
        let listener = Listener(tx);
        let term = Arc::new(FairMutex::new(Term::new(Default::default(), &size, listener.clone())));
        let pty = tty::new(&options, size.window_size(), 0)?;
        let reader = EventLoop::new(term.clone(), listener, pty, true, false)?;
        let sender = reader.channel();
        reader.spawn();
        Ok((Self { term, size, sender }, rx))
    }

    pub fn resize(&mut self, size: GridSize) {
        if self.size != size {
            self.size = size;
            self.term.lock().resize(size);
            let _ = self.sender.send(Msg::Resize(size.window_size()));
        }
    }

    pub fn input(&self, data: Vec<u8>) {
        {
            let mut term = self.term.lock();
            term.selection = None;
            if term.grid().display_offset() != 0 {
                term.scroll_display(Scroll::Bottom);
            }
        }
        self.write(data);
    }

    pub fn write(&self, data: Vec<u8>) {
        if !data.is_empty() {
            let _ = self.sender.send(Msg::Input(data.into()));
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.sender.send(Msg::Shutdown);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    #[cfg(target_os = "linux")]
    fn bash_runs_interactively_on_resizable_pty() {
        let size = GridSize { columns: 80, rows: 24, width: 9, height: 20 };
        let (mut shell, events) = Session::start(size, tty::Options {
            shell: Some(tty::Shell::new("/bin/bash".into(), vec![
                "--noprofile".into(), "--norc".into(), "-i".into(),
            ])),
            env: [
                ("HISTFILE".into(), "/dev/null".into()),
                ("PS1".into(), "".into()),
            ].into(),
            ..Default::default()
        }).unwrap();
        shell.resize(GridSize { rows: 31, columns: 97, ..size });
        shell.input(b"[[ -t 0 && $- = *i* ]] && stty size; exit\r".to_vec());

        let deadline = Instant::now() + Duration::from_secs(5);
        while !matches!(events.try_recv(), Ok(Event::Exit)) {
            assert!(Instant::now() < deadline, "bash did not exit");
            std::thread::sleep(Duration::from_millis(10));
        }
        let text: String = shell.term.lock().renderable_content().display_iter.map(|cell| cell.c).collect();
        assert!(text.contains("31 97"), "{text}");
    }
}

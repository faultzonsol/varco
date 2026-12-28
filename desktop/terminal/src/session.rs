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

// VARCO_SESSION also exists on host distributions running our desktop.
fn is_guest(release: &str) -> bool {
    release.lines().any(|line| matches!(line, "ID=varco" | "ID=\"varco\"" | "ID='varco'"))
}

fn bash_options(guest: bool) -> tty::Options {
    // The guest home can start empty, with no login profile to source ~/.bashrc.
    // Use a normal interactive shell there so the user's startup file wins.
    let flags = if guest { "-i" } else { "-il" };
    let mut options = tty::Options {
        shell: Some(tty::Shell::new("/bin/bash".into(), vec![flags.into()])),
        working_directory: std::env::home_dir(),
        env: [
            ("TERM".into(), "xterm-256color".into()),
            ("COLORTERM".into(), "truecolor".into()),
        ].into(),
        ..Default::default()
    };
    if guest {
        options.env.insert("PS1".into(), r"\u@\h:\w\$ ".into());
        let path = std::env::var_os("PATH").unwrap_or_else(|| "/usr/local/bin:/usr/bin:/bin".into());
        user_tools(&mut options, &path);
    }
    options
}

fn user_tools(options: &mut tty::Options, path: &std::ffi::OsStr) {
    let Some(home) = &options.working_directory else { return };
    let bin = home.join(".local/bin");
    if !std::env::split_paths(path).any(|p| p == bin)
        && let Ok(joined) = std::env::join_paths(std::env::split_paths(path).chain([bin]))
        && let Ok(value) = joined.into_string()
    {
        options.env.insert("PATH".into(), value);
    }
}

impl Session {
    pub fn bash(size: GridSize) -> io::Result<(Self, async_channel::Receiver<Event>)> {
        let guest = std::fs::read_to_string("/etc/os-release").is_ok_and(|s| is_guest(&s));
        Self::start(size, bash_options(guest))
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
    fn only_varco_os_gets_an_interactive_non_login_shell_and_local_tools() {
        assert!(is_guest("NAME=Varco OS\nID=varco\nID_LIKE=debian\n"));
        assert!(!is_guest("ID=debian\nID_LIKE=varco\n"));
        let host = bash_options(false);
        assert_eq!(host.shell, Some(tty::Shell::new("/bin/bash".into(), vec!["-il".into()])));
        for key in ["PS1", "PATH", "NPM_CONFIG_PREFIX"] {
            assert!(!host.env.contains_key(key));
        }
        let guest = bash_options(true);
        assert_eq!(guest.shell, Some(tty::Shell::new("/bin/bash".into(), vec!["-i".into()])));
        assert_eq!(guest.env["PS1"], r"\u@\h:\w\$ ");

        let mut options = tty::Options { working_directory: Some("/nonexistent/varco".into()), ..Default::default() };
        user_tools(&mut options, "/usr/bin:/bin".as_ref());
        assert_eq!(options.env["PATH"], "/usr/bin:/bin:/nonexistent/varco/.local/bin");

        // An existing PATH is inherited verbatim from the parent.
        options.env.clear();
        user_tools(&mut options, "/nonexistent/varco/.local/bin:/usr/bin".as_ref());
        assert!(options.env.is_empty());
    }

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

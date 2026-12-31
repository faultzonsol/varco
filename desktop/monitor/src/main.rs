//! What the computer is doing, and a way to end what should not go on.
mod sample;
mod view;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;
use sample::{EVERY, Order, Row, Sample, Sampler};
use std::time::{Duration, Instant};
use varco_metrics::{History, pct};
use varco_ui::titlebar;

const TITLE: &str = "Monitor";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Gauge {
    Cpu,
    Memory,
    Network,
    Disk,
}

/// The end of a program goes in two steps: it is asked first, and forced only if it stays.
enum Ending {
    Asking(Row),
    Waiting(Row, Instant),
    Stuck(Row),
}

struct Monitor {
    sample: Sample,
    history: History,
    open: Option<Gauge>,
    query: Entity<InputState>,
    filter: String,
    rows: Vec<Row>,
    apps: bool,
    order: Order,
    reverse: bool,
    /// The first process of the row, which names it from one sample to the next.
    selected: Option<(u32, u64)>,
    ending: Option<Ending>,
    notice: Option<String>,
    paused: bool,
    hovered: bool,
    list: UniformListScrollHandle,
    focus: FocusHandle,
}

impl Monitor {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Search by name or PID"));
        cx.subscribe(&query, |this, query, event, cx| {
            if matches!(event, InputEvent::Change) {
                this.filter = query.read(cx).value().to_string();
                this.arrange(false);
                cx.notify();
            }
        })
        .detach();
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let mut sampler = Sampler::new();
            // Use of the processor is measured between two readings.
            std::thread::sleep(Duration::from_millis(400));
            while tx.send_blocking(sampler.take()).is_ok() {
                std::thread::sleep(EVERY);
            }
        });
        cx.spawn(async move |this, cx| {
            while let Ok(sample) = rx.recv().await {
                if this.update(cx, |this, cx| this.receive(sample, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        Self {
            sample: Sample::default(),
            history: History::default(),
            open: None,
            query,
            filter: String::new(),
            rows: Vec::new(),
            apps: true,
            order: Order::default(),
            reverse: false,
            selected: None,
            ending: None,
            notice: None,
            paused: false,
            hovered: false,
            list: UniformListScrollHandle::new(),
            focus,
        }
    }

    fn receive(&mut self, sample: Sample, cx: &mut Context<Self>) {
        self.watch(&sample, cx);
        if self.paused {
            return;
        }
        let h = &mut self.history;
        h.cpu.push(sample.cpu);
        h.mem.push(pct(sample.used, sample.total));
        h.rx.push(sample.received as f32);
        h.tx.push(sample.sent as f32);
        h.read.push(sample.read as f32);
        h.write.push(sample.written as f32);
        self.sample = sample;
        self.arrange(self.hovered);
        cx.notify();
    }

    /// Whether what was asked to end has ended.
    fn watch(&mut self, sample: &Sample, cx: &mut Context<Self>) {
        let (Some(Ending::Waiting(row, _)) | Some(Ending::Stuck(row))) = &self.ending else { return };
        let left = sample.processes.iter().any(|p| row.pids.contains(&p.pids[0]));
        if !left {
            self.notice = Some(format!("{} has ended.", row.name));
            self.ending = None;
        } else if let Some(Ending::Waiting(row, since)) = &self.ending && since.elapsed() > Duration::from_secs(4) {
            self.ending = Some(Ending::Stuck(row.clone()));
        }
        cx.notify();
    }

    /// `hold`: the rows stay where they are.
    fn arrange(&mut self, hold: bool) {
        let all = if self.apps { sample::apps(&self.sample.processes) } else { self.sample.processes.clone() };
        let mut rows: Vec<Row> = all.into_iter().filter(|r| sample::matches(r, &self.filter)).collect();
        sample::sort(&mut rows, self.order, self.reverse);
        if hold {
            sample::hold(&mut rows, &self.rows);
        }
        self.rows = rows;
    }

    fn sort_by(&mut self, order: Order, cx: &mut Context<Self>) {
        self.reverse = self.order == order && !self.reverse;
        self.order = order;
        self.arrange(false);
        cx.notify();
    }

    fn group(&mut self, apps: bool, cx: &mut Context<Self>) {
        self.apps = apps;
        self.arrange(false);
        cx.notify();
    }

    fn row(&self) -> Option<(usize, &Row)> {
        let selected = self.selected?;
        self.rows.iter().enumerate().find(|(_, r)| r.pids.contains(&selected))
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        if self.rows.is_empty() {
            return;
        }
        let at = self.row().map(|(i, _)| i);
        let next = at.map_or(0, |i| i.saturating_add_signed(by).min(self.rows.len() - 1));
        self.selected = Some(self.rows[next].pids[0]);
        self.list.scroll_to_item(next, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn ask_end(&mut self, cx: &mut Context<Self>) {
        if let Some((_, row)) = self.row() {
            if row.mine {
                self.ending = Some(Ending::Asking(row.clone()));
            } else {
                self.notice = Some(format!("{} belongs to {}. Only that user can end it.", row.name, if row.user.is_empty() { "the system" } else { &row.user }));
            }
            cx.notify();
        }
    }

    fn end(&mut self, force: bool, cx: &mut Context<Self>) {
        let Some(Ending::Asking(row) | Ending::Stuck(row)) = self.ending.take() else { return };
        self.notice = None;
        let pids = row.pids.clone();
        self.ending = Some(Ending::Waiting(row, Instant::now()));
        let job = cx.background_executor().spawn(async move { sample::end(&pids, force) });
        cx.spawn(async move |this, cx| {
            let refused = job.await;
            let _ = this.update(cx, |this, cx| {
                if refused > 0 && let Some(Ending::Waiting(row, _)) = this.ending.take() {
                    this.notice = Some(format!("The system did not allow ending {}.", row.name));
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if varco_ui::menu::is_open(window, cx) { return }
        let key = event.keystroke.key.as_str();
        let m = event.keystroke.modifiers;
        let writing = self.query.read(cx).focus_handle(cx).is_focused(window);
        match key {
            "escape" if matches!(self.ending, Some(Ending::Asking(_) | Ending::Stuck(_))) => self.ending = None,
            "enter" if matches!(self.ending, Some(Ending::Asking(_))) => self.end(false, cx),
            "enter" if matches!(self.ending, Some(Ending::Stuck(_))) => self.end(true, cx),
            "escape" if writing => {
                self.query.update(cx, |q, cx| q.set_value("", window, cx));
                self.filter.clear();
                self.arrange(false);
                self.focus.focus(window, cx);
            }
            "escape" if self.selected.is_some() => self.selected = None,
            "escape" => self.open = None,
            "f" if m.control => self.query.update(cx, |q, cx| q.focus(window, cx)),
            "down" => self.step(1, cx),
            "up" => self.step(-1, cx),
            "pagedown" => self.step(10, cx),
            "pageup" => self.step(-10, cx),
            "delete" if !writing => self.ask_end(cx),
            "space" if self.focus.is_focused(window) => self.paused = !self.paused,
            "1" if m.control => self.group(true, cx),
            "2" if m.control => self.group(false, cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
}

fn main() {
    varco_ui::run(|cx| {
        let options = WindowOptions {
            app_id: Some("varco-monitor".into()),
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(860.), px(640.)), cx))),
            window_min_size: Some(size(px(520.), px(420.))),
            ..titlebar::options(TITLE)
        };
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        open_window(options, cx, |window, cx| {
            window.set_window_title(TITLE);
            cx.new(|cx| {
                cx.observe_window_appearance(window, |_, _, cx| cx.notify()).detach();
                Monitor::new(window, cx)
            })
        })
        .expect("open monitor");
        cx.activate(true);
    });
}

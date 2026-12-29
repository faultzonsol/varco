//! Read-only local monitor. The sampler owns sysinfo and never runs on a frame.
use gpui_kit::{
    component::input::{InputEvent, InputState},
    *,
};
use std::time::Duration;
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
use varco_metrics::{Series, bytes, duration, pct};
use varco_ui::{
    controls::{button, field},
    theme::{self, Palette},
    titlebar,
};

const TITLE: &str = "Varco Monitor";

struct Process {
    pid: u32,
    name: String,
    cpu: f32,
    ram: u64,
}

#[derive(Default)]
struct Sample {
    cpu: f32,
    used: u64,
    total: u64,
    uptime: u64,
    procs: Vec<Process>,
}

impl Sample {
    fn take(system: &mut System) -> Self {
        system.refresh_memory();
        system.refresh_cpu_usage();
        system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            ProcessRefreshKind::new().with_cpu().with_memory(),
        );
        let procs = system
            .processes()
            .iter()
            .map(|(pid, p)| Process {
                pid: pid.as_u32(),
                name: p.name().to_string_lossy().into_owned(),
                cpu: p.cpu_usage(),
                ram: p.memory(),
            })
            .collect();
        Self {
            cpu: system.global_cpu_usage(),
            used: system.used_memory(),
            total: system.total_memory(),
            uptime: System::uptime(),
            procs,
        }
    }
}

struct Monitor {
    sample: Sample,
    cpu: Series,
    ram: Series,
    query: Entity<InputState>,
    rows: Vec<usize>,
    by_ram: bool,
    paused: bool,
    _poll: Task<()>,
}

impl Monitor {
    fn new(w: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| InputState::new(w, cx).placeholder("Process name or PID"));
        cx.subscribe(&query, |this, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                this.sort(cx)
            }
        })
        .detach();
        let poll = cx.spawn(async move |this, cx| {
            let mut system = System::new();
            loop {
                if this.update(cx, |this, _| !this.paused).unwrap_or(false) {
                    let (sys, sample) = cx
                        .background_executor()
                        .spawn(async move {
                            let sample = Sample::take(&mut system);
                            (system, sample)
                        })
                        .await;
                    system = sys;
                    if this
                        .update(cx, |this, cx| {
                            if !this.paused {
                                this.cpu.push(sample.cpu);
                                this.ram.push(pct(sample.used, sample.total));
                                this.sample = sample;
                                this.sort(cx);
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
                cx.background_executor().timer(Duration::from_secs(2)).await;
            }
        });
        Self {
            sample: Sample::default(),
            cpu: Series::default(),
            ram: Series::default(),
            query,
            rows: vec![],
            by_ram: false,
            paused: false,
            _poll: poll,
        }
    }

    fn sort(&mut self, cx: &mut Context<Self>) {
        let q = self.query.read(cx).value().trim().to_lowercase();
        let procs = &self.sample.procs;
        self.rows = procs
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                q.is_empty() || r.name.to_lowercase().contains(&q) || r.pid.to_string() == q
            })
            .map(|(i, _)| i)
            .collect();
        self.rows.sort_by(|&i, &j| {
            let (a, b) = (&procs[i], &procs[j]);
            (if self.by_ram {
                b.ram.cmp(&a.ram)
            } else {
                b.cpu.total_cmp(&a.cpu)
            })
            .then(a.pid.cmp(&b.pid))
        });
        cx.notify();
    }
}

fn graph(label: String, history: &Series, color: Hsla, p: Palette) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .p(px(12.))
        .rounded(px(10.))
        .bg(p.card)
        .child(
            div()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .child(label),
        )
        .child(
            div()
                .flex()
                .h(px(50.))
                .items_end()
                .justify_end()
                .overflow_hidden()
                .gap(px(1.))
                .children(history.values().into_iter().map(|value| {
                    div()
                        .w(px(4.))
                        .h(px((value * 0.46).clamp(2., 46.)))
                        .bg(color)
                })),
        )
}

impl Render for Monitor {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::system(w.appearance());
        theme::apply(&p, cx);
        let sample = &self.sample;
        let list = uniform_list(
            "procs",
            self.rows.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, _| {
                range
                    .map(|i| {
                        let r = &this.sample.procs[this.rows[i]];
                        div()
                            .flex()
                            .h(px(34.))
                            .items_center()
                            .px(px(12.))
                            .border_b_1()
                            .border_color(p.line)
                            .child(div().min_w_0().flex_1().truncate().child(r.name.clone()))
                            .child(
                                div()
                                    .w(px(70.))
                                    .text_right()
                                    .text_color(p.muted)
                                    .child(r.pid.to_string()),
                            )
                            .child(
                                div()
                                    .w(px(94.))
                                    .text_right()
                                    .child(format!("{:.1}%", r.cpu)),
                            )
                            .child(div().w(px(106.)).text_right().child(bytes(r.ram as f64)))
                    })
                    .collect()
            }),
        )
        .size_full();
        let bar = titlebar::visible(w).then(|| titlebar::bar(w, cx, &p, "monitor", TITLE, None));
        let order = |name: &'static str, ram: bool| {
            button(name, name, ram == self.by_ram, &p).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.by_ram = ram;
                    this.sort(cx)
                },
            ))
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(p.page)
            .text_color(p.text)
            .font_family(varco_ui::assets::FONT)
            .text_size(px(14.))
            .children(bar)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .p(px(14.))
                    .gap(px(12.))
                    .child(
                        div()
                            .flex()
                            .gap(px(12.))
                            .child(graph(
                                format!("CPU    {:.1}%", sample.cpu),
                                &self.cpu,
                                p.accent,
                                p,
                            ))
                            .child(graph(
                                format!(
                                    "Memory    {} / {}",
                                    bytes(sample.used as f64),
                                    bytes(sample.total as f64)
                                ),
                                &self.ram,
                                p.success,
                                p,
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                field(&self.query, Some("search"), false, &p)
                                    .flex_1()
                                    .min_w_0(),
                            )
                            .child(
                                button(
                                    "pause",
                                    if self.paused { "Resume" } else { "Pause" },
                                    false,
                                    &p,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.paused = !this.paused;
                                        cx.notify()
                                    },
                                )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .px(px(12.))
                            .gap(px(12.))
                            .text_color(p.muted)
                            .child(div().flex_1().truncate().child(format!(
                                "{} processes   ·   Up {}",
                                self.rows.len(),
                                duration(sample.uptime as f64)
                            )))
                            .child("PID")
                            .child(order("CPU", false).w(px(82.)))
                            .child(order("Memory", true).w(px(94.))),
                    )
                    .child(div().flex_1().min_h_0().bg(p.card).child(list)),
            )
            .children(titlebar::resize_handles(w))
    }
}

fn main() {
    varco_ui::run(|cx| {
        let options = WindowOptions {
            app_id: Some("varco-monitor".into()),
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(780.), px(584.)),
                cx,
            ))),
            window_min_size: Some(size(px(490.), px(340.))),
            ..titlebar::options(TITLE)
        };
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        open_window(options, cx, |w, cx| {
            w.set_window_title(TITLE);
            cx.new(|cx| {
                cx.observe_window_appearance(w, |_, _, cx| cx.notify())
                    .detach();
                Monitor::new(w, cx)
            })
        })
        .expect("open monitor");
        cx.activate(true);
    });
}

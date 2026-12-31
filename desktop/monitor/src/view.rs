use super::{Ending, Gauge, Monitor, Order};
use crate::sample::Row;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_metrics::{HISTORY, bytes, duration, pct, rate};
use varco_ui::{
    controls::{button, danger, dialog, foot, foot_action, icon, reachable, side, side_over, spinner, tabs, tip, tool, tool_on},
    menu,
    theme::{self, Palette, size as sizes},
    titlebar,
};

/// The line of the last three minutes. The newest is on the right, also before there are three minutes of it.
fn chart(lines: Vec<(Vec<f32>, Hsla)>, top: f32, over: usize) -> impl IntoElement + use<> {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let step = bounds.size.width / (over - 1) as f32;
            for (values, color) in &lines {
                let values = &values[values.len().saturating_sub(over)..];
                if values.len() < 2 {
                    continue;
                }
                let from = over - values.len();
                let place = |i: usize, value: f32| {
                    let share = (value / top).clamp(0., 1.);
                    point(bounds.left() + step * (from + i) as f32, bounds.bottom() - px(1.) - (bounds.size.height - px(2.)) * share)
                };
                let mut line = PathBuilder::stroke(px(1.5));
                let mut area = PathBuilder::fill();
                area.move_to(point(bounds.left() + step * from as f32, bounds.bottom()));
                for (i, value) in values.iter().enumerate() {
                    let at = place(i, *value);
                    if i == 0 { line.move_to(at) } else { line.line_to(at) }
                    area.line_to(at);
                }
                area.line_to(point(bounds.right(), bounds.bottom()));
                area.close();
                if let Ok(area) = area.build() {
                    window.paint_path(area, color.opacity(0.13));
                }
                if let Ok(line) = line.build() {
                    window.paint_path(line, *color);
                }
            }
        },
    )
    .size_full()
}

/// The top of a graph without a natural one: a round number over all it shows.
fn ceiling(series: &[&[f32]]) -> f32 {
    let most = series.iter().flat_map(|s| s.iter().copied()).fold(64. * 1024., f32::max);
    let unit = 1024f32.powf((most.ln() / 1024f32.ln()).floor());
    [1., 2., 5., 10., 20., 50., 100., 200., 500., 1024.].into_iter().map(|n| n * unit).find(|n| *n >= most).unwrap_or(most)
}

fn share(value: f32) -> String {
    if value < 10. { format!("{value:.1}%") } else { format!("{value:.0}%") }
}

/// The small graphs show the last minute, so that they have something to show soon.
const LAST: usize = 30;
/// The width of the names of the columns, and of what is under them.
const PID: f32 = 84.;
const CPU: f32 = 100.;
const MEMORY: f32 = 110.;

impl Monitor {
    /// What comes and goes, together: the column shows one number for each.
    fn both(a: Vec<f32>, b: Vec<f32>) -> Vec<f32> {
        a.into_iter().zip(b).map(|(a, b)| a + b).collect()
    }

    fn gauge(&self, gauge: Gauge, p: &Palette, cx: &Context<Self>) -> impl IntoElement + use<> {
        let (s, h) = (&self.sample, &self.history);
        let (name, value, line) = match gauge {
            Gauge::Cpu => ("Processor", share(s.cpu), h.cpu.values()),
            Gauge::Memory => ("Memory", bytes(s.used as f64), h.mem.values()),
            Gauge::Network => ("Network", rate(s.received + s.sent), Self::both(h.rx.values(), h.tx.values())),
            Gauge::Disk => ("Disk", rate(s.read + s.written), Self::both(h.read.values(), h.write.values())),
        };
        let top = if matches!(gauge, Gauge::Cpu | Gauge::Memory) { 100. } else { ceiling(&[&line]) };
        let open = self.open == Some(gauge);
        let hover = p.hover;
        reachable(div().id(name), p)
            .role(Role::Button)
            .aria_label(format!("{name}: {value}"))
            .aria_toggled(if open { Toggled::True } else { Toggled::False })
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(52.))
            .px(px(10.))
            .rounded(px(sizes::RADIUS))
            .map(|el| if open { el.bg(p.selected) } else { el.hover(move |el| el.bg(hover)) })
            .tooltip(tip(if open { "Hide the graph" } else { "Show the graph" }))
            .child(
                div().flex().flex_col().flex_1().min_w_0()
                    .child(div().text_size(px(sizes::SMALL)).line_height(px(16.)).text_color(p.muted).child(name))
                    .child(div().line_height(px(18.)).font_weight(FontWeight::MEDIUM).truncate().child(value)),
            )
            .child(div().flex_none().w(px(64.)).h(px(26.)).child(chart(vec![(line, if open { p.accent } else { p.faint })], top, LAST)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open = (this.open != Some(gauge)).then_some(gauge);
                this.side = false;
                cx.notify();
            }))
    }

    /// The column of the four, and under them what the computer is doing as a whole.
    fn places(&self, p: &Palette, cx: &Context<Self>) -> Div {
        let state = format!("{} processes, on for {}", self.sample.processes.len(), duration(self.sample.uptime as f64));
        side(p).w(px(216.))
            .child(self.gauge(Gauge::Cpu, p, cx))
            .child(self.gauge(Gauge::Memory, p, cx))
            .child(self.gauge(Gauge::Network, p, cx))
            .child(self.gauge(Gauge::Disk, p, cx))
            .child(div().flex_1())
            .child(div().flex_none().px(px(10.)).pb(px(4.)).text_size(px(sizes::SMALL)).text_color(p.muted).child(state))
    }

    /// The graph of one of them over the list, and what it is made of.
    fn details(&self, gauge: Gauge, p: &Palette) -> Div {
        let (s, h) = (&self.sample, &self.history);
        let other = p.muted;
        let (lines, top) = match gauge {
            Gauge::Cpu => (vec![(h.cpu.values(), p.accent)], 100.),
            Gauge::Memory => (vec![(h.mem.values(), p.accent)], 100.),
            Gauge::Network | Gauge::Disk => {
                let (a, b) = if gauge == Gauge::Network { (h.rx.values(), h.tx.values()) } else { (h.read.values(), h.write.values()) };
                let top = ceiling(&[&a, &b]);
                (vec![(b, other), (a, p.accent)], top)
            }
        };
        let key = |color: Hsla, name: &'static str, value: f64| {
            div().flex().flex_none().items_center().gap(px(6.))
                .child(div().size(px(6.)).flex_none().rounded_full().bg(color))
                .child(name).child(div().text_color(p.text).child(rate(value)))
        };
        let bar = |name: String, value: f32, more: String, ink: Hsla| {
            div().flex().flex_col().flex_1().min_w(px(150.)).gap(px(6.))
                .child(div().flex().gap(px(8.)).child(div().flex_1().min_w_0().truncate().child(name)).child(div().flex_none().text_color(ink).child(more)))
                .child(div().h(px(4.)).rounded_full().bg(p.selected).child(div().h_full().rounded_full().bg(p.accent).w(relative((value / 100.).clamp(0., 1.)))))
        };
        let over = div().flex().flex_1().min_w_0().gap(px(16.));
        let over = match gauge {
            Gauge::Cpu => over.child(div().min_w_0().truncate().child([format!("{} cores", s.cores.len()), "last 3 minutes".into(), s.processor.clone()].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" · "))),
            Gauge::Memory => over.child(format!("{} of {} · last 3 minutes", bytes(s.used as f64), bytes(s.total as f64))),
            Gauge::Network => over.child(key(p.accent, "Received", s.received)).child(key(other, "Sent", s.sent)),
            Gauge::Disk => over.child(key(p.accent, "Read", s.read)).child(key(other, "Written", s.written)),
        };
        let under = match gauge {
            // A core each, filled from the bottom.
            Gauge::Cpu => Some(div().flex().h(px(34.)).gap(px(if s.cores.len() > 24 { 2. } else { 4. })).children(s.cores.iter().map(|used| {
                div().flex().flex_col().justify_end().flex_1().min_w(px(1.)).h_full().rounded(px(3.)).overflow_hidden().bg(p.field)
                    .child(div().w_full().h(relative((used / 100.).clamp(0.03, 1.))).bg(p.accent.opacity(0.78)))
            }))),
            Gauge::Memory => (s.swap_total > 0).then(|| div().flex().child(bar("Swap".into(), pct(s.swap_used, s.swap_total), format!("{} of {}", bytes(s.swap_used as f64), bytes(s.swap_total as f64)), p.muted))),
            Gauge::Network => None,
            Gauge::Disk => (!s.volumes.is_empty()).then(|| div().flex().flex_wrap().gap_x(px(20.)).gap_y(px(8.)).children(s.volumes.iter().take(6).map(|v| {
                let used = pct(v.used, v.total);
                let name = if v.place == "/" { "System".into() } else { v.place.clone() };
                bar(name, used, format!("{} free", bytes(v.total.saturating_sub(v.used) as f64)), if used > 90. { p.danger } else { p.muted })
            }))),
        };
        let most = match gauge {
            Gauge::Cpu | Gauge::Memory => "100%".into(),
            _ => rate(top as f64),
        };
        div().flex().flex_col().flex_none().px(px(20.)).pb(px(8.)).text_size(px(sizes::SMALL)).text_color(p.muted)
            .child(div().flex().items_center().gap(px(16.)).h(px(24.)).child(over).child(div().flex_none().child(most)))
            .child(div().h(px(105.)).border_t_1().border_color(p.line).child(chart(lines, top, HISTORY)))
            .children(under.map(|el| el.mt(px(10.))))
    }

    fn selection(&self, row: &Row, p: &Palette, cx: &Context<Self>) -> Div {
        let several = row.pids.len() > 1;
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let mut facts = vec![if several { format!("{} processes", row.pids.len()) } else { format!("PID {}", row.pids[0].0) }];
        if !row.user.is_empty() {
            facts.push(row.user.to_string());
        }
        let age = now.saturating_sub(row.began());
        facts.push(if age < 60 { "started just now".into() } else { format!("running for {}", duration(age as f64)) });
        let command = row.command.split_whitespace().collect::<Vec<_>>().join(" ");
        div().flex().flex_none().items_center().gap(px(4.)).h(px(52.)).pl(px(20.)).pr(px(8.)).border_t_1().border_color(p.line)
            .child(div().id("facts").flex().flex_1().min_w_0().items_baseline().gap(px(8.))
                .when(!command.is_empty(), |el| el.tooltip(tip(command)))
                .child(div().flex_none().max_w(relative(0.5)).truncate().font_weight(FontWeight::MEDIUM).child(row.name.to_string()))
                .child(div().min_w_0().truncate().text_color(p.muted).child(facts.join(" · "))))
            .when(!row.command.is_empty(), |el| el.child(tool("copy-command", "copy", "Copy the command  Ctrl+C", true, p).on_click(cx.listener(|this, _, _, cx| this.copy_command(cx)))))
            .map(|el| if row.mine {
                el.child(danger("end", "End…", p).tooltip(tip("End it  Delete")).on_click(cx.listener(|this, _, _, cx| this.ask_end(cx))))
            } else {
                el.child(div().flex_none().px(px(12.)).text_size(px(sizes::SMALL)).text_color(p.muted).child("Not yours to end"))
            })
    }

    /// Of the right click on a line of the list.
    fn menu(&self, row: &Row, cx: &Context<Self>) -> Vec<Option<menu::Row>> {
        let act = |act: fn(&mut Self, &mut Context<Self>)| {
            let view = cx.entity();
            move |_: &mut Window, cx: &mut App| view.update(cx, act)
        };
        vec![
            Some(menu::row("copy", "Copy the command", "Ctrl+C", act(Self::copy_command)).off(row.command.is_empty())),
            None,
            Some(menu::row("circle-x", "End…", "Delete", act(Self::ask_end)).danger().off(!row.mine)),
        ]
    }

    fn ask(&self, row: &Row, stuck: bool, p: &Palette, cx: &Context<Self>) -> Div {
        let question = if stuck { format!("{} is not answering", row.name) } else { format!("End {}?", row.name) };
        let detail = if row.holds_session() {
            "It is part of the desktop. Your session and every open program may close with it."
        } else if stuck {
            "Force it to end? What it has not saved is lost."
        } else if row.pids.len() > 1 {
            "All of its processes are asked to end. What it has not saved may be lost."
        } else {
            "It is asked to end. What it has not saved may be lost."
        };
        dialog(question, detail, None, [
            button("keep", if stuck { "Keep waiting" } else { "Cancel" }, false, p).on_click(cx.listener(|this, _, _, cx| {
                this.ending = None;
                cx.notify();
            })),
            danger("confirm", if stuck { "Force to end" } else { "End" }, p).on_click(cx.listener(move |this, _, _, cx| this.end(stuck, cx))),
        ], p)
    }

    fn list(&self, narrow: bool, p: Palette, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let few = self.rows.len();
        let pid = !self.apps && !narrow;
        uniform_list(
            "processes",
            few,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter_map(|i| {
                        let row = this.rows.get(i)?;
                        let id = row.pids[0];
                        let selected = this.selected.is_some_and(|s| row.pids.contains(&s));
                        let number = |text: String, w: f32| div().flex_none().w(px(w)).text_right().child(text);
                        Some(
                            div().w_full().px(px(8.)).child(
                                div()
                                    .id(("row", id.0 as usize))
                                    .flex()
                                    .h(px(sizes::ROW))
                                    .items_center()
                                    .px(px(12.))
                                    .rounded(px(sizes::RADIUS))
                                    .map(|el| if selected { el.bg(p.selected) } else { el.hover(move |el| el.bg(p.hover)) })
                                    .child(
                                        div().flex().flex_1().min_w_0().gap(px(6.)).items_center()
                                            .child(div().truncate().child(row.name.to_string()))
                                            .when(row.pids.len() > 1, |el| el.child(div().flex_none().text_color(p.muted).child(row.pids.len().to_string()))),
                                    )
                                    .when(pid, |el| el.child(number(id.0.to_string(), PID).text_color(p.muted)))
                                    .child(number(share(row.cpu), CPU))
                                    .child(number(bytes(row.memory as f64), MEMORY))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.focus.focus(window, cx);
                                        this.selected = if this.selected == Some(id) { None } else { Some(id) };
                                        cx.notify();
                                    }))
                                    .on_mouse_down(MouseButton::Right, cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                                        this.focus.focus(window, cx);
                                        this.selected = Some(id);
                                        cx.notify();
                                        if let Some((_, row)) = this.row() {
                                            menu::show(this.menu(row, cx), event.position, window, cx);
                                        }
                                    })),
                            ),
                        )
                    })
                    .collect()
            }),
        )
        .track_scroll(&self.list)
        .size_full()
    }

    fn message(&self, p: &Palette, cx: &Context<Self>) -> Option<Div> {
        if let Some(Ending::Waiting(row, _)) = &self.ending {
            return Some(foot(format!("Waiting for {} to end…", row.name), [], p));
        }
        let notice = self.notice.clone()?;
        Some(foot(notice, [foot_action("dismiss", "Dismiss", p).on_click(cx.listener(|this, _, _, cx| {
            this.notice = None;
            cx.notify();
        }))], p))
    }
}

impl Render for Monitor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::system(window.appearance());
        theme::apply(&p, cx);
        let wide = titlebar::content_bounds(window).size.width;
        let (folded, narrow) = (wide < px(640.), wide < px(520.));
        let list = self.list(narrow, p, cx);
        let view = cx.weak_entity();
        let bar = titlebar::bar("bar", window, cx)
            // In line with the names in the list.
            .when(!folded, |el| el.pl(px(12.)))
            .when(folded, |el| el.child(tool_on("gauges", "panel-left", "Processor, memory, network, disk", self.side, &p).on_click(cx.listener(|this, _, _, cx| {
                this.side = !this.side;
                cx.notify();
            }))))
            .map(|el| if self.searching {
                el.child(titlebar::search(&self.query, "", window, cx, &p, cx.listener(|this, _, window, cx| this.close_search(window, cx))))
            } else {
                el.child(tabs("which", &[("", "Programs"), ("", "Processes")], usize::from(!self.apps), &p, move |i, _, cx| {
                    let _ = view.update(cx, |this, cx| this.group(i == 0, cx));
                }))
                .child(div().flex_1())
                .child(tool("search", "search", "Search  Ctrl+F", true, &p).on_click(cx.listener(|this, _, window, cx| this.search(window, cx))))
            })
            .child(tool_on("pause", if self.paused { "play" } else { "pause" }, if self.paused { "Go on  Space" } else { "Stop the numbers  Space" }, self.paused, &p).on_click(cx.listener(|this, _, _, cx| {
                this.paused = !this.paused;
                cx.notify();
            })))
            .children(titlebar::captions(window, &p, |_, window, _| window.remove_window()));
        let head = |id: &'static str, label: &'static str, order: Order, hint: &'static str| {
            let on = self.order == order;
            // The largest first for numbers, the alphabet for names.
            let down = matches!(order, Order::Cpu | Order::Memory) != self.reverse;
            reachable(div().id(id), &p).role(Role::Button).aria_label(hint).flex().items_center().gap(px(3.)).h(px(24.)).rounded(px(4.)).tooltip(tip(hint))
                .when(on, |el| el.text_color(p.text))
                .child(label)
                .when(on, |el| el.child(icon(if down { "arrow-down" } else { "arrow-up" }, 12., p.text)))
                .on_click(cx.listener(move |this, _, _, cx| this.sort_by(order, cx)))
        };
        let column = |w: f32| div().flex().flex_none().justify_end().w(px(w));
        let empty = self.rows.is_empty();
        let waiting = self.sample.total == 0;
        let content = div().relative().flex().flex_col().flex_1().min_w_0().h_full()
            .child(bar)
            .children(self.open.map(|gauge| self.details(gauge, &p)))
            .child(div().flex().flex_none().items_center().h(px(28.)).px(px(20.)).text_size(px(sizes::SMALL)).text_color(p.muted)
                .child(div().flex().flex_1().child(head("by-name", "Name", Order::Name, "Sort by name")))
                .when(!self.apps && !narrow, |el| el.child(column(PID).child(head("by-pid", "PID", Order::Pid, "Sort by number"))))
                .child(column(CPU).child(head("by-cpu", "Processor", Order::Cpu, "Sort by share of the processor")))
                .child(column(MEMORY).child(head("by-memory", "Memory", Order::Memory, "Sort by memory"))))
            .child(div().id("rows").relative().flex_1().min_h_0()
                .on_hover(cx.listener(|this, over: &bool, _, _| this.hovered = *over))
                .map(|el| if !empty {
                    el.child(list)
                } else if waiting {
                    el.flex().items_center().justify_center().child(spinner("reading", 20., p.muted))
                } else {
                    el.child(varco_ui::controls::empty("search", "Nothing found", "Nothing with this name or number is running.", &p))
                })
                .children(self.message(&p, cx)))
            .children(self.row().map(|(_, row)| self.selection(row, &p, cx)));
        div()
            .id("monitor")
            .relative()
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::key))
            .size_full()
            .flex()
            .bg(p.page)
            .text_color(p.text)
            .font_family(varco_ui::assets::FONT)
            .text_size(px(sizes::TEXT))
            .when(!folded, |el| el.child(self.places(&p, cx)))
            .child(content)
            .when(folded && self.side, |el| {
                let view = cx.weak_entity();
                el.child(side_over(self.places(&p, cx), &p, move |_, cx| {
                    let _ = view.update(cx, |this, cx| {
                        this.side = false;
                        cx.notify();
                    });
                }))
            })
            .children(match &self.ending {
                Some(Ending::Asking(row)) => Some(self.ask(row, false, &p, cx)),
                Some(Ending::Stuck(row)) => Some(self.ask(row, true, &p, cx)),
                _ => None,
            })
            .children(titlebar::frame(window, cx, &p))
    }
}

#[cfg(test)]
mod tests {
    use super::ceiling;

    #[test]
    fn a_graph_without_a_limit_gets_a_round_one() {
        assert_eq!(ceiling(&[&[]]), 100. * 1024.);
        assert_eq!(ceiling(&[&[3. * 1024. * 1024.]]), 5. * 1024. * 1024.);
        assert_eq!(ceiling(&[&[3. * 1024. * 1024.], &[900. * 1024. * 1024.]]), 1024. * 1024. * 1024.);
    }
}

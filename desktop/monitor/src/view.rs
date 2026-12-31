use super::{Ending, Gauge, Monitor, Order, TITLE};
use crate::sample::Row;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_metrics::{HISTORY, Series, bytes, duration, pct, rate};
use varco_ui::{
    controls::{button, danger, field, icon, panel, reachable, tabs, small, spinner, tip},
    theme::{self, Palette},
    titlebar,
};

/// The line of the last three minutes. The newest is on the right, also before there are three minutes of it.
fn chart(series: &[(&Series, Hsla)], top: f32) -> impl IntoElement + use<> {
    let lines: Vec<(Vec<f32>, Hsla)> = series.iter().map(|(s, color)| (s.values(), *color)).collect();
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let step = bounds.size.width / (HISTORY - 1) as f32;
            for (values, color) in &lines {
                if values.len() < 2 {
                    continue;
                }
                let from = HISTORY - values.len();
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
fn ceiling(series: &[&Series]) -> f32 {
    let most = series.iter().map(|s| s.max()).fold(64. * 1024., f32::max);
    let unit = 1024f32.powf((most.ln() / 1024f32.ln()).floor());
    [1., 2., 5., 10., 20., 50., 100., 200., 500., 1024.].into_iter().map(|n| n * unit).find(|n| *n >= most).unwrap_or(most)
}

fn share(value: f32) -> String {
    if value < 10. { format!("{value:.1}%") } else { format!("{value:.0}%") }
}

impl Monitor {
    fn colors(gauge: Gauge, p: &Palette) -> (Hsla, Hsla) {
        match gauge {
            Gauge::Cpu => (p.accent, p.accent),
            Gauge::Memory => (p.success, p.success),
            Gauge::Network | Gauge::Disk => (p.accent, p.warning),
        }
    }

    fn graph(&self, gauge: Gauge, p: &Palette) -> (AnyElement, f32) {
        let (a, b) = Self::colors(gauge, p);
        let h = &self.history;
        let (series, top) = match gauge {
            Gauge::Cpu => (vec![(&h.cpu, a)], 100.),
            Gauge::Memory => (vec![(&h.mem, a)], 100.),
            Gauge::Network => (vec![(&h.rx, a), (&h.tx, b)], ceiling(&[&h.rx, &h.tx])),
            Gauge::Disk => (vec![(&h.read, a), (&h.write, b)], ceiling(&[&h.read, &h.write])),
        };
        (chart(&series, top).into_any_element(), top)
    }

    fn card(&self, gauge: Gauge, p: &Palette, cx: &Context<Self>) -> impl IntoElement + use<> {
        let s = &self.sample;
        let (name, value, more) = match gauge {
            Gauge::Cpu => ("Processor", share(s.cpu), format!("{} cores", s.cores.len())),
            Gauge::Memory => ("Memory", share(pct(s.used, s.total)), format!("{} of {}", bytes(s.used as f64), bytes(s.total as f64))),
            Gauge::Network => ("Network", rate(s.received), format!("{} sent", rate(s.sent))),
            Gauge::Disk => ("Disk", rate(s.read), format!("{} written", rate(s.written))),
        };
        let open = self.open == Some(gauge);
        let hover = p.hover;
        reachable(div().id(name), p)
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .rounded(px(12.))
            .border_1()
            .border_color(if open { p.accent } else { p.line })
            .bg(p.page)
            .overflow_hidden()
            .cursor_pointer()
            .when(!open, |el| el.hover(move |el| el.bg(hover)))
            .tooltip(tip(if open { "Hide details" } else { "Show details" }))
            .child(
                div().flex().flex_col().gap(px(2.)).px(px(14.)).pt(px(12.))
                    .child(div().text_size(px(12.)).text_color(p.muted).child(name))
                    .child(div().text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).truncate().child(value))
                    .child(div().text_size(px(12.)).text_color(p.muted).truncate().child(more)),
            )
            .child(div().h(px(36.)).mt(px(6.)).child(self.graph(gauge, p).0))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open = (this.open != Some(gauge)).then_some(gauge);
                cx.notify();
            }))
    }

    fn details(&self, gauge: Gauge, p: &Palette) -> Div {
        let s = &self.sample;
        let (graph, top) = self.graph(gauge, p);
        let (a, b) = Self::colors(gauge, p);
        let key = |color: Hsla, name: &'static str, value: String| {
            div().flex().items_center().gap(px(8.))
                .child(div().size(px(8.)).flex_none().rounded_full().bg(color))
                .child(div().flex_1().text_color(p.muted).child(name))
                .child(value)
        };
        let bar = |name: String, value: f32, more: String, color: Hsla| {
            div().flex().flex_col().gap(px(4.))
                .child(div().flex().gap(px(8.)).child(div().flex_1().min_w_0().truncate().text_color(p.muted).child(name)).child(more))
                .child(div().h(px(5.)).rounded_full().bg(p.selected).child(div().h_full().rounded_full().bg(color).w(relative((value / 100.).clamp(0., 1.)))))
        };
        let mut side = div().id("facts").flex().flex_col().gap(px(10.)).w(px(260.)).flex_none().h_full().overflow_y_scroll().text_size(px(13.));
        side = match gauge {
            Gauge::Cpu => side
                .when(!s.processor.is_empty(), |el| el.child(div().text_color(p.muted).child(s.processor.clone())))
                .child(div().flex().flex_wrap().gap(px(4.)).children(s.cores.iter().enumerate().map(|(i, used)| {
                    // A core each, filled from the bottom.
                    div().id(("core", i)).flex().flex_col().justify_end().w(px(22.)).h(px(44.)).rounded(px(4.)).overflow_hidden().bg(p.selected)
                        .child(div().w_full().h(relative((used / 100.).clamp(0.02, 1.))).bg(p.accent))
                }))),
            Gauge::Memory => side
                .child(bar("In use".into(), pct(s.used, s.total), format!("{} of {}", bytes(s.used as f64), bytes(s.total as f64)), a))
                .when(s.swap_total > 0, |el| el.child(bar("Swap".into(), pct(s.swap_used, s.swap_total), format!("{} of {}", bytes(s.swap_used as f64), bytes(s.swap_total as f64)), p.warning))),
            Gauge::Network => side.child(key(a, "Received", rate(s.received))).child(key(b, "Sent", rate(s.sent))),
            Gauge::Disk => side
                .child(key(a, "Read", rate(s.read)))
                .child(key(b, "Written", rate(s.written)))
                .children(s.volumes.iter().map(|v| {
                    let used = pct(v.used, v.total);
                    let name = if v.place == "/" { "System".into() } else { v.place.clone() };
                    bar(name, used, format!("{} free", bytes((v.total - v.used) as f64)), if used > 90. { p.danger } else { a })
                })),
        };
        let top = match gauge {
            Gauge::Cpu | Gauge::Memory => "100%".into(),
            _ => rate(top as f64),
        };
        let note = |text: String| div().text_size(px(11.)).text_color(p.muted).child(text);
        div().flex().flex_none().h(px(184.)).gap(px(20.)).p(px(16.)).rounded(px(12.)).border_1().border_color(p.line).bg(p.page)
            .child(div().flex().flex_col().flex_1().min_w_0().h_full().gap(px(4.))
                .child(note(top))
                .child(div().flex_1().min_h_0().border_y_1().border_color(p.line).child(graph))
                .child(div().flex().justify_between().child(note("3 minutes ago".into())).child(note("Now".into()))))
            .child(side)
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
        div().flex().flex_none().items_center().gap(px(14.)).px(px(16.)).py(px(12.)).border_t_1().border_color(p.line).bg(p.side)
            .child(div().flex().flex_col().flex_1().min_w_0().gap(px(3.))
                .child(div().flex().gap(px(10.)).items_baseline()
                    .child(div().flex_none().font_weight(FontWeight::SEMIBOLD).child(row.name.to_string()))
                    .child(div().min_w_0().truncate().text_size(px(12.)).text_color(p.muted).child(facts.join("  ·  "))))
                .child(div().id("command").text_size(px(12.)).text_color(p.muted).truncate().child(if row.command.is_empty() { "Part of the system".to_owned() } else { row.command.split_whitespace().collect::<Vec<_>>().join(" ") })))
            .when(!row.command.is_empty(), |el| {
                let command = row.command.to_string();
                el.child(small("copy-command", "copy", "Copy the command", p).on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(command.clone()))))
            })
            .map(|el| if row.mine {
                el.child(danger("end", "End…", p).on_click(cx.listener(|this, _, _, cx| this.ask_end(cx))))
            } else {
                el.child(div().flex_none().text_size(px(12.)).text_color(p.muted).child("Belongs to the system or another user"))
            })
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
        div().absolute().inset_0().flex().items_center().justify_center().bg(hsla(0., 0., 0., 0.32)).occlude().child(
            panel(p).w(px(380.)).p(px(20.)).gap(px(10.))
                .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(question))
                .child(div().text_color(p.muted).line_height(px(19.)).child(detail))
                .child(div().flex().justify_end().gap(px(8.)).pt(px(6.))
                    .child(button("keep", if stuck { "Keep waiting" } else { "Cancel" }, false, p).on_click(cx.listener(|this, _, _, cx| {
                        this.ending = None;
                        cx.notify();
                    })))
                    .child(danger("confirm", if stuck { "Force to end" } else { "End" }, p).on_click(cx.listener(move |this, _, _, cx| this.end(stuck, cx))))),
        )
    }

    fn list(&self, p: Palette, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let few = self.rows.len();
        let apps = self.apps;
        uniform_list(
            "processes",
            few,
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter_map(|i| {
                        let row = this.rows.get(i)?;
                        let id = row.pids[0];
                        let selected = this.selected.is_some_and(|s| row.pids.contains(&s));
                        let number = |text: String, w: f32, heat: f32| {
                            div().flex().flex_none().items_center().justify_end().w(px(w)).h_full().px(px(12.)).bg(p.accent.opacity((heat * 0.32).min(0.32))).child(text)
                        };
                        Some(
                            div()
                                .id(("row", id.0 as usize))
                                .w_full()
                                .flex()
                                .h(px(32.))
                                .items_center()
                                .pl(px(16.))
                                .when(selected, |el| el.bg(p.selected))
                                .when(!selected, |el| el.hover(move |el| el.bg(p.hover)))
                                .child(
                                    div().flex().flex_1().min_w_0().gap(px(8.)).items_center()
                                        .child(div().truncate().child(row.name.to_string()))
                                        .when(row.pids.len() > 1, |el| {
                                            el.child(div().flex_none().px(px(6.)).rounded_full().bg(p.selected).text_size(px(11.)).text_color(p.muted).child(row.pids.len().to_string()))
                                        }),
                                )
                                .when(!apps, |el| el.child(div().flex_none().w(px(84.)).px(px(12.)).text_right().text_color(p.muted).child(id.0.to_string())))
                                .child(number(share(row.cpu), 104., row.cpu / 50.))
                                .child(number(bytes(row.memory as f64), 112., pct(row.memory, this.sample.total) / 25.))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.focus.focus(window, cx);
                                    this.selected = if this.selected == Some(id) { None } else { Some(id) };
                                    this.notice = None;
                                    cx.notify();
                                })),
                        )
                    })
                    .collect()
            }),
        )
        .track_scroll(&self.list)
        .size_full()
    }
}

impl Render for Monitor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::system(window.appearance());
        theme::apply(&p, cx);
        let bar = titlebar::visible(window).then(|| titlebar::titled(window, cx, &p, TITLE, None, |_, window, _| window.remove_window()));
        let list = self.list(p, cx);
        let narrow = window.viewport_size().width < px(680.);
        let view = cx.weak_entity();
        let which = tabs("which", &[("", "Programs"), ("", "Processes")], usize::from(!self.apps), &p, move |i, _, cx| {
            let _ = view.update(cx, |this, cx| this.group(i == 0, cx));
        });
        let head = |id: &'static str, label: &'static str, order: Order, hint: &'static str| {
            let on = self.order == order;
            // The largest first for numbers, the alphabet for names.
            let down = matches!(order, Order::Cpu | Order::Memory) != self.reverse;
            reachable(div().id(id), &p).flex().items_center().gap(px(4.)).h_full().cursor_pointer().tooltip(tip(hint))
                .when(on, |el| el.text_color(p.text))
                .child(label)
                .when(on, |el| el.child(icon(if down { "chevron-down" } else { "chevron-up" }, 12., p.muted)))
                .on_click(cx.listener(move |this, _, _, cx| this.sort_by(order, cx)))
        };
        let focused = self.query.read(cx).focus_handle(cx).is_focused(window);
        let empty = self.rows.is_empty();
        let waiting = self.sample.total == 0;
        let searching = !self.filter.trim().is_empty();
        div()
            .id("monitor")
            .relative()
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::key))
            .size_full()
            .flex()
            .flex_col()
            .bg(p.page)
            .text_color(p.text)
            .font_family(varco_ui::assets::FONT)
            .text_size(px(13.5))
            .children(bar)
            .child(
                div().flex().flex_col().flex_1().min_h_0().p(px(16.)).gap(px(14.))
                    // Two by two when there is no room for four.
                    .child(div().flex().flex_none().flex_col().when(!narrow, |el| el.flex_row()).gap(px(12.))
                        .child(div().flex().flex_1().gap(px(12.)).child(self.card(Gauge::Cpu, &p, cx)).child(self.card(Gauge::Memory, &p, cx)))
                        .child(div().flex().flex_1().gap(px(12.)).child(self.card(Gauge::Network, &p, cx)).child(self.card(Gauge::Disk, &p, cx))))
                    .children(self.open.map(|gauge| self.details(gauge, &p)))
                    .child(div().flex().flex_none().items_center().gap(px(10.))
                        .child(which)
                        .child(field(&self.query, Some("search"), focused, &p).flex_1().min_w_0())
                        .child(button("pause", if self.paused { "Resume" } else { "Pause" }, self.paused, &p).tooltip(tip("Stop the numbers from changing (Space)")).on_click(cx.listener(|this, _, _, cx| {
                            this.paused = !this.paused;
                            cx.notify();
                        }))))
                    .child(div().flex().flex_col().flex_1().min_h_0().rounded(px(12.)).border_1().border_color(p.line).bg(p.page).overflow_hidden()
                        .child(div().flex().flex_none().items_center().h(px(34.)).pl(px(16.)).border_b_1().border_color(p.line).text_size(px(12.)).text_color(p.muted)
                            .child(div().flex_1().h_full().child(head("by-name", "Name", Order::Name, "Sort by name")))
                            .when(!self.apps, |el| el.child(div().flex().justify_end().w(px(84.)).px(px(12.)).h_full().child(head("by-pid", "PID", Order::Pid, "Sort by number"))))
                            .child(div().flex().justify_end().w(px(104.)).px(px(12.)).h_full().child(head("by-cpu", "Processor", Order::Cpu, "Share of the whole computer")))
                            .child(div().flex().justify_end().w(px(112.)).px(px(12.)).h_full().child(head("by-memory", "Memory", Order::Memory, "Sort by memory"))))
                        .child(div().id("rows").flex_1().min_h_0()
                            .on_hover(cx.listener(|this, over: &bool, _, _| this.hovered = *over))
                            .map(|el| if empty {
                                el.flex().items_center().justify_center().text_color(p.muted).map(|el| if waiting {
                                    el.child(spinner("reading", 20., p.accent))
                                } else if searching {
                                    el.child("Nothing with this name is running.")
                                } else {
                                    el
                                })
                            } else {
                                el.child(list)
                            }))
                        .children(self.row().map(|(_, row)| self.selection(row, &p, cx)))),
            )
            .child(
                div().flex().flex_none().items_center().gap(px(8.)).h(px(30.)).px(px(18.)).text_size(px(12.)).text_color(p.muted)
                    .map(|el| match (&self.ending, &self.notice) {
                        (Some(Ending::Waiting(row, _)), _) => el.child(spinner("ending", 13., p.accent)).child(format!("Waiting for {} to end…", row.name)),
                        (_, Some(notice)) => el.text_color(p.text).child(notice.clone()),
                        _ => el.child(format!("{} processes  ·  on for {}{}", self.sample.processes.len(), duration(self.sample.uptime as f64), if self.paused { "  ·  paused" } else { "" })),
                    }),
            )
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
    use super::{Series, ceiling};

    #[test]
    fn a_graph_without_a_limit_gets_a_round_one() {
        let mut series = Series::default();
        assert_eq!(ceiling(&[&series]), 100. * 1024.);
        series.push(3. * 1024. * 1024.);
        assert_eq!(ceiling(&[&series]), 5. * 1024. * 1024.);
        series.push(900. * 1024. * 1024.);
        assert_eq!(ceiling(&[&series]), 1024. * 1024. * 1024.);
    }
}

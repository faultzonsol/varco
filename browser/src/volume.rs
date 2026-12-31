//! Native Volume Booster controls for the current web tab.
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_extensions::volume::STANDARD;
use varco_view::api::Command;

use crate::address;
use crate::shell::{Panel, Shell, Tab};
use crate::store::store;
use crate::panels::CARD;
use crate::theme::size;
use crate::ui::{button, panel, rule, setting, small, switch, tabs, tip};

impl Tab {
    fn send_volume(&self, cx: &mut App) {
        if let Some(page) = self.page() {
            page.update(cx, |page, cx| {
                page.send(Command::Volume { tab: page.tab(), percent: self.boost.percent() }, cx);
            });
        }
    }
}

impl Shell {
    /// Whether the tab on screen has a volume to set.
    pub fn has_volume(&self, cx: &App) -> bool {
        cfg!(feature = "engine") && self.page().is_some() && store(cx).read(cx).settings.volume.enabled
    }

    pub fn disable_volume(&mut self, cx: &mut Context<Self>) {
        if self.panel == Some(Panel::Volume) {
            self.panel = None;
        }
        for tab in &mut self.tabs {
            if tab.boost.percent() != 100 || tab.boost.extreme() {
                tab.boost.reset();
                tab.send_volume(cx);
            }
        }
    }

    pub fn volume_on_navigation(&mut self, at: usize, url: &str, cx: &mut Context<Self>) {
        if !cfg!(feature = "engine") {
            return;
        }
        let site = if url.starts_with("https://") || url.starts_with("http://") {
            address::origin(url)
        } else {
            String::new()
        };
        let tab = &mut self.tabs[at];
        let before = tab.boost.percent();
        if at == self.active && self.panel == Some(Panel::Volume) && tab.boost.site() != Some(&site) {
            self.panel = None;
        }
        tab.boost.visit(site, &store(cx).read(cx).settings.volume, self.private);
        if before != tab.boost.percent() {
            tab.send_volume(cx);
        }
    }

    pub fn on_volume_slider(&mut self, _: Entity<SliderState>, event: &SliderEvent, cx: &mut Context<Self>) {
        if self.panel != Some(Panel::Volume) {
            return;
        }
        match event {
            SliderEvent::Change(value) => self.volume_to(value.end() as u16, false, cx),
            SliderEvent::Release(_) => self.save_volume(None, cx),
        }
    }

    fn volume_to(&mut self, percent: u16, save: bool, cx: &mut Context<Self>) {
        let tab = &mut self.tabs[self.active];
        tab.boost.set(percent);
        tab.send_volume(cx);
        if save {
            self.save_volume(None, cx);
        }
        cx.notify();
    }

    fn save_volume(&self, automatic: Option<bool>, cx: &mut Context<Self>) {
        let boost = &self.tab().boost;
        if self.private || boost.site().is_none() {
            return;
        }
        store(cx).update(cx, |store, cx| {
            let settings = &mut store.settings.volume;
            let automatic = automatic.unwrap_or_else(|| boost.saved(settings, self.private).is_some_and(|s| s.automatic));
            boost.remember(settings, self.private, automatic);
            store.save_settings();
            cx.notify();
        });
    }

    fn sync_volume(&mut self, cx: &mut Context<Self>) {
        let (before, rest) = self.tabs.split_at_mut(self.active);
        let (active, after) = rest.split_first_mut().unwrap();
        for tab in before.iter_mut().chain(after) {
            if tab.boost.sync_from(&active.boost) {
                tab.send_volume(cx);
            }
        }
        cx.notify();
    }

    pub fn render_volume(&self, max_height: Pixels, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let tab = self.tab();
        let boost = &tab.boost;
        let level = boost.percent();
        let max = boost.limit();
        let extreme = boost.extreme();
        let muted = tab.page().is_some_and(|page| page.read(cx).is_muted());
        let saved = boost.saved(&store(cx).read(cx).settings.volume, self.private);
        let automatic = saved.is_some_and(|s| s.automatic);
        let site = boost.site();
        let others = self.tabs.iter().filter(|other| other.id != tab.id && boost.same_site(&other.boost)).count();
        let slider = self.volume_slider.read(cx);
        if slider.max_value() != max as f32 || slider.value().end() != level as f32 {
            self.volume_slider.update(cx, |slider, _| {
                *slider = SliderState::new().max(max as f32).default_value(level as f32);
            });
        }
        let line = |name: &'static str, note: &'static str, control: Stateful<Div>| setting("", name, note, control, &p);
        let steps = [0u16, 100, 200, 400];
        let at = steps.iter().position(|step| *step == level).unwrap_or(steps.len());
        let shell = cx.weak_entity();
        let presets = tabs("preset", &[("", "0%"), ("", "100%"), ("", "200%"), ("", "400%")], at, &p, move |n, _, cx| {
            let _ = shell.update(cx, |this, cx| this.volume_to(steps[n], true, cx));
        });
        let mut content = div().id("volume-controls").flex().flex_col().p(px(16.0)).gap(px(8.0)).overflow_y_scroll()
            .child(div().flex().flex_none().items_center().gap(px(size::GAP))
                .child(div().flex_1().min_w_0()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(if muted { "Tab muted" } else { "Volume" }))
                    .child(div().truncate().text_size(px(size::SMALL)).line_height(px(16.0)).text_color(p.muted).child(site.unwrap_or("This tab").to_owned())))
                .child(div().id("volume-level").text_size(px(size::PAGE)).line_height(px(26.0)).font_weight(FontWeight::SEMIBOLD)
                    .when(level > STANDARD, |el| el.text_color(p.danger)).child(format!("{level}%")).tooltip(tip("Double-click to reset"))
                    .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                        if event.click_count() == 2 {
                            this.volume_to(100, true, cx);
                        }
                    }))))
            .child(div().flex().flex_none().items_center().gap(px(4.0)).h(px(28.0)).mx(px(-4.0))
                .on_scroll_wheel(cx.listener(move |this, event: &ScrollWheelEvent, _, cx| {
                    let dy = match event.delta {
                        ScrollDelta::Pixels(d) => f32::from(d.y),
                        ScrollDelta::Lines(d) => d.y,
                    };
                    if dy != 0.0 {
                        this.volume_to(level.saturating_add_signed(if dy > 0.0 { 5 } else { -5 }), true, cx);
                    }
                    cx.stop_propagation();
                }))
                .child(small("volume-mute", if muted { "volume-x" } else { "volume-2" }, if muted { "Unmute  Ctrl+M" } else { "Mute  Ctrl+M" }, &p)
                    .on_click(cx.listener(|this, _, _, cx| this.mute(this.tab().id, cx))))
                .child(small("volume-down", "minus", "One less", &p)
                    .on_click(cx.listener(move |this, _, _, cx| this.volume_to(level.saturating_sub(1), true, cx))))
                .child(div().flex_1().min_w_0().px(px(4.0)).child(Slider::new(&self.volume_slider).bg(if level > STANDARD { p.danger } else { p.accent }).text_color(p.over)))
                .child(small("volume-up", "plus", "One more", &p)
                    .on_click(cx.listener(move |this, _, _, cx| this.volume_to(level + 1, true, cx)))))
            .child(presets.justify_between().mx(px(-8.0)))
            .child(rule(&p).mx(px(0.0)).my(px(0.0)))
            .child(line("Extreme mode", "Up to 1000%. Start low: loud sound can distort", switch("volume-extreme", "Extreme mode", extreme, &p).on_click(cx.listener(|this, _, _, cx| {
                let boost = &mut this.tabs[this.active].boost;
                let old = boost.percent();
                boost.toggle_extreme();
                let new = boost.percent();
                if old != new {
                    this.volume_to(new, true, cx);
                }
                cx.notify();
            }))));
        if site.is_some() && !self.private {
            content = content.child(line("Auto-apply on this site", "Up to 600%", switch("volume-auto", "Auto-apply on this site", automatic, &p)
                .on_click(cx.listener(move |this, _, _, cx| this.save_volume(Some(!automatic), cx)))));
            if let Some(saved) = saved && saved.percent != level {
                content = if saved.percent <= max {
                    content.child(button("volume-last", format!("Apply last, {}%", saved.percent), false, &p)
                        .on_click(cx.listener(move |this, _, _, cx| this.volume_to(saved.percent, true, cx))))
                } else {
                    content.child(div().text_size(px(size::SMALL)).text_color(p.muted).child("Turn on Extreme mode to apply the last level."))
                };
            }
        } else if self.private {
            content = content.child(div().text_size(px(size::SMALL)).text_color(p.muted).child("Levels are not kept in a private window."));
        }
        if others > 0 {
            content = content.child(button("volume-sync", format!("Sync site tabs ({})", others + 1), false, &p)
                .on_click(cx.listener(|this, _, _, cx| this.sync_volume(cx))));
        }
        panel(&p).w(px(CARD)).max_h(max_height).child(content)
    }
}

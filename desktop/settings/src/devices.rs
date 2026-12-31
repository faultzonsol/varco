//! Sound, network and Bluetooth. A page says why when there is nothing to change.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_system::{bluetooth::{self, Code}, network::{self, Link, Spot}, sound::{self, Level}};
use varco_ui::controls::{Tone, button, group, empty, field, heading, icon, setting, slider, small, spinner, switch};
use varco_ui::theme::{Palette, size};

use crate::window::{Pairing, Settings};

fn nothing(glyph: &str, title: &'static str, note: &'static str, p: &Palette) -> Vec<AnyElement> {
    vec![div().h(px(320.)).child(empty(glyph, title, note, p)).into_any_element()]
}

fn strength(spot: &Spot) -> &'static str { match spot.strength { 0..=33 => "wifi-low", 34..=66 => "wifi-high", _ => "wifi" } }

impl Settings {
    pub fn sound(&self, p: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let seen = &self.seen.sound;
        if seen.output.is_none() && seen.input.is_none() {
            return if self.ready { nothing("volume-x", "No sound device", "Connect speakers or headphones and they appear here.", p) } else { Vec::new() };
        }
        let level = |id: &'static str, glyph: &'static str, name: &'static str, level: Level, set: fn(f32) -> varco_system::Result<()>, mute: fn(bool) -> varco_system::Result<()>| {
            let (this, other) = (cx.entity(), cx.entity());
            let control = div().flex().items_center().gap(px(10.)).w(px(300.))
                .child(small((id, 1usize), if level.muted { "volume-x" } else { glyph }, if level.muted { "Turn on" } else { "Turn off" }, p).size(px(30.)).on_click(move |_, _, cx| other.update(cx, |this, cx| {
                    let known = if id == "output" { &mut this.seen.sound.output } else { &mut this.seen.sound.input };
                    if let Some(known) = known { known.muted = !level.muted; }
                    this.work("", cx, move || mute(!level.muted));
                })))
                .child(slider(id, name, if level.muted { 0. } else { level.volume }, p, move |value, _, cx| this.update(cx, |this, cx| {
                    let known = if id == "output" { &mut this.seen.sound.output } else { &mut this.seen.sound.input };
                    *known = Some(Level { volume: value, muted: false });
                    this.work("", cx, move || { set(value)?; mute(false) });
                })))
                .child(div().w(px(38.)).text_right().text_color(p.muted).child(if level.muted { "Off".to_owned() } else { format!("{:.0}%", level.volume * 100.) }));
            setting("", name, "", control, p)
        };
        let choices = |id: &'static str, devices: &[sound::Device]| devices.iter().map(|device| {
            let (number, chosen) = (device.id, device.chosen);
            setting("", device.name.clone(), "", if chosen {
                div().flex().items_center().gap(px(6.)).text_color(p.accent).child(icon("check", 15., p.accent)).child("In use").into_any_element()
            } else {
                button((id, number as usize), "Use", false, p).on_click(cx.listener(move |this, _, _, cx| this.work("", cx, move || sound::choose(number)))).into_any_element()
            }, p)
        }).collect::<Vec<_>>();
        let mut all = Vec::new();
        if let Some(output) = seen.output {
            all.push(heading("Output", p).into_any_element());
            all.push(group(std::iter::once(level("output", "volume-2", "Volume", output, sound::set_output, sound::mute_output)).chain(choices("out", &seen.outputs)), p).into_any_element());
        }
        if let Some(input) = seen.input {
            all.push(heading("Microphone", p).mt(px(8.)).into_any_element());
            all.push(group(std::iter::once(level("input", "mic", "Level", input, sound::set_input, sound::mute_input)).chain(choices("in", &seen.inputs)), p).into_any_element());
        }
        all
    }

    /// Connects with the password that was typed.
    pub fn join(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(spot) = self.asked.clone() else { return };
        let password = self.secret.read(cx).value().to_string();
        if password.chars().count() < 8 {
            self.message = Some((Tone::Warning, "A Wi-Fi password has at least 8 characters.".into()));
            return cx.notify();
        }
        self.asked = None;
        self.wipe(window, cx);
        self.connect(spot, Some(password), cx);
    }

    fn connect(&mut self, spot: Spot, password: Option<String>, cx: &mut Context<Self>) {
        self.work(spot.name.clone(), cx, move || {
            network::connect(&spot, password.as_deref())?;
            // The manager answers before it has tried.
            for _ in 0..40 {
                std::thread::sleep(std::time::Duration::from_millis(500));
                match network::read().link {
                    Link::Wifi(name, _) if name == spot.name => return Ok(()),
                    _ => {}
                }
            }
            if password.is_some() { let _ = network::forget(&spot); }
            Err(format!("Could not connect to {}. Check the password and that the network is near", spot.name).into())
        });
    }

    pub fn network(&self, p: &Palette, window: &Window, cx: &Context<Self>) -> Vec<AnyElement> {
        if !self.ready { return Vec::new() }
        let seen = &self.seen.network;
        let state = match &seen.link {
            Link::Offline => ("wifi-off", "Not connected", String::new()),
            Link::Connecting => ("wifi-zero", "Connecting…", String::new()),
            Link::Wired => ("ethernet-port", "Connected", "By cable".to_owned()),
            Link::Wifi(name, _) => ("wifi", "Connected", format!("To {name}")),
        };
        // The list below says it of a Wi-Fi network.
        let listed = matches!(&seen.link, Link::Wifi(name, _) if self.seen.spots.iter().any(|spot| spot.connected && spot.name == *name));
        let mut first = if listed { Vec::new() } else { vec![setting(state.0, state.1, state.2, div(), p)] };
        if let Some(on) = seen.wifi {
            first.push(setting("wifi", "Wi-Fi", "", switch("wifi", "Wi-Fi", on, p).on_click(cx.listener(move |this, _, _, cx| {
                this.seen.network.wifi = Some(!on);
                this.work("", cx, move || network::set_wifi(!on));
            })), p));
        }
        let mut all = vec![group(first, p).into_any_element()];
        if seen.wifi != Some(true) { return all }
        all.push(heading("Networks nearby", p).mt(px(8.)).into_any_element());
        if self.seen.spots.is_empty() {
            all.push(div().flex().items_center().gap(px(10.)).text_color(p.muted).child(spinner("scan", 15., p.muted)).child("Looking for networks").into_any_element());
            return all;
        }
        all.push(group(self.seen.spots.iter().enumerate().map(|(i, spot)| {
            let busy = self.busy.as_deref() == Some(spot.name.as_str());
            let asking = self.asked.as_ref().is_some_and(|asked| asked.name == spot.name);
            let note = if spot.connected { "Connected" } else if spot.known { "Saved" } else if spot.locked { "" } else { "Open to everybody" };
            let (join, forget) = (spot.clone(), spot.clone());
            let controls = div().flex().items_center().gap(px(8.)).when(spot.locked, |el| el.child(icon("lock", 14., p.muted))).map(|el| if busy {
                el.child(spinner("busy", 16., p.accent))
            } else if asking { el } else {
                el.when(spot.known, |el| el.child(button(("forget", i), "Forget", false, p).on_click(cx.listener(move |this, _, _, cx| { let spot = forget.clone(); this.work("", cx, move || network::forget(&spot)); }))))
                    .child(if spot.connected {
                        button(("leave", i), "Disconnect", false, p).on_click(cx.listener(|this, _, _, cx| this.work("", cx, network::disconnect)))
                    } else {
                        button(("join", i), "Connect", false, p).on_click(cx.listener(move |this, _, window, cx| {
                            if join.locked && !join.known {
                                this.wipe(window, cx);
                                this.asked = Some(join.clone());
                                this.secret.update(cx, |input, cx| input.focus(window, cx));
                                cx.notify();
                            } else { this.connect(join.clone(), None, cx) }
                        }))
                    })
            });
            let row = setting(strength(spot), spot.name.clone(), note, controls, p);
            if !asking { return row }
            let focused = self.secret.read(cx).focus_handle(cx).is_focused(window);
            div().child(row).child(div().flex().gap(px(8.)).px(px(16.)).pb(px(14.))
                .child(div().flex_1().child(field(&self.secret, Some("key-round"), focused, p)))
                .child(button("no", "Cancel", false, p).on_click(cx.listener(|this, _, _, cx| { this.asked = None; cx.notify(); })))
                .child(button("yes", "Connect", true, p).on_click(cx.listener(|this, _, window, cx| this.join(window, cx))))).into_any_element()
        }), p).into_any_element());
        all
    }

    pub fn bluetooth(&self, p: &Palette, window: &Window, cx: &Context<Self>) -> Vec<AnyElement> {
        let Some(seen) = &self.seen.bluetooth else {
            return if self.ready { nothing("bluetooth-off", "No Bluetooth here", "This computer has no Bluetooth adapter that the system can use.", p) } else { Vec::new() };
        };
        let on = seen.on;
        let mut all = vec![group([setting("bluetooth", "Bluetooth", "", switch("on", "Bluetooth", on, p).on_click(cx.listener(move |this, _, _, cx| {
            let Some(seen) = &mut this.seen.bluetooth else { return };
            seen.on = !on;
            let seen = seen.clone();
            this.work("", cx, move || seen.set(!on));
        })), p)], p).into_any_element()];
        if !on { return all }
        let row = |i: usize, device: &bluetooth::Device| {
            let busy = self.busy.as_deref() == Some(device.name.as_str());
            let note = match (device.connected, device.battery) {
                (true, Some(battery)) => format!("Connected, battery {battery}%"),
                (true, None) => "Connected".into(),
                _ if device.paired => "Not connected".into(),
                _ => String::new(),
            };
            let (act, forget) = (device.clone(), device.clone());
            let controls = div().flex().items_center().gap(px(8.)).map(|el| if busy { el.child(spinner("busy", 16., p.accent)) } else {
                el.when(device.paired, |el| el.child(button(("forget", i), "Forget", false, p).on_click(cx.listener(move |this, _, _, cx| {
                    let (Some(seen), device) = (this.seen.bluetooth.clone(), forget.clone()) else { return };
                    this.work("", cx, move || seen.forget(&device));
                }))))
                .child(button(("act", i), if device.connected { "Disconnect" } else if device.paired { "Connect" } else { "Pair" }, false, p).on_click(cx.listener(move |this, _, window, cx| {
                    let device = act.clone();
                    if !device.paired { return this.pair(device, window, cx) }
                    this.work(device.name.clone(), cx, move || if device.connected { device.disconnect() } else { device.connect() });
                })))
            });
            let Some(pairing) = self.pairing.as_ref().filter(|pairing| pairing.device.is(device)) else {
                return setting(device.glyph(), device.name.clone(), note, controls, p);
            };
            div().id("pairing").anchor_scroll(Some(self.row.clone())).child(setting(device.glyph(), device.name.clone(), "Pairing", controls, p)).child(self.wanted(pairing, p, window, cx)).into_any_element()
        };
        let (paired, near): (Vec<_>, Vec<_>) = seen.devices.iter().enumerate().partition(|(_, device)| device.paired);
        if !paired.is_empty() {
            all.push(heading("Your devices", p).mt(px(8.)).into_any_element());
            all.push(group(paired.into_iter().map(|(i, device)| row(i, device)), p).into_any_element());
        }
        let (searching, asked) = (seen.searching, seen.clone());
        all.push(div().mt(px(8.)).flex().items_center().gap(px(10.)).child(heading("Nearby", p)).child(div().flex_1()).when(searching, |el| el.child(spinner("search", 15., p.muted)))
            .child(button("search", if searching { "Stop" } else { "Look for devices" }, false, p).on_click(cx.listener(move |this, _, _, cx| {
                let seen = asked.clone();
                this.work("", cx, move || seen.search(!searching));
            }))).into_any_element());
        all.push(if near.is_empty() {
            div().text_color(p.muted).child("Put the device in pairing mode, then look for it.").into_any_element()
        } else { group(near.into_iter().map(|(i, device)| row(i, device)), p).into_any_element() });
        all
    }

    fn pair(&mut self, device: bluetooth::Device, window: &mut Window, cx: &mut Context<Self>) {
        self.give_up(cx);
        let (ask, asked) = async_channel::unbounded();
        let (answer, answers) = async_channel::unbounded();
        self.code.update(cx, |input, cx| input.set_value("", window, cx));
        self.pairing = Some(Pairing { device: device.clone(), wants: None, answer });
        self.work(device.name.clone(), cx, move || device.pair(ask, answers));
        // Its end is the end of the pairing, whichever it was.
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(wants) = asked.recv().await {
                let _ = this.update_in(cx, |this, window, cx| {
                    let Some(pairing) = &mut this.pairing else { return };
                    if wants == Code::Tell { this.code.update(cx, |input, cx| input.focus(window, cx)); }
                    // Each key that arrives tells the same code again.
                    if pairing.wants.is_none() { this.row.scroll_to(window, cx); }
                    pairing.wants = Some(wants);
                    cx.notify();
                });
            }
            let _ = this.update(cx, |this, cx| { this.pairing = None; cx.notify(); });
        }).detach();
    }

    /// Ends a pairing that has not finished.
    pub fn give_up(&mut self, cx: &mut Context<Self>) {
        let Some(pairing) = self.pairing.take() else { return };
        cx.background_executor().spawn(async move { let _ = pairing.device.cancel(); }).detach();
        cx.notify();
    }

    /// Sends the code that was typed.
    pub fn tell(&mut self, cx: &mut Context<Self>) {
        let code = self.code.read(cx).value().trim().to_owned();
        let Some(pairing) = self.pairing.as_mut().filter(|pairing| !code.is_empty() && pairing.wants == Some(Code::Tell)) else { return };
        let _ = pairing.answer.try_send(code);
        pairing.wants = None;
        cx.notify();
    }

    /// What the person has to do for the device that is pairing.
    fn wanted(&self, pairing: &Pairing, p: &Palette, window: &Window, cx: &Context<Self>) -> Div {
        let name = &pairing.device.name;
        let stop = button("stop", "Cancel", false, p).on_click(cx.listener(|this, _, _, cx| this.give_up(cx)));
        // Large and apart, to be read from the keyboard on the knees.
        let digits = |code: &str, arrived: usize| div().flex().gap(px(5.)).children(code.chars().enumerate().map(|(i, digit)| {
            div().flex().items_center().justify_center().w(px(30.)).h(px(38.)).rounded(px(size::RADIUS)).text_size(px(20.)).font_weight(FontWeight::SEMIBOLD)
                .map(|el| if i < arrived { el.bg(p.fill).text_color(p.on_fill) } else { el.bg(p.hover) }).child(digit.to_string())
        }));
        let words = |text: String| div().flex_1().min_w_0().text_color(p.muted).child(text);
        let row = div().flex().flex_wrap().items_center().gap(px(12.)).px(px(size::PAD)).pb(px(14.));
        match &pairing.wants {
            None => row.child(words("Waiting for the device".into())).child(stop),
            Some(Code::Type(code, arrived)) => row.child(digits(code, *arrived)).child(words(format!("Type this on {name}, then press Enter there."))).child(stop),
            Some(Code::Same(code)) => row.child(digits(code, 0)).child(words(format!("Does {name} show the same number?"))).child(stop)
                .child(button("same", "Yes, pair", true, p).on_click(cx.listener(|this, _, _, cx| {
                    let Some(pairing) = &mut this.pairing else { return };
                    let _ = pairing.answer.try_send(String::new());
                    pairing.wants = None;
                    cx.notify();
                }))),
            Some(Code::Tell) => row.child(div().w_full().text_color(p.muted).child(format!("The code of {name}. It is on its display or in its papers, and often 0000 or 1234.")))
                .child(div().flex_1().child(field(&self.code, Some("key-round"), self.code.read(cx).focus_handle(cx).is_focused(window), p)))
                .child(stop).child(button("tell", "Pair", true, p).on_click(cx.listener(|this, _, _, cx| this.tell(cx)))),
        }
    }
}

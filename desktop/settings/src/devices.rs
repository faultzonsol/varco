//! Sound, network and Bluetooth. A page says why when there is nothing to change.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_system::{bluetooth::{self, Code}, network::{self, Link, Spot}, sound::{self, Level}};
use varco_ui::controls::{Tone, button, empty, field, group, heading, icon, opener, reachable, setting, slider, small, spinner, switch};
use varco_ui::menu::{self, Row};
use varco_ui::theme::{Palette, size};

use crate::pages::{section, words};
use crate::window::{Pairing, Settings};

fn nothing(high: f32, glyph: &str, title: &'static str, note: &'static str, p: &Palette) -> Vec<AnyElement> {
    vec![empty(glyph, title, note, p).h(px(high)).into_any_element()]
}

/// What can be done with a network or a device: a menu, from its `…` or the right button.
type Rows = std::rc::Rc<dyn Fn() -> Vec<Option<Row>>>;

/// A network or a device. A click does what `does` says, or opens the menu of the one in use.
struct Line {
    id: ElementId,
    glyph: &'static str,
    name: String,
    note: String,
    /// It asks for a password.
    locked: bool,
    using: bool,
    busy: bool,
    does: &'static str,
    more: Option<Rows>,
}

impl Line {
    fn draw(self, p: &Palette, window: &Window, cx: &App, act: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Div {
        let Self { id, glyph, name, note, locked, using, busy, does, more } = self;
        let group: SharedString = format!("line-{id}").into();
        let hover = p.hover;
        let end = if busy { spinner("busy", 16., p.muted).into_any_element() } else if using { icon("check", 16., p.accent).into_any_element() } else {
            div().flex_none().text_color(p.muted).invisible().group_hover(group.clone(), |el| el.visible()).child(does).into_any_element()
        };
        let press = ElementId::from((id.clone(), "press"));
        let lit = menu::opened(press.clone(), window, cx);
        let press = div().id(press).role(Role::Button).aria_label(format!("{does} {name}")).group(group)
            .flex().flex_1().min_w_0().items_center().gap(px(12.)).min_h(px(if note.is_empty() { 40. } else { 48. })).px(px(10.)).rounded(px(size::RADIUS)).when(lit, |el| el.bg(p.selected))
            .child(if glyph.starts_with("wifi-") {
                // What is missing to a full signal, faint.
                div().relative().flex_none().size(px(16.)).child(icon("wifi", 16., p.muted.opacity(0.35)).absolute()).child(icon(glyph, 16., p.muted).absolute()).into_any_element()
            } else { icon(glyph, 16., p.muted).into_any_element() })
            .child(div().flex_1().min_w_0()
                .child(div().flex().items_center().gap(px(6.)).child(div().min_w_0().truncate().child(name)).when(locked, |el| el.child(icon("lock", 12., p.muted))))
                .when(!note.is_empty(), |el| el.child(div().text_size(px(size::SMALL)).line_height(px(16.)).text_color(p.muted).truncate().child(note))))
            .child(end)
            .when(!busy, |el| {
                let el = reachable(el, p).hover(move |s| s.bg(hover));
                match &more {
                    Some(rows) if using => { let rows = rows.clone(); menu::opens(el, move |_, _| rows()) }
                    _ => el.on_click(act),
                }
            });
        let (dots, pointer) = (more.clone(), more);
        let id = ElementId::from((id, "more"));
        let open = menu::opened(id.clone(), window, cx);
        div().flex().items_center().gap(px(2.)).py(px(2.)).mx(px(-10.)).child(press)
            .children(dots.filter(|_| !busy).map(|rows| menu::opens(opener(id, "ellipsis", "More", open, p), move |_, _| rows())))
            .when_some(pointer.filter(|_| !busy), |el, rows| el.on_mouse_down(MouseButton::Right, move |event, window, cx| {
                cx.stop_propagation();
                menu::show(rows(), event.position, window, cx);
            }))
    }
}

fn strength(spot: &Spot) -> &'static str { match spot.strength { 0..=33 => "wifi-low", 34..=66 => "wifi-high", _ => "wifi" } }

/// What a line asks, under its name.
fn under() -> Div { div().flex().flex_wrap().items_center().gap(px(size::GAP)).pl(px(28.)).pt(px(2.)).pb(px(12.)) }

impl Settings {
    pub fn sound(&self, p: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let seen = &self.seen.sound;
        if seen.output.is_none() && seen.input.is_none() {
            return if !self.ready { Vec::new() } else if seen.running {
                nothing(self.high, "volume-x", "No sound device", "Connect speakers or headphones and they appear here.", p)
            } else {
                nothing(self.high, "volume-x", "Sound is not running", "The sound service of the system does not answer. This page fills in when it does.", p)
            };
        }
        let level = |id: &'static str, glyph: &'static str, name: &'static str, level: Level, set: fn(f32) -> varco_system::Result<()>, mute: fn(bool) -> varco_system::Result<()>| {
            let (this, other) = (cx.entity(), cx.entity());
            let control = div().flex().items_center().gap(px(10.)).w(px(if self.wide < 440. { self.wide } else { 280. }))
                .child(small((id, 1usize), if level.muted { "volume-x" } else { glyph }, if level.muted { "Turn on" } else { "Turn off" }, p).on_click(move |_, _, cx| other.update(cx, |this, cx| {
                    let known = if id == "output" { &mut this.seen.sound.output } else { &mut this.seen.sound.input };
                    if let Some(known) = known { known.muted = !level.muted; }
                    this.work("", cx, move || mute(!level.muted));
                })))
                .child(slider(id, name, if level.muted { 0. } else { level.volume }, p, move |value, _, cx| this.update(cx, |this, cx| {
                    let known = if id == "output" { &mut this.seen.sound.output } else { &mut this.seen.sound.input };
                    *known = Some(Level { volume: value, muted: false });
                    this.work("", cx, move || { set(value)?; mute(false) });
                })))
                .child(div().w(px(34.)).flex_none().text_right().text_color(p.muted).child(if level.muted { "Off".to_owned() } else { format!("{:.0}%", level.volume * 100.) }));
            setting("", name, "", control, p)
        };
        let choices = |id: &'static str, devices: &[sound::Device]| devices.iter().map(|device| {
            let (number, chosen) = (device.id, device.chosen);
            setting("", device.name.clone(), if chosen { "In use" } else { "" }, if chosen { icon("check", 16., p.accent).into_any_element() } else {
                button((id, number as usize), "Use", false, p).on_click(cx.listener(move |this, _, _, cx| this.work("", cx, move || sound::choose(number)))).into_any_element()
            }, p)
        }).collect::<Vec<_>>();
        let mut all = Vec::new();
        if let Some(output) = seen.output {
            all.push(section("Output", p).into_any_element());
            all.push(group(choices("out", &seen.outputs).into_iter().chain([level("output", "volume-2", "Volume", output, sound::set_output, sound::mute_output)]), p).into_any_element());
        }
        if let Some(input) = seen.input {
            all.push(section("Microphone", p).into_any_element());
            all.push(group(choices("in", &seen.inputs).into_iter().chain([level("input", "mic", "Level", input, sound::set_input, sound::mute_input)]), p).into_any_element());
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
        if seen.wifi.is_none() && seen.link == Link::Offline {
            return nothing(self.high, "wifi-off", "Not connected", "Plug in a network cable. There is no Wi-Fi card that can be used from here.", p);
        }
        // The list below says it of a Wi-Fi network.
        let listed = matches!(&seen.link, Link::Wifi(name, _) if self.seen.spots.iter().any(|spot| spot.connected && spot.name == *name));
        let (name, note, on) = match &seen.link {
            Link::Offline => ("Not connected", "", false),
            Link::Connecting => ("Connecting…", "", false),
            Link::Wired => ("Cable", "Connected", true),
            Link::Wifi(name, _) => (name.as_str(), "Connected", true),
        };
        let mut first = if listed { Vec::new() } else { vec![setting("", name.to_owned(), note, div().when(on, |el| el.child(icon("check", 16., p.accent))), p)] };
        if let Some(on) = seen.wifi {
            first.push(setting("", "Wi-Fi", "", switch("wifi", "Wi-Fi", on, p).on_click(cx.listener(move |this, _, _, cx| {
                this.seen.network.wifi = Some(!on);
                this.work("", cx, move || network::set_wifi(!on));
            })), p));
        }
        let mut all = vec![group(first, p).into_any_element()];
        match seen.wifi {
            None => { all.push(words("There is no Wi-Fi card that can be used from here.", p).into_any_element()); return all }
            Some(false) => { all.push(words("With Wi-Fi on, the networks nearby are listed here.", p).into_any_element()); return all }
            Some(true) => {}
        }
        all.push(section("Networks nearby", p).into_any_element());
        if self.seen.spots.is_empty() {
            all.push(div().flex().items_center().gap(px(10.)).h(px(44.)).text_color(p.muted).child(spinner("scan", 16., p.muted)).child("Looking for networks").into_any_element());
            return all;
        }
        all.push(group(self.seen.spots.iter().enumerate().map(|(i, spot)| {
            let asking = self.asked.as_ref().is_some_and(|asked| asked.name == spot.name);
            let more: Option<Rows> = (spot.known || spot.connected).then(|| {
                let (this, spot) = (cx.entity(), spot.clone());
                std::rc::Rc::new(move || {
                    let (go, forget) = ((this.clone(), spot.clone()), (this.clone(), spot.clone()));
                    let mut rows = vec![Some(if spot.connected {
                        menu::row("wifi-off", "Disconnect", "", move |_, cx| go.0.update(cx, |this, cx| this.work("", cx, network::disconnect)))
                    } else {
                        menu::row("wifi", "Connect", "", move |_, cx| go.0.update(cx, |this, cx| this.connect(go.1.clone(), None, cx)))
                    })];
                    if spot.known { rows.push(Some(menu::row("trash", "Forget", "", move |_, cx| { let spot = forget.1.clone(); forget.0.update(cx, |this, cx| this.work("", cx, move || network::forget(&spot))) }))); }
                    rows
                }) as Rows
            });
            let join = spot.clone();
            let line = Line {
                id: ("spot", i).into(), glyph: strength(spot), name: spot.name.clone(), locked: spot.locked, using: spot.connected, more,
                note: if spot.connected { "Connected" } else if spot.known { "Saved" } else if spot.locked { "" } else { "Open to everybody" }.into(),
                busy: self.busy.as_deref() == Some(spot.name.as_str()), does: "Connect",
            }.draw(p, window, cx, cx.listener(move |this, _, window, cx| if join.locked && !join.known {
                this.wipe(window, cx);
                this.asked = Some(join.clone());
                this.secret.update(cx, |input, cx| input.focus(window, cx));
                cx.notify();
            } else { this.connect(join.clone(), None, cx) }));
            if !asking { return line.into_any_element() }
            let focused = self.secret.read(cx).focus_handle(cx).is_focused(window);
            div().child(line).child(under().child(div().flex_1().min_w(px(170.)).child(field(&self.secret, Some("key-round"), focused, p)))
                .child(div().flex().gap(px(size::GAP))
                    .child(button("no", "Cancel", false, p).on_click(cx.listener(|this, _, _, cx| { this.asked = None; cx.notify(); })))
                    .child(button("yes", "Connect", true, p).on_click(cx.listener(|this, _, window, cx| this.join(window, cx)))))).into_any_element()
        }), p).into_any_element());
        all
    }

    pub fn bluetooth(&self, p: &Palette, window: &Window, cx: &Context<Self>) -> Vec<AnyElement> {
        let Some(seen) = &self.seen.bluetooth else {
            return if self.ready { nothing(self.high, "bluetooth-off", "No Bluetooth here", "This computer has no Bluetooth adapter that the system can use.", p) } else { Vec::new() };
        };
        let on = seen.on;
        let mut all = vec![group([setting("", "Bluetooth", "", switch("on", "Bluetooth", on, p).on_click(cx.listener(move |this, _, _, cx| {
            let Some(seen) = &mut this.seen.bluetooth else { return };
            seen.on = !on;
            let seen = seen.clone();
            this.work("", cx, move || seen.set(!on));
        })), p)], p).into_any_element()];
        if !on {
            all.push(words("With Bluetooth on, your devices are listed here.", p).into_any_element());
            return all;
        }
        let row = |i: usize, device: &bluetooth::Device| {
            let pairing = self.pairing.as_ref().filter(|pairing| pairing.device.is(device));
            let note = match (device.connected, device.battery) {
                _ if pairing.is_some() => "Pairing".into(),
                (true, Some(battery)) => format!("Connected, battery {battery}%"),
                (true, None) => "Connected".into(),
                _ if device.paired => "Not connected".into(),
                _ => String::new(),
            };
            let more: Option<Rows> = device.paired.then(|| {
                let (this, device) = (cx.entity(), device.clone());
                std::rc::Rc::new(move || {
                    let (go, forget) = ((this.clone(), device.clone()), (this.clone(), device.clone()));
                    let (glyph, name) = if device.connected { ("bluetooth-off", "Disconnect") } else { ("bluetooth", "Connect") };
                    vec![
                        Some(menu::row(glyph, name, "", move |_, cx| go.0.update(cx, |this, cx| this.link(go.1.clone(), cx)))),
                        Some(menu::row("trash", "Forget", "", move |_, cx| forget.0.update(cx, |this, cx| {
                            let (Some(seen), device) = (this.seen.bluetooth.clone(), forget.1.clone()) else { return };
                            this.work("", cx, move || seen.forget(&device));
                        }))),
                    ]
                }) as Rows
            });
            let act = device.clone();
            let line = Line {
                id: ("device", i).into(), glyph: device.glyph(), name: device.name.clone(), note, locked: false, using: device.connected, more,
                busy: self.busy.as_deref() == Some(device.name.as_str()), does: if device.paired { "Connect" } else { "Pair" },
            }.draw(p, window, cx, cx.listener(move |this, _, window, cx| if act.paired { this.link(act.clone(), cx) } else { this.pair(act.clone(), window, cx) }));
            let Some(pairing) = pairing else { return line.into_any_element() };
            div().id("pairing").anchor_scroll(Some(self.row.clone())).child(line).child(self.wanted(pairing, p, window, cx)).into_any_element()
        };
        let (paired, near): (Vec<_>, Vec<_>) = seen.devices.iter().enumerate().partition(|(_, device)| device.paired);
        if !paired.is_empty() {
            all.push(section("Your devices", p).into_any_element());
            all.push(group(paired.into_iter().map(|(i, device)| row(i, device)), p).into_any_element());
        }
        let (searching, asked) = (seen.searching, seen.clone());
        all.push(div().flex().items_center().gap(px(10.)).pt(px(12.)).child(heading("Nearby", p)).child(div().flex_1()).when(searching, |el| el.child(spinner("search", 16., p.muted)))
            .child(button("search", if searching { "Stop" } else { "Look for devices" }, false, p).on_click(cx.listener(move |this, _, _, cx| {
                let seen = asked.clone();
                this.work("", cx, move || seen.search(!searching));
            }))).into_any_element());
        all.push(if near.is_empty() { words("Put the device in pairing mode, then look for it.", p).into_any_element() } else {
            group(near.into_iter().map(|(i, device)| row(i, device)), p).into_any_element()
        });
        all
    }

    /// Connects a paired device, or lets it go.
    fn link(&mut self, device: bluetooth::Device, cx: &mut Context<Self>) {
        self.work(device.name.clone(), cx, move || if device.connected { device.disconnect() } else { device.connect() });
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
        let words = |text: String| div().flex_1().min_w(px(150.)).text_color(p.muted).child(text);
        let row = under();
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
                .child(div().flex_1().min_w(px(120.)).child(field(&self.code, Some("key-round"), self.code.read(cx).focus_handle(cx).is_focused(window), p)))
                .child(stop).child(button("tell", "Pair", true, p).on_click(cx.listener(|this, _, _, cx| this.tell(cx)))),
        }
    }
}

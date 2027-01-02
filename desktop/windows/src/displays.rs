//! The displays of the computer: what each can do, how it is set, and the file the compositor reads
//! at its start and again when it changes.
use std::{fmt::Write as _, fs, io, path::Path};

use serde_json::{Value, json};

use crate::{Session, niri};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mode {
    pub wide: u32,
    pub high: u32,
    /// Thousandths of a hertz.
    pub rate: u32,
    /// The one the display asks for.
    pub own: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Display {
    /// The plug, as `DP-1`.
    pub plug: String,
    /// What it is called in the file: the maker, the model and the number, so that it keeps its place on another plug.
    pub name: String,
    /// What people call it.
    pub label: String,
    pub modes: Vec<Mode>,
    pub on: bool,
    /// Which of `modes`.
    pub mode: usize,
    pub scale: f64,
    /// Quarters of a turn, against the clock.
    pub turns: u8,
    /// Of its corner among the others, in the measure of windows.
    pub at: (i32, i32),
    /// A variable refresh rate. `None` where the display has none.
    pub smooth: Option<bool>,
    pub main: bool,
}

const SCALES: [f64; 8] = [1., 1.25, 1.5, 1.75, 2., 2.25, 2.5, 3.];
const TURNS: [&str; 4] = ["Normal", "90", "180", "270"];

impl Display {
    /// Its size as windows see it.
    pub fn size(&self) -> (i32, i32) {
        let Some(mode) = self.modes.get(self.mode) else { return (0, 0) };
        let side = |pixels: u32| (f64::from(pixels) / self.scale).round() as i32;
        if self.turns % 2 == 0 { (side(mode.wide), side(mode.high)) } else { (side(mode.high), side(mode.wide)) }
    }

    /// Those that leave room for a window, and the one in use.
    pub fn scales(&self) -> Vec<f64> {
        let Some(mode) = self.modes.get(self.mode) else { return Vec::new() };
        let mut all: Vec<_> = SCALES.into_iter().filter(|scale| {
            *scale == 1. || f64::from(mode.wide.max(mode.high)) / scale >= 960. && f64::from(mode.wide.min(mode.high)) / scale >= 540.
        }).collect();
        if !all.iter().any(|scale| (scale - self.scale).abs() < 0.01) { all.push(self.scale); all.sort_by(f64::total_cmp); }
        all
    }

    /// Every size it has, the largest first.
    pub fn sizes(&self) -> Vec<(u32, u32)> {
        let mut all: Vec<_> = self.modes.iter().map(|mode| (mode.wide, mode.high)).collect();
        all.sort_by_key(|(wide, high)| std::cmp::Reverse((wide * high, *wide)));
        all.dedup();
        all
    }

    /// The modes of a size, the fastest first. Two that are the same to a person are one.
    pub fn rates(&self, size: (u32, u32)) -> Vec<usize> {
        let mut all: Vec<_> = (0..self.modes.len()).filter(|i| (self.modes[*i].wide, self.modes[*i].high) == size).collect();
        all.sort_by_key(|i| std::cmp::Reverse((self.modes[*i].rate, self.modes[*i].own)));
        all.dedup_by_key(|i| self.modes[*i].rate.div_ceil(10));
        all
    }
}

fn read(outputs: &Value, file: &str) -> io::Result<Vec<Display>> {
    let outputs = outputs["Outputs"].as_object().ok_or_else(|| io::Error::other("Missing niri outputs"))?;
    let words = |output: &Value, name: &str| output[name].as_str().filter(|text| !text.is_empty() && *text != "Unknown").map(str::to_owned);
    let number = |value: &Value| value.as_u64().and_then(|n| u32::try_from(n).ok()).unwrap_or_default();
    let named = |output: &Value| ["make", "model", "serial"].map(|part| words(output, part).unwrap_or_else(|| "Unknown".into())).join(" ");
    let mut all: Vec<_> = outputs.iter().map(|(plug, output)| {
        let full = named(output);
        // Two displays alike, or one that says nothing, are known by their plug.
        let alone = words(output, "model").is_some() && outputs.values().filter(|other| named(other) == full).count() == 1;
        let place = &output["logical"];
        let modes: Vec<_> = output["modes"].as_array().into_iter().flatten().map(|mode| Mode {
            wide: number(&mode["width"]), high: number(&mode["height"]), rate: number(&mode["refresh_rate"]), own: mode["is_preferred"] == true,
        }).collect();
        let label = match (words(output, "make"), words(output, "model")) {
            (Some(make), Some(model)) => format!("{} {model}", make.split([' ', ',']).next().unwrap_or(&make)),
            (_, Some(model)) => model,
            _ if plug.starts_with("eDP") || plug.starts_with("LVDS") => "Built-in display".into(),
            _ => plug.clone(),
        };
        Display {
            plug: plug.clone(), name: if alone { full } else { plug.clone() }, label,
            on: !place.is_null(),
            mode: output["current_mode"].as_u64().map(|i| i as usize).or_else(|| modes.iter().position(|mode| mode.own)).unwrap_or(0),
            modes,
            scale: place["scale"].as_f64().filter(|scale| *scale > 0.).unwrap_or(1.),
            turns: TURNS.iter().position(|turn| place["transform"] == *turn).unwrap_or(0) as u8,
            at: (place["x"].as_i64().unwrap_or_default() as i32, place["y"].as_i64().unwrap_or_default() as i32),
            smooth: (output["vrr_supported"] == true).then_some(false),
            main: false,
        }
    }).collect();
    all.sort_by_key(|display| (!display.on, display.at, display.plug.clone()));
    // The choice is in the file alone: niri does not tell it.
    let chosen = file.split("\noutput ").find(|part| part.contains("focus-at-startup")).and_then(|part| {
        let part = part.strip_prefix("output ").unwrap_or(part).lines().next()?;
        Some(part.trim_end_matches(" {").to_owned())
    });
    // niri tells whether it varies at this moment, which is only under something full screen.
    for display in &mut all {
        let part = file.split("\noutput ").find(|part| part.trim_start_matches("output ").lines().next().is_some_and(|name| name.trim_end_matches(" {") == quoted(&display.name)));
        if display.smooth.is_some() { display.smooth = Some(part.is_some_and(|part| part.contains("variable-refresh-rate"))); }
    }
    let main = all.iter().position(|display| display.on && chosen.as_deref() == Some(&quoted(&display.name))).or_else(|| all.iter().position(|display| display.on));
    if let Some(main) = main { all[main].main = true; }
    Ok(all)
}

fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\"").replace(|c: char| c.is_control(), " "))
}

fn write(displays: &[Display]) -> String {
    let mut text = String::from("// Written by Varco Settings.\n");
    for display in displays {
        let _ = writeln!(text, "output {} {{", quoted(&display.name));
        if !display.on { text += "    off\n"; }
        if let Some(mode) = display.modes.get(display.mode) { let _ = writeln!(text, "    mode \"{}x{}@{}.{:03}\"", mode.wide, mode.high, mode.rate / 1000, mode.rate % 1000); }
        let _ = writeln!(text, "    scale {}", display.scale);
        if display.turns != 0 { let _ = writeln!(text, "    transform \"{}\"", TURNS[usize::from(display.turns % 4)]); }
        let _ = writeln!(text, "    position x={} y={}", display.at.0, display.at.1);
        if display.smooth == Some(true) { text += "    variable-refresh-rate on-demand=true\n"; }
        if display.main { text += "    focus-at-startup\n"; }
        text += "}\n";
    }
    text
}

type Place = ((i32, i32), (i32, i32));

fn over(a: Place, b: Place) -> bool {
    a.0.0 < b.0.0 + b.1.0 && b.0.0 < a.0.0 + a.1.0 && a.0.1 < b.0.1 + b.1.1 && b.0.1 < a.0.1 + a.1.1
}

/// Puts display `i` beside the others, as near as can be to `wanted`: displays touch and never lie over
/// one another, or the mouse could not go from one to the next. Then the first corner is 0, 0 again.
pub fn place(displays: &mut [Display], i: usize, wanted: (i32, i32)) {
    let size = displays[i].size();
    let others: Vec<Place> = displays.iter().enumerate().filter(|(k, other)| *k != i && other.on).map(|(_, other)| (other.at, other.size())).collect();
    let near = |from: i32, low: i32, high: i32, ends: [i32; 3]| {
        // Edges and middles that are almost in line go in line.
        let at = from.clamp(low, high);
        ends.into_iter().find(|end| (end - at).abs() < 60).unwrap_or(at)
    };
    let mut best: Option<(i64, (i32, i32))> = None;
    for &((x, y), (w, h)) in &others {
        // At least a part of the side in common.
        let (dx, dy) = ((size.0.min(w) / 4).max(1), (size.1.min(h) / 4).max(1));
        let beside = near(wanted.1, y - size.1 + dy, y + h - dy, [y, y + h - size.1, y + (h - size.1) / 2]);
        let above = near(wanted.0, x - size.0 + dx, x + w - dx, [x, x + w - size.0, x + (w - size.0) / 2]);
        for at in [(x + w, beside), (x - size.0, beside), (above, y + h), (above, y - size.1)] {
            if others.iter().any(|other| over((at, size), *other)) { continue }
            let far = i64::from(at.0 - wanted.0).pow(2) + i64::from(at.1 - wanted.1).pow(2);
            if best.is_none_or(|(least, _)| far < least) { best = Some((far, at)); }
        }
    }
    displays[i].at = best.map_or((0, 0), |(_, at)| at);
    from_corner(displays);
}

fn from_corner(displays: &mut [Display]) {
    let on = || displays.iter().filter(|display| display.on).map(|display| display.at);
    let (left, top) = (on().map(|at| at.0).min().unwrap_or(0), on().map(|at| at.1).min().unwrap_or(0));
    for display in displays.iter_mut().filter(|display| display.on) { display.at = (display.at.0 - left, display.at.1 - top); }
}

/// Changes display `i`, and closes or makes the room that it leaves or takes among the others.
pub fn change(displays: &mut [Display], i: usize, change: impl FnOnce(&mut Display)) {
    let (was, at, on) = (displays[i].size(), displays[i].at, displays[i].on);
    change(&mut displays[i]);
    let now = displays[i].size();
    if on && displays[i].on {
        for (_, other) in displays.iter_mut().enumerate().filter(|(k, other)| *k != i && other.on) {
            if other.at.0 >= at.0 + was.0 { other.at.0 += now.0 - was.0 }
            else if other.at.1 >= at.1 + was.1 { other.at.1 += now.1 - was.1 }
        }
    }
    // One after another they find a place that touches the rest.
    let mut order: Vec<_> = (0..displays.len()).filter(|k| displays[*k].on).collect();
    order.sort_by_key(|k| (displays[*k].at, *k));
    if let Some((first, rest)) = order.split_first() {
        let kept: Vec<_> = displays.iter().map(|display| display.on).collect();
        for display in displays.iter_mut() { display.on = false; }
        displays[*first].on = true;
        for k in rest {
            displays[*k].on = true;
            let wanted = displays[*k].at;
            place(displays, *k, wanted);
        }
        for (display, on) in displays.iter_mut().zip(kept) { display.on = on; }
        from_corner(displays);
    }
    if !displays.iter().any(|display| display.main && display.on) {
        for display in displays.iter_mut() { display.main = false; }
        if let Some(display) = displays.iter_mut().find(|display| display.on) { display.main = true; }
    }
}

impl Session {
    /// Every display that is connected, from the left, with those that are off at the end.
    pub fn every_display(self, file: &Path) -> io::Result<Vec<Display>> {
        read(&niri(json!("Outputs"))?, &fs::read_to_string(file).unwrap_or_default())
    }

    /// Sets the displays and keeps them so. What was known of displays that are not connected now stays.
    /// Gives the text that was there, for `restore`.
    pub fn arrange(self, displays: &[Display], file: &Path) -> io::Result<String> {
        let before = fs::read_to_string(file).unwrap_or_default();
        let here = |part: &str| displays.iter().any(|display| part.starts_with(&quoted(&display.name)));
        let mut text = write(displays);
        for part in before.split("\noutput ").skip(1).filter(|part| !here(part)) {
            // Which is the main one is said once.
            let part: String = part.lines().filter(|line| line.trim() != "focus-at-startup").map(|line| format!("{line}\n")).collect();
            text += &format!("output {part}");
        }
        self.restore(&text, file)?;
        Ok(before)
    }

    /// Whole or not at all: the compositor reads the file again as soon as it changes.
    pub fn restore(self, text: &str, file: &Path) -> io::Result<()> {
        if let Some(dir) = file.parent() { fs::create_dir_all(dir)?; }
        let new = file.with_extension("new");
        fs::write(&new, text)?;
        fs::rename(new, file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outputs() -> Value {
        let mode = |w: u32, h: u32, rate: u32, own: bool| json!({"width": w, "height": h, "refresh_rate": rate, "is_preferred": own});
        json!({"Outputs": {
            "DP-1": {"make": "Dell Inc.", "model": "U2720Q", "serial": "A\"1", "modes": [mode(3840, 2160, 59997, true), mode(3840, 2160, 30000, false), mode(1920, 1080, 60000, false)],
                "current_mode": 0, "vrr_supported": false, "vrr_enabled": false, "logical": {"x": 0, "y": 0, "width": 1920, "height": 1080, "scale": 2.0, "transform": "Normal"}},
            "DP-2": {"make": "LG", "model": "27GL850", "serial": null, "modes": [mode(2560, 1440, 143998, true), mode(2560, 1440, 59951, false)],
                "current_mode": 0, "vrr_supported": true, "vrr_enabled": false, "logical": {"x": 1920, "y": 0, "width": 2560, "height": 1440, "scale": 1.0, "transform": "Normal"}},
            "HDMI-A-1": {"make": "LG", "model": "27GL850", "serial": null, "modes": [mode(1920, 1080, 60000, true)],
                "current_mode": null, "vrr_supported": false, "vrr_enabled": false, "logical": null}
        }})
    }

    #[test]
    fn the_file_says_what_was_read_and_which_is_the_main_one() {
        let mut all = read(&outputs(), "").unwrap();
        assert_eq!(all.iter().map(|d| (d.name.as_str(), d.on, d.main)).collect::<Vec<_>>(),
            [("Dell Inc. U2720Q A\"1", true, true), ("DP-2", true, false), ("HDMI-A-1", false, false)]);
        assert_eq!(all[0].label, "Dell U2720Q");
        assert_eq!((all[1].smooth, all[1].rates((2560, 1440))), (Some(false), vec![0, 1]));
        for display in &mut all { display.main = display.plug == "DP-2"; }
        all[1].smooth = Some(true);
        let text = write(&all);
        assert!(text.contains("output \"Dell Inc. U2720Q A\\\"1\" {\n    mode \"3840x2160@59.997\"\n    scale 2\n    position x=0 y=0\n}"), "{text}");
        assert_eq!(read(&outputs(), &text).unwrap(), all);
    }

    #[test]
    fn displays_that_do_not_line_up_stay_where_they_are_dropped() {
        let screen = |plug: &str, wide: u32, high: u32, rates: &[u32], at| Display {
            plug: plug.into(), name: plug.into(), label: plug.into(), on: true, main: false, mode: 0, scale: 1., turns: 0, at, smooth: None,
            modes: rates.iter().map(|rate| Mode { wide, high, rate: *rate, own: false }).collect(),
        };
        // Two small ones, one over the other, and a wide one that is dropped at their right.
        let mut all = vec![screen("A", 1000, 800, &[75_000, 50_000], (0, 0)), screen("B", 1000, 800, &[60_000], (0, 800)), screen("C", 3000, 1000, &[100_000], (0, 1600))];
        place(&mut all, 2, (1100, 300));
        assert_eq!(all.iter().map(|d| d.at).collect::<Vec<_>>(), [(0, 0), (0, 800), (1000, 300)]);
        // Another rate for one moves nothing and leaves the others theirs.
        change(&mut all, 0, |display| display.mode = 1);
        assert_eq!(all.iter().map(|d| (d.at, d.mode)).collect::<Vec<_>>(), [((0, 0), 1), ((0, 800), 0), ((1000, 300), 0)]);
        assert!(write(&all).contains("mode \"3000x1000@100.000\"\n    scale 1\n    position x=1000 y=300"));
    }

    #[test]
    fn displays_touch_and_never_cover_one_another() {
        let mut all = read(&outputs(), "").unwrap();
        // Dropped over the other: it goes to the nearest side, in line with its top.
        place(&mut all, 1, (1700, 30));
        assert_eq!((all[0].at, all[1].at), ((0, 0), (1920, 0)));
        place(&mut all, 1, (-2000, 0));
        assert_eq!((all[0].at, all[1].at), ((2560, 0), (0, 0)));
        // Smaller things on the first one: the second follows its edge.
        let mut all = read(&outputs(), "").unwrap();
        change(&mut all, 0, |display| display.scale = 1.);
        assert_eq!((all[0].size(), all[1].at), ((3840, 2160), (3840, 0)));
        change(&mut all, 0, |display| display.on = false);
        assert!(all[1].main && all[1].at == (0, 0));
        change(&mut all, 2, |display| { display.on = true; display.turns = 1; });
        assert_eq!(all[2].size(), (1080, 1920));
        assert!(!over((all[1].at, all[1].size()), (all[2].at, all[2].size())));
    }
}

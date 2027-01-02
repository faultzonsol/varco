//! The light of a display on a cable, which the display itself keeps: `ddcutil` asks it over the same cable.
//! Not every display answers, and one that does takes a moment.
use std::process::Command;

use crate::Result;

#[derive(Clone, Debug, PartialEq)]
pub struct Lamp {
    /// The plug of the display, as `DP-1`.
    pub plug: String,
    bus: u32,
    most: u32,
    /// From 0 to 1.
    pub light: f32,
}

fn ask(args: &[&str]) -> Result<String> {
    let done = Command::new("ddcutil").args(args).output()?;
    if !done.status.success() { return Err("The display did not answer".into()) }
    Ok(String::from_utf8_lossy(&done.stdout).into_owned())
}

/// The bus and the plug of each display that answers.
fn found(text: &str) -> Vec<(u32, String)> {
    let mut all = Vec::new();
    let (mut answers, mut bus) = (false, None);
    for line in text.lines() {
        if !line.starts_with(' ') { (answers, bus) = (line.starts_with("Display "), None); }
        let Some((name, value)) = line.trim().split_once(':').filter(|_| answers) else { continue };
        match name {
            "I2C bus" => bus = value.rsplit('-').next().and_then(|number| number.trim().parse().ok()),
            // `card1-DP-2`
            "DRM connector" | "DRM_connector" => if let (Some(bus), Some((_, plug))) = (bus, value.trim().split_once('-')) { all.push((bus, plug.to_owned())) },
            _ => {}
        }
    }
    all
}

/// The value and the most it can be, from `VCP 10 C 50 100`.
fn level(text: &str) -> Option<(u32, u32)> {
    let mut words = text.split_ascii_whitespace().skip_while(|word| *word != "C").skip(1);
    Some((words.next()?.parse().ok()?, words.next()?.parse().ok().filter(|most| *most > 0)?))
}

/// The displays whose light can be changed.
pub fn lamps() -> Vec<Lamp> {
    let displays = ask(&["detect", "--brief"]).map(|text| found(&text)).unwrap_or_default();
    displays.into_iter().filter_map(|(bus, plug)| {
        let (now, most) = level(&ask(&["--bus", &bus.to_string(), "getvcp", "10", "--brief"]).ok()?)?;
        Some(Lamp { plug, bus, most, light: now as f32 / most as f32 })
    }).collect()
}

impl Lamp {
    pub fn set(&self, light: f32) -> Result<()> {
        let value = (light.clamp(0., 1.) * self.most as f32).round() as u32;
        ask(&["--bus", &self.bus.to_string(), "setvcp", "10", &value.to_string(), "--noverify"]).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_displays_that_answer_have_a_light() {
        let text = "Invalid display\n   I2C bus:          /dev/i2c-3\n   DRM connector:    card1-eDP-1\n\nDisplay 1\n   I2C bus:          /dev/i2c-5\n   DRM connector:    card1-DP-2\n   Monitor:          DEL:DELL U2720Q:ABC\n\n\
            Display 2\n   I2C bus:          /dev/i2c-11\n   DRM_connector:    card1-HDMI-A-1\n";
        assert_eq!(found(text), [(5, "DP-2".to_owned()), (11, "HDMI-A-1".to_owned())]);
        assert_eq!(level("VCP 10 C 45 100\n"), Some((45, 100)));
        assert_eq!(level("VCP 10 ERR\n"), None);
    }
}

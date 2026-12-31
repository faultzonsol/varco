//! PipeWire through WirePlumber's own command.
use std::process::{Command, Stdio};

use crate::Result;

const SPEAKER: &str = "@DEFAULT_AUDIO_SINK@";
const MICROPHONE: &str = "@DEFAULT_AUDIO_SOURCE@";

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Level {
    /// 1 is the loudest without distortion.
    pub volume: f32,
    pub muted: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub id: u32,
    pub name: String,
    pub chosen: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sound {
    /// Whether the sound server answers. Without it there are no devices either.
    pub running: bool,
    pub output: Option<Level>,
    pub input: Option<Level>,
    pub outputs: Vec<Device>,
    pub inputs: Vec<Device>,
}

fn ask(args: &[&str]) -> Option<String> {
    let done = Command::new("wpctl").args(args).stderr(Stdio::null()).output().ok()?;
    done.status.success().then(|| String::from_utf8_lossy(&done.stdout).into_owned())
}

fn tell(args: &[&str]) -> Result<()> {
    if ask(args).is_none() { return Err("The sound server did not answer".into()) }
    Ok(())
}

fn level(text: &str) -> Option<Level> {
    let rest = text.trim().strip_prefix("Volume:")?;
    let volume = rest.split_whitespace().next()?.parse().ok()?;
    Some(Level { volume, muted: rest.contains("[MUTED]") })
}

/// The list under `name` in the Audio part of `wpctl status`.
fn devices(status: &str, name: &str) -> Vec<Device> {
    let audio = status.lines().skip_while(|line| line.trim() != "Audio").skip(1)
        .take_while(|line| !line.trim().is_empty());
    audio.map(|line| line.trim_start_matches([' ', '│', '├', '└', '─']))
        .skip_while(|line| line.strip_suffix(':') != Some(name)).skip(1)
        .take_while(|line| !line.ends_with(':'))
        .filter_map(|line| {
            let (chosen, line) = line.strip_prefix('*').map_or((false, line), |rest| (true, rest.trim_start()));
            let (id, name) = line.split_once(". ")?;
            let name = name.rsplit_once(" [vol:").map_or(name, |(name, _)| name).trim();
            Some(Device { id: id.parse().ok()?, name: name.to_owned(), chosen })
        }).collect()
}

/// The volume alone, for the panel.
pub fn output() -> Option<Level> { level(&ask(&["get-volume", SPEAKER])?) }

pub fn read() -> Sound {
    let Some(status) = ask(&["status"]) else { return Sound::default() };
    let outputs = devices(&status, "Sinks");
    let inputs = devices(&status, "Sources");
    Sound {
        running: true,
        output: output().filter(|_| !outputs.is_empty()),
        input: ask(&["get-volume", MICROPHONE]).as_deref().and_then(level).filter(|_| !inputs.is_empty()),
        outputs, inputs,
    }
}

fn percent(volume: f32) -> String { format!("{:.2}", volume.clamp(0., 1.)) }

/// Raising the volume also ends the silence, as a knob does.
pub fn set_output(volume: f32) -> Result<()> {
    tell(&["set-volume", SPEAKER, &percent(volume)])?;
    if volume > 0. { tell(&["set-mute", SPEAKER, "0"])?; }
    Ok(())
}

pub fn set_input(volume: f32) -> Result<()> { tell(&["set-volume", MICROPHONE, &percent(volume)]) }

pub fn mute_output(muted: bool) -> Result<()> { tell(&["set-mute", SPEAKER, if muted { "1" } else { "0" }]) }

pub fn mute_input(muted: bool) -> Result<()> { tell(&["set-mute", MICROPHONE, if muted { "1" } else { "0" }]) }

pub fn choose(device: u32) -> Result<()> { tell(&["set-default", &device.to_string()]) }

#[cfg(test)]
mod tests {
    use super::*;

    const STATUS: &str = "PipeWire 'pipewire-0' [1.4.2, varco@varco, cookie:1]
 └─ Clients:
        33. WirePlumber                         [1.4.2]

Audio
 ├─ Devices:
 │      47. Built-in Audio                      [alsa]
 │  
 ├─ Sinks:
 │      52. HDMI. Output                        [vol: 0.40]
 │  *   53. Built-in Audio Analog Stereo        [vol: 0.65 MUTED]
 │  
 ├─ Sources:
 │  *   54. Built-in Microphone                 [vol: 1.00]
 │  
 ├─ Filters:
 │  
 └─ Streams:

Video
 ├─ Sinks:
 │      90. Not a speaker
";

    #[test]
    fn the_lists_of_the_audio_part() {
        let outputs = devices(STATUS, "Sinks");
        assert_eq!(outputs.len(), 2);
        assert_eq!(outputs[0], Device { id: 52, name: "HDMI. Output".into(), chosen: false });
        assert!(outputs[1].chosen && outputs[1].name == "Built-in Audio Analog Stereo");
        assert_eq!(devices(STATUS, "Sources").len(), 1);
        assert!(devices("", "Sinks").is_empty());
    }

    #[test]
    fn volume_and_silence() {
        assert_eq!(level("Volume: 0.40\n"), Some(Level { volume: 0.4, muted: false }));
        assert_eq!(level("Volume: 1.00 [MUTED]\n"), Some(Level { volume: 1., muted: true }));
        assert_eq!(level("Object '53' not found"), None);
    }
}

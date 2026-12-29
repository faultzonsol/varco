//! Shared between local and remote monitors.
use std::collections::VecDeque;

/// Samples a history keeps: three minutes at one every two seconds.
pub const HISTORY: usize = 90;

#[derive(Debug, Clone, Default)]
pub struct Series(VecDeque<f32>);

impl Series {
    pub fn push(&mut self, value: f32) {
        if self.0.len() == HISTORY {
            self.0.pop_front();
        }
        self.0.push_back(value);
    }

    pub fn values(&self) -> Vec<f32> {
        self.0.iter().copied().collect()
    }

    pub fn max(&self) -> f32 {
        self.0.iter().copied().fold(0.0, f32::max)
    }
}

#[derive(Debug, Clone, Default)]
pub struct History {
    pub cpu: Series,
    pub mem: Series,
    pub rx: Series,
    pub tx: Series,
    pub read: Series,
    pub write: Series,
}

pub fn pct(part: u64, whole: u64) -> f32 {
    if whole == 0 {
        0.0
    } else {
        (part as f64 / whole as f64 * 100.0) as f32
    }
}

// ---------------------------------------------------------------------------
// Formatting
// ---------------------------------------------------------------------------

/// `1.2 GB`, `340 KB`, `12 B` (powers of 1024, short units).
pub fn bytes(n: f64) -> String {
    const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    let mut value = n.max(0.0);
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 || value >= 100.0 {
        format!("{value:.0} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

pub fn rate(n: f64) -> String {
    format!("{}/s", bytes(n))
}

/// `12d 8h`, `3h 4m`, `5m`.
pub fn duration(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    let (d, h, m) = (s / 86_400, s % 86_400 / 3600, s % 3600 / 60);
    if d > 0 {
        format!("{d}d {h}h")
    } else if h > 0 {
        format!("{h}h {m}m")
    } else {
        format!("{m}m")
    }
}

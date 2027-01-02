//! The clock of the computer, and where it is.

use gpui_kit::*;
use varco_system::clock;
use varco_ui::controls::{button, empty, field, group, row, setting, switch};
use varco_ui::theme::Palette;

use crate::pages::words;
use crate::window::Settings;

/// `Europe/Rome` as `Rome`, and the rest of it.
fn place(zone: &str) -> (String, String) {
    let (region, city) = zone.rsplit_once('/').unwrap_or(("", zone));
    (city.replace('_', " "), region.replace('_', " ").replace('/', ", "))
}

fn found<'a>(zones: &'a [String], words: &str) -> Vec<&'a String> {
    let words = words.trim().to_lowercase().replace(' ', "_");
    if words.is_empty() { return Vec::new() }
    let mut all: Vec<_> = zones.iter().filter(|zone| zone.to_lowercase().contains(&words)).collect();
    // First the cities that begin so.
    all.sort_by_key(|zone| !zone.to_lowercase().rsplit('/').next().is_some_and(|city| city.starts_with(&words)));
    all.truncate(8);
    all
}

impl Settings {
    pub fn time(&self, p: &Palette, window: &Window, cx: &Context<Self>) -> Vec<AnyElement> {
        let Some(clock) = &self.seen.clock else {
            return if self.ready { vec![empty("clock", "The clock cannot be set", "The service of the system for it does not answer.", p).h(px(self.high)).into_any_element()] } else { Vec::new() };
        };
        let mut rows = Vec::new();
        if let Some(on) = clock.network {
            let note = match (on, clock.told) { (true, true) => "It is right", (true, false) => "It waits for the network", _ => "" };
            rows.push(setting("", "Set the clock from the network", note, switch("ntp", "Set the clock from the network", on, p).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(clock) = &mut this.seen.clock { clock.network = Some(!on); }
                this.work("", cx, move || clock::set_network(!on));
            })), p));
        }
        let (city, region) = place(&clock.zone);
        rows.push(setting("", "Time zone", if region.is_empty() { city.clone() } else { format!("{city}, {region}") }, button("zone", if self.changing { "Cancel" } else { "Change" }, false, p).on_click(cx.listener(|this, _, window, cx| {
            this.changing = !this.changing;
            this.zone.update(cx, |input, cx| { input.set_value("", window, cx); input.focus(window, cx); });
            cx.notify();
        })), p));
        let mut page = vec![group(rows, p).into_any_element()];
        if self.changing {
            let zones = found(&self.seen.zones, &self.zone.read(cx).value());
            page.push(div().flex().flex_col().gap(px(2.)).pt(px(4.))
                .child(field(&self.zone, Some("search"), self.zone.read(cx).focus_handle(cx).is_focused(window), p).mb(px(6.)))
                .children(zones.into_iter().map(|zone| {
                    let (city, region) = place(zone);
                    let wanted = zone.clone();
                    row(SharedString::from(zone.clone()), false, p).child(city).child(div().text_color(p.muted).child(region)).on_click(cx.listener(move |this, _, window, cx| {
                        this.changing = false;
                        this.focus.focus(window, cx);
                        let zone = wanted.clone();
                        this.work("", cx, move || clock::set_zone(&zone));
                    }))
                })).into_any_element());
        } else {
            page.push(words("12 or 24 hours are in Panel and desktop.", p).into_any_element());
        }
        page
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn a_city_is_found_by_its_first_letters() {
        let zones: Vec<_> = ["Africa/Algiers", "America/New_York", "Asia/Aden", "Europe/Rome", "America/Indiana/Rome_City"].map(String::from).into();
        assert_eq!(found(&zones, "new y"), [&zones[1]]);
        assert_eq!(found(&zones, "rome")[0], "Europe/Rome");
        assert!(found(&zones, " ").is_empty());
        assert_eq!(place(&zones[1]), ("New York".into(), "America".into()));
    }
}

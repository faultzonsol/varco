//! What opens links, letters and files.

use gpui_kit::*;
use varco_preferences::defaults::{self, KINDS};
use varco_shell::apps::Program;
use varco_ui::controls::{choice, group, setting};
use varco_ui::theme::Palette;

use crate::pages::words;
use crate::window::Settings;

/// A kind of thing: the programs that open it, and the place of the one that does.
pub struct Opener { kind: usize, apps: Vec<Program>, now: usize }

pub fn read(all: &[Program]) -> Vec<Opener> {
    KINDS.iter().enumerate().filter_map(|(kind, (_, _, types))| {
        let apps: Vec<_> = all.iter().filter(|app| app.types.iter().any(|known| known == types[0])).cloned().collect();
        let chosen = defaults::chosen(types[0]);
        let now = apps.iter().position(|app| Some(&app.id) == chosen.as_ref()).or_else(|| apps.iter().position(|app| app.id.starts_with("varco"))).unwrap_or(0);
        (!apps.is_empty()).then_some(Opener { kind, apps, now })
    }).collect()
}

impl Settings {
    pub fn openers(&self, p: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let this = cx.entity();
        let rows = self.seen.openers.iter().enumerate().map(|(at, opener)| {
            let (name, glyph, types) = KINDS[opener.kind];
            let names: Vec<SharedString> = opener.apps.iter().map(|app| app.name.clone().into()).collect();
            let this = this.clone();
            setting(glyph, name, "", choice(name, name, &names, opener.now, p, move |i, _, cx| this.update(cx, |this, cx| {
                let Some(opener) = this.seen.openers.get_mut(at) else { return };
                opener.now = i;
                let app = opener.apps[i].clone();
                // Only what it says it can open: the rest stays where it was.
                let can: Vec<_> = types.iter().filter(|kind| app.types.iter().any(|known| known == *kind)).map(|kind| (*kind).to_owned()).collect();
                this.work("", cx, move || Ok(defaults::choose(&app.id, &can)?));
            })), p)
        }).collect::<Vec<_>>();
        vec![group(rows, p).into_any_element(), words("Apps you install in My Apps appear here when they can open something.", p).into_any_element()]
    }
}

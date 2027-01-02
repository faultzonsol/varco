//! The system that was on the disk before Varco OS: what is left of it, and its end.
use std::{fs, time::Duration};

use gpui_kit::*;
use varco_setup::{Ask, State, leave, plan::{Left, words as amount}, read, talk};
use varco_ui::controls::{Tone, banner, button, danger, group, heading, setting, spinner, switch};
use varco_ui::theme::Palette;

use crate::window::{Inner, Question, Settings};

#[derive(Default)]
pub struct Before {
    pub left: Left,
    /// Read once. Nothing is said before.
    seen: bool,
    /// What the person does not want to keep of what may be theirs.
    dropped: Vec<String>,
    removing: bool,
    work: Option<Task<()>>,
}

impl Settings {
    /// Asks what is left of it. Its folders are counted one by one, so it takes a moment.
    pub fn look_before(&mut self, cx: &mut Context<Self>) {
        if self.before.removing { return }
        self.before = Before::default();
        if let Some(name) = varco_setup::before() { self.before.left.name = name; }
        let _ = fs::remove_file(talk("before"));
        if let Err(error) = leave("ask", &Ask::Before) { self.message = Some((Tone::Bad, format!("It cannot be read: {error}"))); }
        self.before.work = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(250)).await;
            let Ok(left) = read::<Left>("before") else { continue };
            let _ = this.update(cx, |this, cx| {
                (this.before.left, this.before.seen) = (left, true);
                cx.notify();
            });
            return
        }));
        cx.notify();
    }

    pub fn remove_before(&mut self, cx: &mut Context<Self>) {
        let keep = self.before.left.theirs.iter().map(|(place, _)| place.clone()).filter(|place| !self.before.dropped.contains(place)).collect();
        let _ = fs::remove_file(talk("state"));
        if let Err(error) = leave("ask", &Ask::Remove { keep }) {
            self.message = Some((Tone::Bad, format!("It was not removed: {error}")));
            return cx.notify();
        }
        self.before.removing = true;
        let (name, size) = (self.before.left.name.clone(), self.before.left.own);
        self.before.work = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(400)).await;
            let Ok(state) = read::<State>("state") else { continue };
            if !state.done && state.error.is_none() { continue }
            let _ = this.update(cx, |this, cx| {
                this.before.removing = false;
                match state.error {
                    Some(error) => this.message = Some((Tone::Bad, error)),
                    None => {
                        if this.inner == Some(Inner::Before) { this.inner = None; }
                        if let Some(about) = &mut this.seen.about { about.before = None; }
                        this.say(format!("{name} is gone. {} are free again.", amount(size)), None, cx);
                    }
                }
                cx.notify();
            });
            return
        }));
        cx.notify();
    }

    pub fn before(&self, p: &Palette, cx: &Context<Self>) -> Vec<AnyElement> {
        let before = &self.before;
        let waiting = |words: &'static str| vec![div().flex().items_center().gap(px(10.)).h(px(44.)).text_color(p.muted).child(spinner("before", 16., p.muted)).child(words).into_any_element()];
        if before.removing || before.left.leaving { return waiting("Removing it. You can go on working, and turn the computer off: it goes on at the next start") }
        if !before.seen { return waiting("Looking at what is left of it") }
        let left = &before.left;
        let mut all = vec![div().pb(px(12.)).text_color(p.muted).child(format!("The system before Varco OS. Both use the same home folder. Remove it when everything you need works here: {} become free.", amount(left.own))).into_any_element()];
        if let Some(notice) = &left.notice { all.push(banner(Tone::Info, notice.clone(), p).mb(px(8.)).into_any_element()); }
        all.push(group([
            setting("", "Start it once", "The next start is Varco OS again", button("start", "Restart into it", false, p).on_click(cx.listener(|this, _, _, cx| {
                if let Err(error) = leave("ask", &Ask::Start) { this.message = Some((Tone::Bad, error.to_string())); cx.notify(); }
            })), p),
            setting("", "Remove it", "Its programs and its settings", danger("remove", "Remove…", p).on_click(cx.listener(|this, _, window, cx| this.ask(Question::Remove, window, cx))), p),
        ], p).into_any_element());
        if !left.theirs.is_empty() {
            all.push(heading("Outside the home folder", p).pt(px(20.)).pb(px(2.)).into_any_element());
            all.push(div().pb(px(6.)).text_color(p.muted).child(format!("These may be yours. What stays on goes to the folder “From {}” in your home folder. The rest is removed with the system.", left.name)).into_any_element());
            all.push(group(left.theirs.iter().map(|(place, size)| {
                let (kept, mine) = (!before.dropped.contains(place), place.clone());
                setting("", format!("/{place}"), amount(*size), switch(SharedString::from(place.clone()), format!("Keep /{place}"), kept, p).on_click(cx.listener(move |this, _, _, cx| {
                    let dropped = &mut this.before.dropped;
                    if dropped.contains(&mine) { dropped.retain(|place| *place != mine) } else { dropped.push(mine.clone()) }
                    cx.notify();
                })), p)
            }).collect::<Vec<_>>(), p).into_any_element());
        }
        all
    }
}

//! How the window looks.

use crate::media::clock;
use crate::words::Mark;
use crate::{Act, Image, REST, Shown, Viewer};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_documents::transfer::display_name;
use varco_ui::controls::{banner, button, empty, field, foot_action, foot_held, icon, opener, reachable, slider, small, spinner, tip, tool};
use varco_ui::menu::{self, Row};
use varco_ui::theme::{self, Palette, size};
use varco_ui::titlebar;

/// Under this width the bar keeps the name, the search and the dots.
const NARROW: f32 = 560.;

fn weight(bytes: u64) -> String {
    let mut value = bytes as f64;
    for unit in ["B", "KB", "MB"] {
        if value < 1000. { return if unit == "B" || value >= 10. { format!("{value:.0} {unit}") } else { format!("{value:.1} {unit}") } }
        value /= 1000.;
    }
    format!("{value:.1} GB")
}

impl Viewer {
    fn row(&self, glyph: &'static str, label: impl Into<SharedString>, key: &'static str, act: Act, cx: &Context<Self>) -> Row {
        let viewer = cx.entity();
        menu::row(glyph, label, key, move |w, cx| viewer.update(cx, |viewer, cx| viewer.act(act, w, cx)))
    }

    /// How large it is shown: under `Fit` in the bar, or among the rest where there is no room for it.
    fn sizes(&self, cx: &Context<Self>) -> Vec<Option<Row>> {
        vec![
            Some(self.row("", "Fit", "0", Act::Fit, cx).checked(self.zoom.is_none())),
            Some(self.row("", "Actual size", "1", Act::Actual, cx).checked(self.zoom == Some(1.))),
            Some(self.row("zoom-in", "Larger", "+", Act::Bigger, cx)),
            Some(self.row("zoom-out", "Smaller", "-", Act::Smaller, cx)),
        ]
    }

    /// Everything that is not in the bar. `wide`: the bar has the size, the turn and the trash.
    fn more(&self, wide: bool, w: &Window, cx: &Context<Self>) -> Vec<Option<Row>> {
        let row = |glyph, label: &'static str, key, act| Some(self.row(glyph, label, key, act, cx));
        let mut rows = vec![row("folder-open", "Open…", "Ctrl+O", Act::Open)];
        if self.file.is_none() { return rows }
        let picture = matches!(self.shown, Shown::Picture { .. } | Shown::Vector);
        let book = matches!(self.shown, Shown::Book(_));
        if !wide && (picture || book) {
            rows.push(None);
            rows.extend(self.sizes(cx));
            if matches!(self.shown, Shown::Picture { .. }) { rows.push(row("rotate-cw", "Turn", "R", Act::Turn)) }
        }
        if book {
            rows.extend([None, row("search", "Find", "Ctrl+F", Act::Find), row("book-open", "Go to a page", "Ctrl+G", Act::Page), row("check-check", "Select all", "Ctrl+A", Act::All)]);
            if self.picked.is_some() { rows.push(row("copy", "Copy", "Ctrl+C", Act::Copy)) }
        }
        if let Shown::Media { media, .. } = &self.shown {
            rows.extend([None, row("skip-back", "Back 10 seconds", "←", Act::Back), row("skip-forward", "On 10 seconds", "→", Act::On)]);
            if media.info.audio { rows.extend([row("volume-2", "Louder", "↑", Act::Louder), row("volume-1", "Quieter", "↓", Act::Quieter)]) }
        }
        let full = w.is_fullscreen();
        rows.extend([None, row("maximize", if full { "Leave full screen" } else { "Full screen" }, "F11", Act::Full), row("folder", "Show in Files", "", Act::Reveal), row("link", "Copy path", "Ctrl+Shift+C", Act::CopyPath)]);
        if !(wide && picture) { rows.extend([None, row("trash", "Move to the trash", "Delete", Act::Trash)]) }
        if let Some(facts) = self.facts() { rows.extend([None, Some(menu::row("", facts, "", |_, _| {}).off(true))]) }
        rows
    }

    /// `3000 × 2000 · 1.8 MB`
    fn facts(&self) -> Option<String> {
        let mut facts = vec![];
        if let Shown::Picture { size, .. } = &self.shown { facts.push(format!("{} × {}", size.0, size.1)) }
        if self.bytes > 0 { facts.push(weight(self.bytes)) }
        (!facts.is_empty()).then(|| facts.join(" · "))
    }

    /// The one bar: what is shown and which one of how many, or in a PDF the words to find.
    fn bar(&self, p: &Palette, w: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let bar = titlebar::bar("bar", w, cx);
        let (open, wide) = (menu::opened("more", w, cx), titlebar::content_bounds(w).size.width >= px(NARROW));
        let cx = &*cx;
        let act = |act: Act| cx.listener(move |this: &mut Viewer, _: &ClickEvent, w: &mut Window, cx: &mut Context<Viewer>| this.act(act, w, cx));
        let captions = titlebar::captions(w, p, |_, w, _| w.remove_window());
        let (viewer, other) = (cx.entity(), cx.entity());
        let more = menu::opens(opener("more", "ellipsis", "More", open, p), move |w, cx| { let viewer = viewer.clone(); viewer.update(cx, |viewer, cx| viewer.more(wide, w, cx)) });
        if let (Some(find), Shown::Book(pages)) = (&self.find, &self.shown) {
            let reading = pages.texts.len() < pages.sizes.len();
            let count = find.count();
            let some = count.is_some_and(|(_, count)| count > 0);
            let words = match count {
                None => String::new(),
                Some((_, 0)) if reading => "Looking…".into(),
                Some((_, 0)) if pages.texts.values().all(|text| text.letters.is_empty()) => "No text in this file".into(),
                Some((_, 0)) => "Nothing".into(),
                Some((now, count)) => format!("{now} of {count}{}", if reading { "…" } else { "" }),
            };
            return bar.child(field(&find.input, Some("search"), find.input.focus_handle(cx).is_focused(w), p).flex_1().min_w_0()
                    .child(div().flex_none().pr(px(10.)).text_size(px(size::SMALL)).text_color(p.muted).child(words)))
                .child(tool("find-before", "chevron-up", "Before  Shift+F3", some, p).on_click(act(Act::FindBefore)))
                .child(tool("find-next", "chevron-down", "Next  F3", some, p).on_click(act(Act::FindNext)))
                .child(tool("find-close", "x", "Close  Esc", true, p).on_click(cx.listener(|this, _, w, cx| this.close_find(w, cx))))
                .when(wide, |bar| bar.child(more)).children(captions);
        }
        let (place, many) = (self.place(), self.others.len() > 1);
        let pages = match &self.shown { Shown::Book(pages) if !pages.sizes.is_empty() => Some(pages.sizes.len()), _ => None };
        let hover = p.text;
        let place_name = match (pages, &self.page) {
            (Some(count), Some(input)) => Some(div().flex().flex_none().items_center().gap(px(6.)).text_color(p.muted)
                .child(field(input, None, true, p).h(px(size::CONTROL)).w(px(64.)).text_color(p.text)).child(format!("/ {count}")).into_any_element()),
            (Some(count), None) => Some(reachable(div().id("page"), p).role(Role::Button).aria_label("Go to a page").flex_none().px(px(4.)).py(px(2.)).ml(px(-4.)).rounded(px(4.)).cursor_pointer()
                .text_color(p.muted).hover(move |s| s.text_color(hover)).child(format!("{} / {count}", self.page_now() + 1)).tooltip(tip("Go to a page  Ctrl+G")).on_click(act(Act::Page)).into_any_element()),
            _ => place.filter(|_| many).map(|at| div().flex_none().text_color(p.muted).child(format!("{} of {}", at + 1, self.others.len())).into_any_element()),
        };
        let sized = matches!(self.shown, Shown::Picture { .. } | Shown::Vector | Shown::Book(_));
        let zoom = || {
            let hover = p.hover;
            let now = if self.zoom.is_none() { "Fit".to_owned() } else { format!("{:.0}%", self.scale(w) * 100.) };
            menu::opens(reachable(div().id("zoom"), p).role(Role::Button).aria_label("Size").flex().flex_none().items_center().gap(px(6.)).h(px(size::CONTROL)).pl(px(10.)).pr(px(6.)).rounded(px(size::RADIUS))
                .text_color(p.muted).hover(move |s| s.bg(hover)).child(now).child(icon("chevron-down", 14., p.muted)), move |_, cx| { let viewer = other.clone(); viewer.update(cx, |viewer, cx| viewer.sizes(cx)) })
        };
        let name = self.file.as_deref().map(display_name);
        bar.when(many, |bar| bar
                .child(tool("previous", "chevron-left", "Previous file  Ctrl+←", place.is_some_and(|at| at > 0), p).on_click(act(Act::Previous)))
                .child(tool("next", "chevron-right", "Next file  Ctrl+→", place.is_some_and(|at| at + 1 < self.others.len()), p).on_click(act(Act::Next))))
            .children(name.map(|name| div().id("name").flex().min_w_0().items_center().child(titlebar::title(name, w, p)).when_some(self.facts(), |el, facts| el.tooltip(tip(facts)))))
            .children(place_name)
            .child(div().flex_1())
            .when(sized && wide, |bar| bar.child(zoom()))
            .when(wide && matches!(self.shown, Shown::Picture { .. }), |bar| bar.child(tool("turn", "rotate-cw", "Turn  R", true, p).on_click(act(Act::Turn))))
            .when(wide && matches!(self.shown, Shown::Picture { .. } | Shown::Vector), |bar| bar.child(tool("trash", "trash", "Move to the trash  Delete", true, p).on_click(act(Act::Trash))))
            .when(matches!(self.shown, Shown::Book(_)), |bar| bar.child(tool("find", "search", "Find  Ctrl+F", true, p).on_click(act(Act::Find))))
            .child(more).children(captions)
    }

    /// Over the foot of a video, on a shadow of its own; under the name of a song.
    fn player(&self, p: &Palette, w: &Window, cx: &Context<Self>) -> Option<Div> {
        let Shown::Media { media, .. } = &self.shown else { return None };
        let video = media.info.width > 0;
        let ink = if video { white() } else { p.text };
        let over = if video { Palette { text: ink, muted: ink, accent: ink, faint: ink.opacity(0.6), hover: ink.opacity(0.14), selected: ink.opacity(0.34), page: black(), ..*p } } else { *p };
        let p = &over;
        let act = |act: Act| cx.listener(move |this: &mut Viewer, _: &ClickEvent, w: &mut Window, cx: &mut Context<Viewer>| this.act(act, w, cx));
        let length = media.info.duration;
        let playing = self.seek.map_or(media.playing(), |(_, _, playing)| playing);
        let (this, loud) = (cx.entity().downgrade(), cx.entity().downgrade());
        let level = if media.muted { 0. } else { self.level };
        let time = |text: String| div().flex_none().min_w(px(34.)).text_size(px(size::SMALL)).text_color(p.muted).child(text);
        let glyph = if playing { "pause" } else if media.ended { "rotate-ccw" } else { "play" };
        let bar = div().flex().items_center().gap(px(8.)).h(px(44.)).px(px(12.)).text_color(ink)
            .child(tool("play", glyph, if playing { "Pause  Space" } else { "Play  Space" }, true, p).on_click(act(Act::Play)))
            .child(time(clock(media.at)).text_right())
            .child(if length > 0. {
                slider("seek", "Position", (media.at / length) as f32, p, move |value, _, cx| { let _ = this.update(cx, |this, cx| { this.stir(cx); this.go_to(f64::from(value) * length, cx) }); }).into_any_element()
            } else { div().flex_1().into_any_element() })
            .when(length > 0., |bar| bar.child(time(clock(length))))
            .when(media.info.audio, |bar| bar.child(div().id("sound").flex().flex_none().items_center()
                .on_hover(cx.listener(|this, over: &bool, _, cx| { this.at_sound = *over; if *over { this.sound_open = true; cx.notify() } }))
                // The slider opens beside the icon when the pointer comes.
                .when(self.sound_open, |el| el.child(div().w(px(92.)).pr(px(8.)).flex().child(slider("volume", "Volume", level, p, move |value, _, cx| { let _ = loud.update(cx, |this, cx| { this.stir(cx); this.loud(value, cx) }); }))))
                .child(tool("mute", if level == 0. { "volume-x" } else if level < 0.5 { "volume-1" } else { "volume-2" }, "Mute  M", true, p).on_click(act(Act::Mute)))))
            .child(tool("full", if w.is_fullscreen() { "x" } else { "maximize" }, if w.is_fullscreen() { "Leave full screen  Esc" } else { "Full screen  F11" }, true, p).on_click(act(Act::Full)));
        let clear = black().opacity(0.);
        Some(div().absolute().left_0().right_0().bottom_0().flex().flex_col().justify_end()
            .when(video, |el| el.h(px(96.)).bg(linear_gradient(0., linear_color_stop(black().opacity(0.62), 0.), linear_color_stop(clear, 1.))))
            .child(bar.occlude()))
    }

    fn canvas(&mut self, dark: bool, p: &Palette, w: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let known = self.room.get().size;
        let room = self.room.clone();
        let entity = cx.entity().downgrade();
        let (moved, ended) = (entity.clone(), entity.clone());
        let measure = canvas(move |bounds, _, cx| {
            // The first picture of a window, and every change of its size, are drawn again with the size known.
            if room.replace(bounds).size != bounds.size { let _ = entity.update(cx, |_, cx| cx.notify()); }
        }, move |_, _, w, _| {
            // The window tells it: the pointer may leave the pages, and be let go anywhere.
            w.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| if phase.capture() { let _ = moved.update(cx, |this, cx| this.pick_to(event, cx)); });
            w.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| if phase.capture() && event.button == MouseButton::Left { let _ = ended.update(cx, |this, cx| this.pick_end(cx)); });
        }).absolute().size_full();
        let body = div().id("canvas").relative().flex_1().min_h_0().w_full().overflow_hidden().bg(if dark { black() } else if matches!(self.shown, Shown::Book(_)) { p.side } else { p.page }).child(measure);
        let scale = self.scale(w);
        let natural = self.natural(w);
        match &mut self.shown {
            Shown::Nothing => body.child(empty("image", "Nothing open", "Pictures, PDF files, music and videos. Drop one here, or choose it.", p)
                .child(button("choose", "Open a file", true, p).mt(px(12.)).on_click(cx.listener(|this, _, w, cx| this.act(Act::Open, w, cx))))),
            Shown::Loading => body.child(div().size_full().flex().items_center().justify_center().child(spinner("loading", 20., p.muted))),
            Shown::Failed(why) => body.child(empty("circle-alert", "This file cannot be shown", why.clone(), p)
                .child(button("reveal", "Show in Files", false, p).mt(px(12.)).on_click(cx.listener(|this, _, w, cx| this.act(Act::Reveal, w, cx))))),
            Shown::Picture { .. } | Shown::Vector => {
                let (width, height) = natural.map(|(width, height)| (width * scale, height * scale)).unwrap_or_default();
                let left = known.width / 2. - px(width / 2.) + self.shift.x;
                let top = known.height / 2. - px(height / 2.) + self.shift.y;
                let larger = px(width) > known.width || px(height) > known.height;
                let source = match &self.shown { Shown::Picture { image, .. } => img(image.clone()).object_fit(ObjectFit::Fill), _ => img(self.file.clone().unwrap_or_default()).object_fit(ObjectFit::Contain) };
                body.when(larger, |el| el.cursor(if self.grabbed.is_some() { CursorStyle::ClosedHand } else { CursorStyle::OpenHand }))
                    .child(source.id("picture").absolute().left(left).top(top).w(px(width)).h(px(height)))
                    .on_scroll_wheel(cx.listener(|this, event: &ScrollWheelEvent, w, cx| {
                        let by = f32::from(event.delta.pixel_delta(px(40.)).y);
                        if by != 0. { this.resize(this.scale(w) * (by / 260.).clamp(-0.5, 0.5).exp(), Some(event.position), w, cx) }
                    }))
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, event: &MouseDownEvent, w, cx| {
                        if event.click_count == 2 {
                            if this.zoom.is_some() { this.act(Act::Fit, w, cx) } else { this.resize(1., Some(event.position), w, cx) }
                        } else {
                            this.grabbed = Some((event.position, this.shift));
                        }
                        cx.notify();
                    }))
                    .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, w, cx| if let Some((from, shift)) = this.grabbed {
                        if event.pressed_button != Some(MouseButton::Left) { this.grabbed = None; return }
                        this.shift = shift + (event.position - from);
                        this.hold(w);
                        cx.notify();
                    }))
                    .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| { this.grabbed = None; cx.notify() }))
                    .on_mouse_down(MouseButton::Right, cx.listener(|this, event: &MouseDownEvent, w, cx| { let rows = this.more(false, w, cx); menu::show(rows, event.position, w, cx) }))
            }
            Shown::Book(_) => {
                let width = self.page_width();
                let (from, high) = (f32::from(-self.scroll.offset().y), f32::from(known.height));
                let factor = w.scale_factor();
                let Shown::Book(pages) = &mut self.shown else { return body };
                if pages.sizes.is_empty() { return body.child(div().size_full().flex().items_center().justify_center().child(spinner("loading", 20., p.muted))) }
                let seen = pages.seen(from, from + high.max(1.), width);
                // Sharp steps: a little more or less zoom does not draw everything again.
                let sharp = ((width * factor / 160.).ceil() as u32 * 160).min(4096);
                self.retired.extend(pages.want(seen.clone(), sharp));
                let total = pages.top(pages.sizes.len(), width);
                let zooms: Vec<f32> = seen.clone().map(|index| width / pages.sizes[index].0).collect();
                let written: Vec<bool> = seen.clone().map(|index| pages.texts.get(&index).is_some_and(|text| !text.letters.is_empty())).collect();
                let marks: Vec<_> = seen.clone().map(|index| self.marks(index)).collect();
                let Shown::Book(pages) = &self.shown else { return body };
                let across = (width + 48.).max(f32::from(known.width));
                let shown: Vec<_> = seen.zip(marks).zip(zooms.into_iter().zip(written)).map(|((index, marks), (zoom, written))| {
                    let image: Option<Image> = pages.drawn.get(&index).and_then(|(_, image)| image.clone());
                    let failed = pages.drawn.get(&index).is_some_and(|(_, image)| image.is_none());
                    div().absolute().left(px((across - width) / 2.)).top(px(pages.top(index, width))).w(px(width)).h(px(pages.height(index, width))).bg(white()).shadow(vec![BoxShadow { blur_radius: px(4.), ..BoxShadow::new(px(0.), px(1.), black().opacity(0.14)) }])
                        .map(|el| match image {
                            Some(image) => el.child(img(image).size_full().object_fit(ObjectFit::Fill)),
                            None => el.flex().items_center().justify_center().text_color(rgb(0x5b606d)).child(if failed { "This page cannot be drawn".to_owned() } else { (index + 1).to_string() }),
                        })
                        .when(written, |el| el.cursor(CursorStyle::IBeam))
                        // Paper is white in the dark too, and so are the colours over it.
                        .children(marks.into_iter().map(|([left, top, right, bottom], mark)| {
                            div().absolute().left(px(left * zoom)).top(px(top * zoom)).w(px((right - left) * zoom)).h(px((bottom - top) * zoom)).rounded(px(2.))
                                .bg(match mark { Mark::Found => rgba(0x2c54c02e), Mark::Now => rgba(0x2c54c073), Mark::Picked => rgba(0x2c54c040) })
                        }))
                }).collect();
                body.child(div().id("strip").absolute().size_full().overflow_scroll().track_scroll(&self.scroll)
                    .on_scroll_wheel(cx.listener(|this, event: &ScrollWheelEvent, w, cx| {
                        if event.modifiers.control {
                            let by = f32::from(event.delta.pixel_delta(px(40.)).y);
                            this.resize(this.scale(w) * (by / 260.).clamp(-0.5, 0.5).exp(), None, w, cx);
                            cx.stop_propagation();
                        }
                        cx.notify();
                    }))
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::pick))
                    .on_mouse_down(MouseButton::Right, cx.listener(|this, event: &MouseDownEvent, w, cx| { let rows = this.more(false, w, cx); menu::show(rows, event.position, w, cx) }))
                    .child(div().relative().w(px(across)).h(px(total)).children(shown)))
                    .vertical_scrollbar(&self.scroll)
            }
            Shown::Media { media, image } => {
                let sound = media.info.width == 0;
                let name = self.file.as_deref().map(display_name).unwrap_or_default();
                body.when(!sound, |el| el.bg(black()))
                    .when_some(image.clone(), |el, image| el.child(img(image).absolute().size_full().object_fit(ObjectFit::Contain)))
                    .when(sound, |el| el.child(div().size_full().flex().flex_col().items_center().justify_center().gap(px(16.)).p(px(24.)).pb(px(64.))
                        .child(icon("music", 48., p.faint))
                        .child(div().max_w_full().truncate().text_size(px(size::PAGE)).line_height(px(26.)).font_weight(FontWeight::SEMIBOLD).when(dark, |el| el.text_color(white())).child(name))))
                    .on_mouse_down(MouseButton::Right, cx.listener(|this, event: &MouseDownEvent, w, cx| { let rows = this.more(false, w, cx); menu::show(rows, event.position, w, cx) }))
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, event: &MouseDownEvent, w, cx| {
                        this.focus.focus(w, cx);
                        this.act(if event.click_count == 2 { Act::Full } else { Act::Play }, w, cx);
                    }))
            }
        }
    }
}

impl Render for Viewer {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        for image in self.retired.drain(..) { let _ = w.drop_image(image); }
        let p = Palette::system(w.appearance());
        theme::apply(&p, cx);
        if w.focused(cx).is_none() { self.focus.focus(w, cx) }
        let title = self.file.as_deref().map_or("Viewer".into(), |file| format!("{} - Viewer", display_name(file)));
        if title != self.title {
            w.set_window_title(&title);
            self.title = title;
        }
        let full = w.is_fullscreen();
        // What lies over a picture comes with the pointer and goes when it rests.
        let awake = self.moved.elapsed() < REST || menu::is_open(w, cx) || self.page.is_some() || self.find.is_some();
        let running = matches!(&self.shown, Shown::Media { media, .. } if media.info.width > 0 && media.playing()) && self.seek.is_none();
        let video = matches!(&self.shown, Shown::Media { media, .. } if media.info.width > 0);
        let line = matches!(self.shown, Shown::Book(_)) && titlebar::scrolled(&self.scroll);
        let bar = (!full || awake).then(|| self.bar(&p, w, cx).bg(p.page).when(line, |bar| bar.border_color(p.line)));
        let player = (awake || !running && !full || !video && !full).then(|| self.player(&p, w, cx)).flatten();
        let canvas = self.canvas(full, &p, w, cx);
        let foot = self.foot.as_ref().map(|(text, _)| {
            let undo = self.thrown.is_some().then(|| foot_action("undo", "Undo", &p).tooltip(tip("Undo  Ctrl+Z")).on_click(cx.listener(|this, _, w, cx| this.act(Act::Undo, w, cx))));
            foot_held(text.clone(), undo, &p, cx.listener(|this, over: &bool, _, _| if let Some((_, held)) = &mut this.foot { *held = *over })).when(player.is_some(), |el| el.bottom(px(60.)))
        });
        let trouble = self.note.as_ref().map(|(tone, text)| div().flex_none().px(px(size::GAP)).pb(px(4.)).child(
            banner(*tone, text.clone(), &p).child(small("dismiss", "x", "Dismiss", &p).on_click(cx.listener(|this, _, _, cx| { this.note = None; cx.notify() })))));
        let wash = p.selected;
        // In full screen the bar is over the picture too, which does not move when it comes.
        let (above, over) = if full { (None, bar) } else { (bar, None) };
        div().id("viewer").track_focus(&self.focus).on_key_down(cx.listener(Self::key))
            .relative().size_full().flex().flex_col().bg(p.page).text_color(p.text).font_family(varco_ui::assets::FONT).text_size(px(size::TEXT))
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, w, cx| {
                if video || w.is_fullscreen() { this.stir(cx) }
                // Not while the slider is held: the hand may leave it.
                if this.sound_open && !this.at_sound && event.pressed_button.is_none() { this.sound_open = false; cx.notify() }
            }))
            .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(wash))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| if let Some(path) = paths.paths().first() { this.open(path.clone(), cx) }))
            .children(above).children(trouble)
            .child(div().relative().flex_1().min_h_0().flex().flex_col().child(canvas).children(player).children(foot)
                .children(over.map(|bar| div().absolute().top_0().left_0().right_0().occlude().child(bar))))
            .children(titlebar::frame(w, cx, &p))
    }
}

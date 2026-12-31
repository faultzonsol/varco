//! How the window looks.

use crate::media::clock;
use crate::words::Mark;
use crate::{Act, Image, Shown, Viewer};
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::time::{Duration, Instant};
use varco_documents::transfer::display_name;
use varco_ui::controls::{banner, button, empty, field, icon, keys, opener, panel, slider, small, spinner, tip, tool};
use varco_ui::theme::{self, Palette, size};
use varco_ui::titlebar;

fn weight(bytes: u64) -> String {
    let mut value = bytes as f64;
    for unit in ["B", "KB", "MB"] {
        if value < 1000. { return if unit == "B" || value >= 10. { format!("{value:.0} {unit}") } else { format!("{value:.1} {unit}") } }
        value /= 1000.;
    }
    format!("{value:.1} GB")
}

impl Viewer {
    fn more(&mut self, at: Point<Pixels>, w: &mut Window, cx: &mut Context<Self>) {
        let p = Palette::system(w.appearance());
        let viewer = cx.entity();
        let mut rows = vec![Some(("folder-open", "Open…", "Ctrl+O", Act::Open))];
        if self.file.is_some() {
            let picture = matches!(self.shown, Shown::Picture { .. } | Shown::Vector);
            if picture || matches!(self.shown, Shown::Book(_)) {
                rows.extend([None, Some(("zoom-in", "Zoom in", "+", Act::Bigger)), Some(("zoom-out", "Zoom out", "-", Act::Smaller)), Some(("maximize", "Fit the window", "0", Act::Fit)), Some(("square", "Actual size", "1", Act::Actual))]);
            }
            if matches!(self.shown, Shown::Picture { .. }) { rows.push(Some(("rotate-cw", "Turn", "R", Act::Turn))) }
            if matches!(self.shown, Shown::Book(_)) { rows.extend([None, Some(("search", "Find…", "Ctrl+F", Act::Find)), Some(("book-open", "Go to page…", "Ctrl+G", Act::Page)), Some(("type", "Select all", "Ctrl+A", Act::All))]) }
            if self.picked.is_some() { rows.push(Some(("copy", "Copy", "Ctrl+C", Act::Copy))) }
            rows.extend([None, Some(("folder", "Show in Files", "", Act::Reveal)), Some(("link", "Copy path", "Ctrl+Shift+C", Act::CopyPath)), None, Some(("trash", "Move to the trash", "Delete", Act::Trash))]);
        }
        let menu = PopupMenu::build(w, cx, |menu, _, _| rows.into_iter().fold(menu.min_w(px(220.)), |menu, row| {
            let Some((glyph, label, key, act)) = row else { return menu.separator() };
            let viewer = viewer.clone();
            menu.item(PopupMenuItem::element(move |_, _| {
                div().flex().flex_1().items_center().gap(px(10.)).h(px(28.)).text_size(px(size::TEXT)).child(icon(glyph, 16., if act == Act::Trash { p.danger } else { p.muted }))
                    .child(div().flex_1().child(label)).child(div().pl(px(20.)).text_size(px(size::SMALL)).text_color(p.muted).child(keys(key)))
            }).on_click(move |_, w, cx| {
                let viewer = viewer.clone();
                w.defer(cx, move |w, cx| viewer.update(cx, |viewer, cx| { viewer.menu = None; viewer.act(act, w, cx) }));
            }))
        }));
        let closed = cx.subscribe_in(&menu, w, |this, _, _: &DismissEvent, w, cx| {
            this.menu = None;
            if this.page.is_none() && this.find.is_none() { this.focus.focus(w, cx) }
            cx.notify();
        });
        // Once the press that opened it is over: the press gives the focus to what is under it.
        let handle = menu.focus_handle(cx);
        w.defer(cx, move |w, cx| handle.focus(w, cx));
        self.menu = Some((at, menu, closed));
        cx.notify();
    }

    fn toolbar(&self, wide: bool, p: &Palette, w: &Window, cx: &Context<Self>) -> Div {
        let act = |act: Act| cx.listener(move |this: &mut Viewer, _: &ClickEvent, w: &mut Window, cx: &mut Context<Viewer>| this.act(act, w, cx));
        let place = self.place();
        let mut facts = vec![];
        if let Shown::Picture { size, .. } = &self.shown { facts.push(format!("{} × {}", size.0, size.1)) }
        if self.bytes > 0 { facts.push(weight(self.bytes)) }
        if let Some(at) = place && self.others.len() > 1 { facts.push(format!("{} of {}", at + 1, self.others.len())) }
        let sized = matches!(self.shown, Shown::Picture { .. } | Shown::Vector | Shown::Book(_));
        let name = self.file.as_deref().map(display_name).unwrap_or_default();
        div().flex().flex_none().items_center().gap(px(4.)).h(px(52.)).px(px(12.)).border_b_1().border_color(p.line).bg(p.page)
            .child(tool("open", "folder-open", "Open  Ctrl+O", true, p).on_click(act(Act::Open)))
            .when(self.others.len() > 1, |bar| bar
                .child(tool("previous", "chevron-left", "Previous file  Ctrl+←", place.is_some_and(|at| at > 0), p).on_click(act(Act::Previous)))
                .child(tool("next", "chevron-right", "Next file  Ctrl+→", place.is_some_and(|at| at + 1 < self.others.len()), p).on_click(act(Act::Next))))
            .child(div().flex_1().min_w_0().flex().flex_col().px(px(8.))
                .child(div().truncate().font_weight(FontWeight::MEDIUM).child(name))
                .child(div().truncate().text_size(px(size::SMALL)).text_color(p.muted).child(facts.join("  ·  "))))
            .when_some(match &self.shown { Shown::Book(pages) if !pages.sizes.is_empty() => Some(pages.sizes.len()), _ => None }, |bar, count| bar.child(match &self.page {
                Some(input) => div().flex().items_center().w(px(110.)).h(px(size::CONTROL)).rounded(px(size::RADIUS)).border_1().border_color(p.accent).bg(p.field).child(Input::new(input).appearance(false).text_size(px(size::TEXT))).child(div().flex_none().pr(px(9.)).text_color(p.muted).child(format!("/ {count}"))).into_any_element(),
                None => button("page", format!("{} / {count}", self.page_now() + 1), false, p).tooltip(tip("Go to page  Ctrl+G")).on_click(act(Act::Page)).into_any_element(),
            }))
            .when(matches!(self.shown, Shown::Book(_)), |bar| bar.child(tool("find", "search", "Find  Ctrl+F", true, p).on_click(act(Act::Find))))
            .when(sized, |bar| bar
                .child(tool("smaller", "zoom-out", "Zoom out  -", true, p).on_click(act(Act::Smaller)))
                .when(wide, |bar| bar.child(button("zoom", if self.zoom.is_none() { "Fit".into() } else { format!("{:.0}%", self.scale(w) * 100.) }, false, p).px(px(0.)).w(px(58.)).tooltip(tip(if self.zoom.is_none() { "Actual size  1" } else { "Fit the window  0" })).on_click(act(if self.zoom.is_none() { Act::Actual } else { Act::Fit }))))
                .child(tool("bigger", "zoom-in", "Zoom in  +", true, p).on_click(act(Act::Bigger))))
            .when(matches!(self.shown, Shown::Picture { .. }), |bar| bar.child(tool("turn", "rotate-cw", "Turn  R", true, p).on_click(act(Act::Turn))))
            .when(self.file.is_some(), |bar| bar
                .child(tool("trash", "trash", "Move to the trash  Delete", true, p).on_click(act(Act::Trash)))
                .child(tool("full", "maximize", "Full screen  F11", true, p).on_click(act(Act::Full))))
            .child(opener("more", "ellipsis", "More", self.menu.is_some(), p).on_click(cx.listener(|this, event: &ClickEvent, w, cx| this.more(event.position() - point(px(220.), px(-16.)), w, cx))))
    }

    /// Over the pages, at the right: what to find, which one this is, and the ones before and after.
    fn finder(&self, p: &Palette, w: &Window, cx: &Context<Self>) -> Option<Div> {
        let find = self.find.as_ref()?;
        let Shown::Book(pages) = &self.shown else { return None };
        let act = |act: Act| cx.listener(move |this: &mut Viewer, _: &ClickEvent, w: &mut Window, cx: &mut Context<Viewer>| this.act(act, w, cx));
        let reading = pages.texts.len() < pages.sizes.len();
        let count = find.count();
        let some = count.is_some_and(|(_, count)| count > 0);
        let words = match count {
            None => String::new(),
            Some((_, 0)) if reading => "Looking…".into(),
            Some((_, 0)) if pages.texts.values().all(|text| text.letters.is_empty()) => "No text in this file".into(),
            Some((_, 0)) => "Not found".into(),
            Some((now, count)) => format!("{now} of {count}{}", if reading { "…" } else { "" }),
        };
        Some(panel(p).absolute().top(px(10.)).right(px(18.)).max_w(relative(0.95)).flex_row().items_center().gap(px(2.)).p(px(6.))
            .child(field(&find.input, Some("search"), find.input.focus_handle(cx).is_focused(w), p).w(px(210.)))
            .child(div().flex_none().min_w(px(70.)).px(px(8.)).text_size(px(size::SMALL)).text_color(p.muted).child(words))
            .child(small("find-before", "chevron-up", "Before  Shift+F3", p).when(!some, |el| el.opacity(0.4)).on_click(act(Act::FindBefore)))
            .child(small("find-next", "chevron-down", "Next  F3", p).when(!some, |el| el.opacity(0.4)).on_click(act(Act::FindNext)))
            .child(small("find-close", "x", "Close  Esc", p).on_click(cx.listener(|this, _, w, cx| this.close_find(w, cx)))))
    }

    fn player(&self, p: &Palette, w: &Window, cx: &Context<Self>) -> Option<Div> {
        let Shown::Media { media, .. } = &self.shown else { return None };
        let act = |act: Act| cx.listener(move |this: &mut Viewer, _: &ClickEvent, w: &mut Window, cx: &mut Context<Viewer>| this.act(act, w, cx));
        let length = media.info.duration;
        let playing = self.seek.map_or(media.playing(), |(_, _, playing)| playing);
        let (this, loud) = (cx.entity().downgrade(), cx.entity().downgrade());
        let level = if media.muted { 0. } else { self.level };
        let main = button("play", "", true, p).px(px(0.)).size(px(40.)).rounded_full().tooltip(tip(if playing { "Pause  Space" } else { "Play  Space" }))
            .child(icon(if playing { "pause" } else if media.ended { "rotate-ccw" } else { "play" }, 18., p.on_fill)).on_click(act(Act::Play));
        Some(div().flex().flex_none().items_center().gap(px(6.)).h(px(64.)).px(px(16.)).border_t_1().border_color(p.line).bg(p.side)
            .child(tool("back", "skip-back", "Back 10 seconds  ←", true, p).on_click(act(Act::Back)))
            .child(main)
            .child(tool("on", "skip-forward", "On 10 seconds  →", true, p).on_click(act(Act::On)))
            .child(div().flex_none().min_w(px(44.)).text_right().text_size(px(size::SMALL)).text_color(p.muted).child(clock(media.at)))
            .child(if length > 0. {
                slider("seek", "Position", (media.at / length) as f32, p, move |value, _, cx| { let _ = this.update(cx, |this, cx| this.go_to(f64::from(value) * length, cx)); }).into_any_element()
            } else { div().flex_1().into_any_element() })
            .child(div().flex_none().min_w(px(44.)).text_size(px(size::SMALL)).text_color(p.muted).child(if length > 0. { clock(length) } else { String::new() }))
            .when(media.info.audio, |bar| bar
                .child(tool("mute", if level == 0. { "volume-x" } else if level < 0.5 { "volume-1" } else { "volume-2" }, "Mute  M", true, p).on_click(act(Act::Mute)))
                .child(div().flex().flex_none().w(px(92.)).child(slider("volume", "Volume", level, p, move |value, _, cx| { let _ = loud.update(cx, |this, cx| this.loud(value, cx)); }))))
            .when(w.is_fullscreen(), |bar| bar.child(tool("leave", "x", "Leave full screen  Esc", true, p).on_click(act(Act::Full)))))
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
        let body = div().id("canvas").relative().flex_1().min_h_0().w_full().overflow_hidden().bg(if dark { black() } else { p.page }).child(measure);
        let scale = self.scale(w);
        let natural = self.natural(w);
        match &mut self.shown {
            Shown::Nothing => body.child(empty("image", "Nothing open", "Pictures, PDF files, music and videos. Drop one here, or choose it.", p)
                .child(button("choose", "Open a file", true, p).mt(px(14.)).on_click(cx.listener(|this, _, w, cx| this.act(Act::Open, w, cx))))),
            Shown::Loading => body.child(div().size_full().flex().items_center().justify_center().child(spinner("loading", 24., p.muted))),
            Shown::Failed(why) => body.child(empty("circle-alert", "This file cannot be shown", why.clone(), p)
                .child(button("reveal", "Show in Files", false, p).mt(px(14.)).on_click(cx.listener(|this, _, w, cx| this.act(Act::Reveal, w, cx))))),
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
            }
            Shown::Book(_) => {
                let width = self.page_width();
                let (from, high) = (f32::from(-self.scroll.offset().y), f32::from(known.height));
                let factor = w.scale_factor();
                let Shown::Book(pages) = &mut self.shown else { return body };
                if pages.sizes.is_empty() { return body.child(div().size_full().flex().items_center().justify_center().child(spinner("loading", 24., p.muted))) }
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
                    div().absolute().left(px((across - width) / 2.)).top(px(pages.top(index, width))).w(px(width)).h(px(pages.height(index, width))).bg(white()).border_1().border_color(p.line)
                        .map(|el| match image {
                            Some(image) => el.child(img(image).size_full().object_fit(ObjectFit::Fill)),
                            None => el.flex().items_center().justify_center().text_color(rgb(0x5b606d)).child(if failed { "This page cannot be drawn".to_owned() } else { (index + 1).to_string() }),
                        })
                        .when(written, |el| el.cursor(CursorStyle::IBeam))
                        // Paper is white in the dark too, and so are the colours over it.
                        .children(marks.into_iter().map(|([left, top, right, bottom], mark)| {
                            div().absolute().left(px(left * zoom)).top(px(top * zoom)).w(px((right - left) * zoom)).h(px((bottom - top) * zoom)).rounded(px(2.))
                                .bg(match mark { Mark::Found => rgba(0xffc80059), Mark::Now => rgba(0xff7a0080), Mark::Picked => rgba(0x2f6fed4d) })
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
                    .on_mouse_down(MouseButton::Right, cx.listener(|this, event: &MouseDownEvent, w, cx| this.more(event.position, w, cx)))
                    .child(div().relative().w(px(across)).h(px(total)).children(shown)))
                    .children(self.finder(p, w, cx))
            }
            Shown::Media { media, image } => {
                let sound = media.info.width == 0;
                let name = self.file.as_deref().map(display_name).unwrap_or_default();
                body.when(!sound, |el| el.bg(black()))
                    .when_some(image.clone(), |el, image| el.child(img(image).absolute().size_full().object_fit(ObjectFit::Contain)))
                    .when(sound, |el| el.child(div().size_full().flex().flex_col().items_center().justify_center().gap(px(18.)).p(px(24.))
                        .child(div().flex().items_center().justify_center().size(px(132.)).rounded(px(28.)).bg(p.selected).child(icon("music", 56., p.accent)))
                        .child(div().max_w_full().truncate().text_size(px(size::PAGE)).font_weight(FontWeight::MEDIUM).when(dark, |el| el.text_color(white())).child(name))))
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
        if w.focused(cx).is_none() && self.menu.is_none() { self.focus.focus(w, cx) }
        let title = self.file.as_deref().map_or("Viewer".into(), |file| format!("{} - Viewer", display_name(file)));
        if title != self.title {
            w.set_window_title(&title);
            self.title = title.clone();
        }
        let full = w.is_fullscreen();
        // In full screen the tools come with the pointer and go when it rests.
        let tools = !full || self.moved.elapsed() < Duration::from_millis(2500) || self.menu.is_some() || self.page.is_some() || self.find.is_some();
        let wide = titlebar::content_bounds(w).size.width >= px(640.);
        let bar = tools.then(|| self.toolbar(wide, &p, w, cx));
        let player = tools.then(|| self.player(&p, w, cx)).flatten();
        let canvas = self.canvas(full, &p, w, cx);
        let note = self.note.as_ref().map(|(tone, text)| div().absolute().left_0().right_0().bottom(px(if player.is_some() { 76. } else { 14. })).flex().justify_center().px(px(14.)).child(
            div().rounded(px(size::RADIUS)).bg(p.over).shadow(varco_ui::controls::shadow(&p)).occlude().child(banner(*tone, text.clone(), &p)
                .when(self.thrown.is_some(), |el| el.child(button("undo", "Undo", false, &p).h(px(26.)).tooltip(tip("Undo  Ctrl+Z")).on_click(cx.listener(|this, _, w, cx| this.act(Act::Undo, w, cx)))))
                .child(small("dismiss", "x", "Dismiss", &p).on_click(cx.listener(|this, _, _, cx| { this.note = None; this.thrown = None; cx.notify() }))))));
        let menu = self.menu.as_ref().map(|(at, menu, _)| deferred(anchored().position(*at).snap_to_window_with_margin(px(8.)).child(menu.clone())).with_priority(2));
        let wash = p.selected;
        let body = if full {
            // Over the picture, which does not move when they come.
            div().relative().flex_1().min_h_0().flex().flex_col().child(canvas)
                .children(bar.map(|bar| div().absolute().top_0().left_0().right_0().occlude().child(bar)))
                .children(player.map(|bar| div().absolute().bottom_0().left_0().right_0().occlude().child(bar)))
        } else {
            div().relative().flex_1().min_h_0().flex().flex_col().children(bar).child(canvas).children(player)
        };
        div().id("viewer").track_focus(&self.focus).on_key_down(cx.listener(Self::key))
            .size_full().flex().flex_col().bg(p.page).text_color(p.text).font_family(varco_ui::assets::FONT).text_size(px(size::TEXT))
            .on_mouse_move(cx.listener(|this, _, w, cx| if w.is_fullscreen() {
                let hidden = this.moved.elapsed() >= Duration::from_millis(2500);
                this.moved = Instant::now();
                if hidden { cx.notify() }
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_millis(2600)).await;
                    let _ = this.update(cx, |this, cx| if this.moved.elapsed() >= Duration::from_millis(2500) { cx.notify() });
                }).detach();
            }))
            .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(wash))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| if let Some(path) = paths.paths().first() { this.open(path.clone(), cx) }))
            .when(titlebar::visible(w) && !full, |el| el.child(titlebar::titled(w, cx, &p, title, None, |_, w, _| w.remove_window())))
            .child(body.children(note)).children(menu)
            .children(titlebar::frame(w, cx, &p))
    }
}

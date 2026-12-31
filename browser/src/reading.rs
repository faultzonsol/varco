//! The reading view: the article of a page as plain text, in the window's own type. The text comes
//! from a script in the page (`reading.js`), so it is a stranger's: it is only ever shown as text,
//! and nothing is loaded for it.

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::{Deserialize, Serialize};

use crate::address;
use crate::shell::Shell;
use crate::store::store;
use crate::theme::Palette;
use crate::ui::{Reach as _, small, tool};

const SCRIPT: &str = include_str!("reading.js");
/// The longest answer read.
const LONGEST: usize = 4_000_000;
const SIZES: std::ops::RangeInclusive<f32> = 14.0..=28.0;
const WIDTHS: [f32; 3] = [560.0, 700.0, 900.0];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Paper {
    /// As the window.
    #[default]
    Window,
    Light,
    Sepia,
    Dark,
}

/// How the person likes to read.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Reading {
    pub size: f32,
    /// Its place among the widths.
    pub width: usize,
    pub paper: Paper,
}

impl Default for Reading {
    fn default() -> Self {
        Reading { size: 18.0, width: 1, paper: Paper::Window }
    }
}

#[derive(Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Article {
    title: String,
    by: String,
    blocks: Vec<Block>,
}

#[derive(Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
struct Block {
    #[serde(rename = "t")]
    kind: Kind,
    /// The level of a heading, or the number of a list's item.
    n: i64,
    deep: usize,
    #[serde(rename = "s")]
    parts: Vec<Part>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Head,
    Item,
    Quote,
    Note,
    Code,
    #[default]
    #[serde(other)]
    Text,
}

/// The words, how they are written (1 bold, 2 italic, 4 code), and where they lead.
#[derive(Debug, Default, PartialEq, Deserialize)]
struct Part(String, u8, String);

impl Article {
    fn read(answer: &str) -> Option<Article> {
        let mut article: Article = (answer.len() <= LONGEST).then(|| serde_json::from_str(answer).ok()).flatten()?;
        // The page's title is above it already.
        if article.blocks.first().is_some_and(|block| block.kind == Kind::Head && block.text() == article.title) {
            article.blocks.remove(0);
        }
        (!article.blocks.is_empty()).then_some(article)
    }

    /// All of it, to be copied.
    fn text(&self) -> String {
        let lines = self.blocks.iter().map(|block| match block.kind {
            Kind::Item if block.n > 0 => format!("{}. {}", block.n, block.text()),
            Kind::Item => format!("• {}", block.text()),
            _ => block.text(),
        });
        std::iter::once(self.title.clone()).chain(lines).collect::<Vec<_>>().join("\n\n")
    }

    fn minutes(&self) -> usize {
        let words: usize = self.blocks.iter().flat_map(|block| &block.parts).map(|part| part.0.split_whitespace().count()).sum();
        words.div_ceil(230).max(1)
    }
}

impl Block {
    fn text(&self) -> String {
        self.parts.iter().map(|part| part.0.as_str()).collect()
    }
}

/// What the page is asked: whether it has an article, or the article.
pub fn script(probe: bool) -> String {
    format!("{SCRIPT}({probe})")
}

fn paper(paper: Paper, window: &Palette) -> Palette {
    match paper {
        Paper::Window => *window,
        Paper::Light => Palette::light(),
        Paper::Dark => Palette::dark(),
        Paper::Sepia => Palette {
            page: rgb(0xf6ecd9).into(),
            side: rgb(0xeee0c6).into(),
            text: rgb(0x3b2f20).into(),
            muted: rgb(0x6f5d45).into(),
            line: rgba(0x3b2f2026).into(),
            hover: rgba(0x3b2f2014).into(),
            selected: rgba(0x3b2f2026).into(),
            accent: rgb(0x8a4b12).into(),
            fill: rgb(0x3b2f20).into(),
            on_fill: rgb(0xf6ecd9).into(),
            found: rgba(0x8a4b1229).into(),
            ..Palette::light()
        },
    }
}

impl Shell {
    /// Into the reading view of the page on screen, or out of it.
    pub fn toggle_reading(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tab().article.is_some() {
            return self.leave_reading(window, cx);
        }
        let at = self.active;
        if let Some(page) = self.page().filter(|_| self.tabs[at].readable) {
            let asked = page.update(cx, |page, cx| page.evaluate(script(false), cx));
            self.tabs[at].reading_asked = Some(asked);
        }
    }

    pub fn leave_reading(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.active;
        self.tabs[at].article = None;
        self.leave_address(window, cx);
    }

    /// The page answered one of the two questions.
    pub fn reading_answered(&mut self, at: usize, id: u64, answer: Result<String, String>, window: &mut Window, cx: &mut Context<Self>) {
        let tab = &mut self.tabs[at];
        if tab.probe == Some(id) {
            tab.probe = None;
            tab.readable = answer.is_ok_and(|answer| !answer.is_empty());
        } else if tab.reading_asked == Some(id) {
            tab.reading_asked = None;
            tab.article = answer.ok().and_then(|answer| Article::read(&answer)).map(Rc::new);
            tab.reading_scroll = ScrollHandle::new();
            if self.tabs[at].article.is_none() {
                self.tabs[at].readable = false;
                self.notify("There is no article to read on this page".into(), cx);
            } else if at == self.active && !self.addressing {
                self.focus.focus(window, cx);
            }
        }
        cx.notify();
    }

    /// The keys that move a page move the article; true if it was one of them.
    pub fn reading_key(&mut self, stroke: &Keystroke, cx: &mut Context<Self>) -> bool {
        if self.tab().article.is_none() || stroke.modifiers.control || stroke.modifiers.alt || stroke.modifiers.platform {
            return false;
        }
        let scroll = &self.tab().reading_scroll;
        let (high, most) = (scroll.bounds().size.height, scroll.max_offset().y);
        let now = -scroll.offset().y;
        let to = match stroke.key.as_str() {
            "down" => now + px(60.0),
            "up" => now - px(60.0),
            "space" if stroke.modifiers.shift => now - high * 0.9,
            "pagedown" | "space" => now + high * 0.9,
            "pageup" => now - high * 0.9,
            "home" => px(0.0),
            "end" => most,
            _ => return false,
        };
        scroll.set_offset(point(px(0.0), -to.max(px(0.0)).min(most)));
        cx.notify();
        true
    }

    fn set_reading(&mut self, act: impl Fn(&mut Reading), cx: &mut Context<Self>) {
        store(cx).update(cx, |store, cx| {
            act(&mut store.settings.reading);
            store.save_settings();
            cx.notify();
        });
    }

    pub fn render_article(&mut self, article: Rc<Article>, cx: &mut Context<Self>) -> AnyElement {
        let set = store(cx).read(cx).settings.reading.clone();
        let p = paper(set.paper, &self.palette);
        let size = set.size.clamp(*SIZES.start(), *SIZES.end());
        let width = WIDTHS[set.width.min(WIDTHS.len() - 1)];
        let site = address::host(&self.tab().url);
        let minutes = article.minutes();
        let more = [article.by.clone(), site, format!("{minutes} min")].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join("  ·  ");
        let blocks: Vec<AnyElement> = article.blocks.iter().enumerate().map(|(n, block)| self.render_block(n, block, size, &p, cx)).collect();
        div()
            .id("reading")
            .relative()
            .size_full()
            .bg(p.page)
            .text_color(p.text)
            .child(
                div()
                    .id("article")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.tab().reading_scroll)
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(
                        div()
                            .w_full()
                            .max_w(px(width + 64.0))
                            .px(px(32.0))
                            .pt(px(72.0))
                            .pb(px(120.0))
                            .flex()
                            .flex_col()
                            .child(div().text_size(px(size * 1.9)).line_height(px(size * 2.3)).font_weight(FontWeight::SEMIBOLD).child(article.title.clone()))
                            .child(div().pt(px(12.0)).pb(px(14.0)).mb(px(14.0)).border_b_1().border_color(p.line).text_size(px(13.5)).text_color(p.muted).child(more))
                            .children(blocks),
                    ),
            )
            .child(div().absolute().top(px(12.0)).right(px(20.0)).child(self.reading_bar(&set, &p, cx)))
            .into_any_element()
    }

    /// The size of the letters, the width, the paper, a copy, and the way out.
    fn reading_bar(&self, set: &Reading, p: &Palette, cx: &mut Context<Self>) -> Div {
        let papers = [(Paper::Window, "Same as the window"), (Paper::Light, "Light"), (Paper::Sepia, "Sepia"), (Paper::Dark, "Dark")].map(|(one, label)| {
            let look = paper(one, &self.palette);
            let on = set.paper == one;
            div()
                .id(label)
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(22.0))
                .rounded(px(11.0))
                .border_1()
                .border_color(if on { p.accent } else { p.faint.opacity(0.6) })
                .when(on, |el| el.border_2())
                .bg(look.page)
                .text_color(look.text)
                .text_size(px(11.0))
                .child(if one == Paper::Window { "A" } else { "" })
                .tooltip(crate::ui::tip(label))
                .reach(p)
                .on_click(cx.listener(move |this, _, _, cx| this.set_reading(|set| set.paper = one, cx)))
        });
        let split = || div().w(px(1.0)).h(px(18.0)).mx(px(4.0)).bg(p.line);
        div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .h(px(40.0))
            .px(px(6.0))
            .rounded(px(12.0))
            .border_1()
            .border_color(p.line)
            .bg(p.page)
            .occlude()
            .child(small("r-less", "a-arrow-down", "Smaller text", p).size(px(28.0)).on_click(cx.listener(|this, _, _, cx| this.set_reading(|set| set.size = (set.size - 1.0).max(*SIZES.start()), cx))))
            .child(small("r-more", "a-arrow-up", "Larger text", p).size(px(28.0)).on_click(cx.listener(|this, _, _, cx| this.set_reading(|set| set.size = (set.size + 1.0).min(*SIZES.end()), cx))))
            .child(small("r-wide", "columns-2", "Change the width", p).size(px(28.0)).on_click(cx.listener(|this, _, _, cx| this.set_reading(|set| set.width = (set.width + 1) % WIDTHS.len(), cx))))
            .child(split())
            .children(papers)
            .child(split())
            .child(small("r-copy", "copy", "Copy the text", p).size(px(28.0)).on_click(cx.listener(|this, _, _, cx| {
                if let Some(article) = &this.tab().article {
                    cx.write_to_clipboard(ClipboardItem::new_string(article.text()));
                    this.notify("Text copied".into(), cx);
                }
            })))
            .child(tool("r-close", "x", "Back to the page (Esc)", true, p).size(px(28.0)).on_click(cx.listener(|this, _, window, cx| this.leave_reading(window, cx))))
    }

    fn render_block(&self, n: usize, block: &Block, size: f32, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let mut text = String::new();
        let mut looks = Vec::new();
        let mut links: Vec<(std::ops::Range<usize>, String)> = Vec::new();
        for Part(words, style, href) in &block.parts {
            let at = text.len()..text.len() + words.len();
            text += words;
            let link = href.starts_with("https://") || href.starts_with("http://");
            if *style != 0 || link {
                let look = HighlightStyle {
                    color: link.then_some(p.accent),
                    font_weight: (style & 1 != 0).then_some(FontWeight::SEMIBOLD),
                    font_style: (style & 2 != 0).then_some(FontStyle::Italic),
                    background_color: (style & 4 != 0 && block.kind != Kind::Code).then_some(p.hover),
                    ..HighlightStyle::default()
                };
                looks.push((at.clone(), look));
            }
            if link && !at.is_empty() {
                links.push((at, href.clone()));
            }
        }
        let words = StyledText::new(text).with_highlights(looks);
        let words: AnyElement = if links.is_empty() {
            words.into_any_element()
        } else {
            let (places, urls): (Vec<_>, Vec<_>) = links.into_iter().unzip();
            let shell = cx.weak_entity();
            InteractiveText::new(("words", n), words)
                .on_click(places, move |link, window, cx| {
                    let url = urls[link].clone();
                    let aside = window.modifiers().secondary();
                    let _ = shell.update(cx, |shell, cx| if aside { shell.open_tab(&url, 0, true, window, cx); } else { shell.go(&url, window, cx) });
                })
                .into_any_element()
        };
        let line = |scale: f32, high: f32| div().w_full().min_w_0().text_size(px(size * scale)).line_height(px(size * high));
        match block.kind {
            Kind::Head => {
                let scale = [1.6, 1.4, 1.2, 1.05][(block.n.clamp(1, 4) - 1) as usize];
                line(scale, scale * 1.35).pt(px(size * 1.3)).pb(px(size * 0.2)).font_weight(FontWeight::SEMIBOLD).child(words).into_any_element()
            }
            Kind::Item => {
                let mark = if block.n > 0 { format!("{}.", block.n) } else { "•".into() };
                line(1.0, 1.65).flex().pt(px(size * 0.35)).pl(px(size * 1.2 * block.deep.saturating_sub(1).min(5) as f32)).child(div().flex_none().w(px(size * 1.7)).text_color(p.muted).child(mark)).child(div().flex_1().min_w_0().child(words)).into_any_element()
            }
            Kind::Quote => line(1.0, 1.65).mt(px(size)).pl(px(size)).border_l_2().border_color(p.accent.opacity(0.5)).text_color(p.muted).child(words).into_any_element(),
            Kind::Note => line(0.82, 1.35).pt(px(size * 0.7)).text_color(p.muted).child(words).into_any_element(),
            Kind::Code => div()
                .id(("code", n))
                .w_full()
                .mt(px(size))
                .p(px(size * 0.8))
                .rounded(px(10.0))
                .bg(p.page)
                .border_1()
                .border_color(p.line)
                .overflow_x_scroll()
                .text_size(px(size * 0.82))
                .line_height(px(size * 1.35))
                .font_family(if cfg!(windows) { "Consolas" } else if cfg!(target_os = "macos") { "Menlo" } else { "monospace" })
                .child(words)
                .into_any_element(),
            Kind::Text => line(1.0, 1.7).pt(px(size)).child(words).into_any_element(),
        }
    }
}

#[cfg(test)]
mod tests {
    use core::prelude::v1::test;

    use super::*;

    #[test]
    fn an_article_is_read_and_a_strange_answer_is_not() {
        let answer = r#"{"title": "Arches", "by": "Ada", "lang": "en", "blocks": [
            {"t": "head", "n": 1, "s": [["Arches", 0, ""]]},
            {"t": "text", "s": [["They hold ", 0, ""], ["themselves", 1, "https://a.org/"], [" up.", 0, ""]]},
            {"t": "item", "n": 2, "deep": 1, "s": [["Second", 0, ""]]},
            {"t": "table", "s": [["Something new", 0, ""]]}]}"#;
        let article = Article::read(answer).unwrap();
        assert_eq!(article.text(), "Arches\n\nThey hold themselves up.\n\n2. Second\n\nSomething new");
        assert_eq!((article.blocks.len(), article.blocks[2].kind, article.minutes()), (3, Kind::Text, 1));
        for answer in ["", "yes", "[]", r#"{"title": "x"}"#, r#"{"blocks": [{"s": "x"}]}"#, r#"{"blocks": [{"s": [["x", 900, ""]]}]}"#] {
            assert_eq!(Article::read(answer), None, "{answer}");
        }
    }
}

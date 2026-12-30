//! Draw only the page the host requests. Create and use a book on its worker thread.
pub use hayro::RenderCache;
pub use hayro::hayro_interpret::InterpreterCache as TextCache;
use hayro::hayro_interpret::font::{Glyph, GlyphRun};
use hayro::hayro_interpret::hayro_cmap::{BfString, WritingMode};
use hayro::hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps,
    InterpreterSettings, SoftMask, TransformExt, interpret_page,
};
use hayro::kurbo::{BezPath, Point, Rect, Vec2};
use hayro::{
    PixmapSettings, RenderSettings, hayro_syntax::Pdf, render, vello_cpu::color::palette::css::WHITE,
};
use std::collections::HashSet;
use std::ops::Range;
use std::sync::Arc;

pub struct Book {
    pdf: Pdf,
    settings: InterpreterSettings,
    pub sizes: Vec<(f32, f32)>,
}

pub struct Raster {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

impl Book {
    pub fn open(bytes: Vec<u8>) -> Result<Self, String> {
        let pdf = Pdf::new(Arc::new(bytes)).map_err(|e| format!("Could not open PDF ({e:?})"))?;
        let sizes: Vec<_> = pdf
            .pages()
            .iter()
            .map(|page| page.render_dimensions())
            .collect();
        if sizes.is_empty() {
            return Err("This PDF has no pages".into());
        }
        Ok(Self {
            pdf,
            settings: InterpreterSettings::default(),
            sizes,
        })
    }

    pub fn page<'a>(&'a self, cache: &RenderCache<'a>, index: usize, width: u32) -> Option<Raster> {
        let &(w, h) = self.sizes.get(index)?;
        if !(w > 0. && h > 0. && w.is_finite() && h.is_finite()) {
            return None;
        }
        let zoom = (width.min(4096) as f32 / w).min(8192. / h);
        let pixmap = render(
            self.pdf.pages().get(index)?,
            cache,
            &self.settings,
            &RenderSettings::default(),
            &PixmapSettings {
                x_scale: zoom,
                y_scale: zoom,
                bg_color: WHITE,
            },
        );
        let mut bgra = pixmap.data_as_u8_slice().to_vec();
        for p in bgra.chunks_exact_mut(4) {
            p.swap(0, 2)
        }
        Some(Raster {
            width: pixmap.width() as u32,
            height: pixmap.height() as u32,
            bgra,
        })
    }

    /// The words of a page, those over a scanned picture too. A page without any has an empty text.
    pub fn text<'a>(&'a self, cache: &TextCache<'a>, index: usize) -> Option<Text> {
        let page = self.pdf.pages().get(index)?;
        let (w, h) = page.render_dimensions();
        let area = Rect::new(0., 0., w.into(), h.into());
        let start = page.initial_transform(true).to_kurbo();
        let mut context = Context::new(start, area, cache, page.xref(), self.settings.clone());
        let mut reader = Reader { area, text: Text::default(), seen: HashSet::new(), last: None };
        interpret_page(page, &mut context, &mut reader);
        Some(reader.text)
    }
}

/// A letter, or the few that are drawn as one, and its place on the page: left, top, right and bottom, in the
/// measure of `Book::sizes`.
#[derive(Debug, Clone, PartialEq)]
pub struct Letter {
    start: u32,
    end: u32,
    pub area: [f32; 4],
}

/// A selection is a range of letters. What is between two of them, a space or a new line, belongs to none.
#[derive(Debug, Default)]
pub struct Text {
    text: String,
    pub letters: Vec<Letter>,
}

/// As it is compared: without capitals, joined letters or curly quotes, and with one space for many.
fn fold(c: char, out: &mut String) {
    match c {
        _ if c.is_whitespace() => if !out.ends_with(' ') { out.push(' ') },
        'ﬀ' => out.push_str("ff"),
        'ﬁ' => out.push_str("fi"),
        'ﬂ' => out.push_str("fl"),
        'ﬃ' => out.push_str("ffi"),
        'ﬄ' => out.push_str("ffl"),
        'ﬅ' | 'ﬆ' => out.push_str("st"),
        '‘' | '’' => out.push('\''),
        '“' | '”' => out.push('"'),
        '‐' | '‑' | '–' | '—' => out.push('-'),
        '\u{ad}' => {}
        _ => out.extend(c.to_lowercase()),
    }
}

impl Text {
    /// What a selection says, one line for each of the page.
    pub fn slice(&self, range: Range<usize>) -> String {
        let range = range.start..range.end.min(self.letters.len());
        if range.is_empty() { return String::new() }
        let text = &self.text[self.letters[range.start].start as usize..self.letters[range.end - 1].end as usize];
        text.split('\n').map(str::trim_end).collect::<Vec<_>>().join("\n")
    }

    /// The letter nearest to a point, and the place between two letters where a selection begins or ends.
    pub fn nearest(&self, x: f32, y: f32) -> (usize, usize) {
        let off = |from: f32, to: f32, at: f32| (from - at).max(at - to).max(0.);
        // Another line is further than another word of this one.
        let far = |letter: &Letter| { let [x0, y0, x1, y1] = letter.area; off(y0, y1, y) * 4. + off(x0, x1, x) };
        let found = self.letters.iter().enumerate().min_by(|a, b| far(a.1).total_cmp(&far(b.1)));
        found.map_or((0, 0), |(index, letter)| (index, index + usize::from(x > (letter.area[0] + letter.area[2]) / 2.)))
    }

    /// The word that a letter is in.
    pub fn word(&self, letter: usize) -> Range<usize> {
        let of_word = |index: usize| self.text[self.letters[index].start as usize..self.letters[index].end as usize].chars().all(char::is_alphanumeric);
        if letter >= self.letters.len() { return 0..0 }
        let joined = |a: usize, b: usize| self.letters[a].end == self.letters[b].start && of_word(a) && of_word(b);
        let (mut start, mut end) = (letter, letter + 1);
        while start > 0 && joined(start - 1, start) { start -= 1 }
        while end < self.letters.len() && joined(end - 1, end) { end += 1 }
        start..end
    }

    /// Where the words are, also across two lines.
    pub fn find(&self, words: &str) -> Vec<Range<usize>> {
        let mut wanted = String::new();
        words.trim().chars().for_each(|c| fold(c, &mut wanted));
        if wanted.is_empty() { return vec![] }
        let (mut text, mut starts, mut at) = (String::new(), Vec::with_capacity(self.letters.len()), 0);
        for letter in &self.letters {
            self.text[at..letter.start as usize].chars().for_each(|c| fold(c, &mut text));
            starts.push(text.len());
            self.text[letter.start as usize..letter.end as usize].chars().for_each(|c| fold(c, &mut text));
            at = letter.end as usize;
        }
        text.match_indices(&wanted).map(|(at, found)| {
            let first = starts.partition_point(|start| *start <= at).saturating_sub(1);
            first..starts.partition_point(|start| *start < at + found.len())
        }).collect()
    }

    /// What to colour for a range: one rectangle for each piece of a line.
    pub fn areas(&self, range: Range<usize>) -> Vec<[f32; 4]> {
        let mut areas: Vec<[f32; 4]> = vec![];
        for letter in &self.letters[range.start.min(self.letters.len())..range.end.min(self.letters.len())] {
            let [x0, y0, x1, y1] = letter.area;
            let high = y1 - y0;
            match areas.last_mut() {
                Some(last) if (last[1] - y0).abs() < high * 0.4 && (last[3] - y1).abs() < high * 0.4 && x0 > last[0] - high && x0 < last[2] + high * 2. => {
                    *last = [last[0].min(x0), last[1].min(y0), last[2].max(x1), last[3].max(y1)];
                }
                _ => areas.push(letter.area),
            }
        }
        areas
    }
}

/// Where the last letter ended, which way it went, and how high it was.
struct Last {
    end: Point,
    way: Vec2,
    high: f64,
}

/// Takes the letters in the order in which the page draws them, and draws nothing.
struct Reader {
    area: Rect,
    text: Text,
    /// Bold is at times the same letter drawn twice.
    seen: HashSet<(u32, i32, i32)>,
    last: Option<Last>,
}

const MOST_LETTERS: usize = 1 << 19;

impl<'a> Device<'a> for Reader {
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, _: &DrawMode) {
        for glyph in run.glyphs() {
            let text: String = match glyph.as_unicode() {
                Some(BfString::Char(c)) => c.into(),
                Some(BfString::String(text)) => text,
                None => continue,
            };
            let text: String = text.chars().filter(|c| !c.is_control()).collect();
            // A thousand units make the height of a letter, whatever its font.
            let wide = f64::from(match &**glyph { Glyph::Outline(glyph) => glyph.advance_width(), Glyph::Type3(glyph) => glyph.advance_width() }.unwrap_or(500.));
            let place = props.transform * glyph.transform();
            let start = place * Point::ZERO;
            let (way, end) = if run.writing_mode() == WritingMode::Vertical { (place * Point::new(0., -1000.) - start, place * Point::new(0., -1000.)) }
                else { (place * Point::new(1000., 0.) - start, place * Point::new(wide, 0.)) };
            let high = (place * Point::new(0., 1000.) - start).hypot();
            let corners = [(0., -210.), (wide, -210.), (0., 790.), (wide, 790.)].map(|corner| place * Point::from(corner));
            let area = Rect::from_points(corners[0], corners[3]).union(Rect::from_points(corners[1], corners[2]));
            let good = area.is_finite() && way.hypot() > 0. && high > 0. && area.overlaps(self.area);
            if text.is_empty() || !good || self.text.letters.len() >= MOST_LETTERS { continue }
            let (x, y) = ((start.x / high * 12.) as i32, (start.y / high * 12.) as i32);
            let twice = (-1..2).any(|dx| (-1..2).any(|dy| self.seen.contains(&(glyph.char_code(), x.saturating_add(dx), y.saturating_add(dy)))));
            self.seen.insert((glyph.char_code(), x, y));
            if twice { continue }
            let way = way.normalize();
            if let Some(last) = &self.last {
                let gap = start - last.end;
                let (along, across, high) = (gap.dot(last.way), gap.cross(last.way).abs(), high.max(last.high));
                let new_line = across > high * 0.5 || along < -high || way.dot(last.way) < 0.9;
                if new_line { self.text.text.push('\n') }
                else if along > high * 0.15 && !self.text.text.ends_with(char::is_whitespace) && !text.starts_with(char::is_whitespace) { self.text.text.push(' ') }
            }
            self.last = Some(Last { end, way, high });
            let from = self.text.text.len() as u32;
            self.text.text.push_str(&text);
            self.text.letters.push(Letter { start: from, end: self.text.text.len() as u32, area: [area.x0 as f32, area.y0 as f32, area.x1 as f32, area.y1 as f32] });
        }
    }

    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode, _: bool, _: bool) {}
    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

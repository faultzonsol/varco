use crate::session::GridSize;
use alacritty_terminal::Term;
use alacritty_terminal::grid::Dimensions as _;
use alacritty_terminal::index::{Boundary, Column, Line, Point as GridPoint, Side};
use alacritty_terminal::term::RenderableContent;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::color::{COUNT, Colors};
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor, Rgb};
use gpui_kit::*;

/// From the edges, in line with the title.
const PAD: f32 = 16.0;
const TOP: f32 = 6.0;

/// The colors a program names without saying what they are.
pub struct Scheme {
    ansi: [u32; 16],
    background: u32,
    text: u32,
    bright: u32,
    quiet: u32,
    cursor: u32,
    selected: u32,
}

pub const DARK: Scheme = Scheme {
    ansi: [
        0x2d2c2b, 0xff9a90, 0x7ccfa0, 0xe8b566, 0x9db5f5, 0xd8a5e8, 0x78c9d1, 0xd3d0ca,
        0x98948d, 0xffb3ab, 0xa3e0bd, 0xf4cd8d, 0xbccdf9, 0xe7c2f2, 0xa0dde3, 0xffffff,
    ],
    background: 0x1e1e1d, text: 0xedece9, bright: 0xffffff, quiet: 0xb0ada7, cursor: 0xedece9, selected: 0x434959,
};

/// Every color but the two whites reads on the page: programs write with yellow and cyan as if it were dark.
pub const LIGHT: Scheme = Scheme {
    ansi: [
        0x1c1b1a, 0xb3261e, 0x1f6f45, 0x865200, 0x2c54c0, 0x86308f, 0x0f6671, 0xe4e2dd,
        0x66645f, 0xc93a31, 0x24804f, 0x965d00, 0x4168d4, 0x9d43a6, 0x14747f, 0xf6f5f3,
    ],
    background: 0xffffff, text: 0x1c1b1a, bright: 0x000000, quiet: 0x66645f, cursor: 0x1c1b1a, selected: 0xcdd6f0,
};

impl GridSize {
    /// `top` is what is not text: the bar, a notice.
    pub fn fit(view: Size<Pixels>, top: f32, font_size: u16) -> Self {
        let width = (font_size * 3 + 2) / 5;
        // 13 on 20, as code is everywhere.
        let height = (font_size * 20).div_ceil(13);
        Self {
            columns: (((f32::from(view.width) - 2. * PAD) / width as f32) as u16).max(2),
            rows: (((f32::from(view.height) - top - 2. * TOP) / height as f32) as u16).max(1),
            width,
            height,
            font: font_size,
        }
    }

    /// `pos` is from the corner of the text area.
    pub fn hit(self, pos: Point<Pixels>, offset: usize) -> (GridPoint, Side) {
        let x = (f32::from(pos.x) - PAD) / self.width as f32;
        let y = (f32::from(pos.y) - TOP) / self.height as f32;
        let column = (x as usize).min(self.columns as usize - 1);
        let row = (y as usize).min(self.rows as usize - 1);
        let side = if x < column as f32 + 0.5 { Side::Left } else { Side::Right };
        (GridPoint::new(Line(row as i32 - offset as i32), Column(column)), side)
    }
}

/// Half way to the page.
fn dim(color: u32, scheme: &Scheme) -> u32 {
    ((color >> 1) & 0x7f7f7f) + ((scheme.background >> 1) & 0x7f7f7f)
}

fn pack(Rgb { r, g, b }: Rgb) -> u32 {
    (r as u32) << 16 | (g as u32) << 8 | b as u32
}

pub fn indexed(index: usize, colors: &Colors, scheme: &Scheme) -> u32 {
    if index < COUNT && let Some(color) = colors[index] {
        return pack(color);
    }
    match index {
        0..16 => scheme.ansi[index],
        16..232 => {
            let i = index - 16;
            let ramp = [0, 95, 135, 175, 215, 255];
            pack(Rgb { r: ramp[i / 36], g: ramp[i / 6 % 6], b: ramp[i % 6] })
        }
        232..=255 => (8 + 10 * (index as u32 - 232)) * 0x010101,
        257 => scheme.background,
        258 => scheme.cursor,
        259..267 => dim(scheme.ansi[index - 259], scheme),
        267 => scheme.bright,
        268 => scheme.quiet,
        _ => scheme.text,
    }
}

fn resolve(color: Color, colors: &Colors, scheme: &Scheme) -> u32 {
    match color {
        Color::Spec(rgb) => pack(rgb),
        Color::Named(name) => indexed(name as usize, colors, scheme),
        Color::Indexed(index) => indexed(index as usize, colors, scheme),
    }
}

/// An address in the text, and where it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub url: String,
    pub from: GridPoint,
    pub to: GridPoint,
}

/// The web address at a place, also when it goes on to the next line.
pub fn link_at<T>(term: &Term<T>, point: GridPoint) -> Option<Link> {
    let grid = term.grid();
    if let Some(link) = grid[point].hyperlink() {
        let url = link.uri().to_owned();
        let same = |p: GridPoint| grid[p].hyperlink().is_some_and(|l| l.uri() == url);
        let (mut from, mut to) = (point, point);
        while from != GridPoint::new(term.topmost_line(), Column(0)) && same(from.sub(term, Boundary::Grid, 1)) {
            from = from.sub(term, Boundary::Grid, 1);
        }
        while to != GridPoint::new(term.bottommost_line(), term.last_column()) && same(to.add(term, Boundary::Grid, 1)) {
            to = to.add(term, Boundary::Grid, 1);
        }
        return web(&url).then_some(Link { url, from, to });
    }
    let (start, end) = (term.line_search_left(point), term.line_search_right(point));
    // A screen without a break is not an address.
    if end.line.0 - start.line.0 > 24 {
        return None;
    }
    let mut cells = Vec::new();
    let mut at = start;
    loop {
        if !grid[at].flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
            cells.push((at, grid[at].c));
        }
        if at == end {
            break;
        }
        at = at.add(term, Boundary::Grid, 1);
    }
    let here = cells.iter().position(|(p, _)| *p == point)?;
    let stop = |c: char| c.is_whitespace() || c.is_control() || matches!(c, '"' | '\'' | '<' | '>' | '`' | '|' | '{' | '}' | '\\' | '│');
    if stop(cells[here].1) {
        return None;
    }
    let from = cells[..here].iter().rposition(|(_, c)| stop(*c)).map_or(0, |i| i + 1);
    let to = cells[here..].iter().position(|(_, c)| stop(*c)).map_or(cells.len(), |i| here + i);
    let word: Vec<char> = cells[from..to].iter().map(|(_, c)| *c).collect();
    let begin = (0..word.len()).find(|i| ["https://", "http://"].iter().any(|s| word[*i..].iter().take(s.len()).collect::<String>() == *s))?;
    let mut last = word.len();
    let many = |last: usize, wanted: char| word[begin..last].iter().filter(|c| **c == wanted).count();
    // A bracket closed but never opened belongs to the sentence around the address.
    while last > begin && (matches!(word[last - 1], '.' | ',' | ';' | ':' | '!' | '?' | ']') || word[last - 1] == ')' && many(last, ')') > many(last, '(')) {
        last -= 1;
    }
    if !(from + begin..from + last).contains(&here) {
        return None;
    }
    let url: String = word[begin..last].iter().collect();
    web(&url).then(|| Link { url, from: cells[from + begin].0, to: cells[from + last - 1].0 })
}

fn web(url: &str) -> bool {
    url.split_once("://").is_some_and(|(scheme, rest)| (scheme == "https" || scheme == "http") && !rest.is_empty())
}

struct Run {
    row: usize,
    column: usize,
    cells: usize,
    text: String,
    fg: u32,
    bg: u32,
    flags: Flags,
}

pub struct Frame {
    pub background: u32,
    pub offset: usize,
    runs: Vec<Run>,
    cursor: Option<(usize, usize, CursorShape, u32)>,
}

impl Frame {
    pub fn read(content: RenderableContent<'_>, scheme: &Scheme, focused: bool, link: Option<&Link>) -> Self {
        let background = indexed(NamedColor::Background as usize, content.colors, scheme);
        let mut frame = Self { background, offset: content.display_offset, runs: Vec::new(), cursor: None };
        for cell in content.display_iter {
            if cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                continue;
            }
            let row = (cell.point.line.0 + frame.offset as i32) as usize;
            let column = cell.point.column.0;
            let mut fg = resolve(cell.fg, content.colors, scheme);
            let mut bg = resolve(cell.bg, content.colors, scheme);
            if cell.flags.contains(Flags::DIM) {
                fg = dim(fg, scheme);
            }
            if cell.flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if content.selection.as_ref().is_some_and(|s| s.contains(cell.point)) {
                fg = scheme.bright;
                bg = scheme.selected;
            }
            if cell.point == content.cursor.point {
                let color = indexed(NamedColor::Cursor as usize, content.colors, scheme);
                match content.cursor.shape {
                    CursorShape::Hidden => {}
                    // Keys go elsewhere.
                    CursorShape::Block if !focused => frame.cursor = Some((row, column, CursorShape::HollowBlock, color)),
                    CursorShape::Block => {
                        fg = background;
                        bg = color;
                    }
                    shape => frame.cursor = Some((row, column, shape, color)),
                }
            }

            // Batch plain text on a row. Wide characters and combining marks
            // get their own origin to preserve the cursor's column alignment.
            let mut flags = cell.flags & (Flags::BOLD_ITALIC | Flags::ALL_UNDERLINES | Flags::STRIKEOUT);
            if link.is_some_and(|l| (l.from..=l.to).contains(&cell.point)) {
                flags |= Flags::UNDERLINE;
            }
            let hidden = cell.flags.contains(Flags::HIDDEN) || cell.c.is_control();
            let ch = if hidden { ' ' } else { cell.c };
            let cells = if cell.flags.contains(Flags::WIDE_CHAR) { 2 } else { 1 };
            let extra = cell.zerowidth().unwrap_or_default();
            if let Some(run) = frame.runs.last_mut()
                && run.row == row && run.column + run.cells == column
                && run.flags == flags && run.fg == fg && run.bg == bg
                && run.text.is_ascii() && ch.is_ascii() && extra.is_empty() && cells == 1
            {
                run.cells += 1;
                run.text.push(ch);
                continue;
            }
            if ch == ' ' && bg == background && flags.is_empty() && extra.is_empty() {
                continue;
            }
            let mut text = ch.to_string();
            if !hidden {
                text.extend(extra);
            }
            frame.runs.push(Run { row, column, cells, text, fg, bg, flags });
        }
        frame
    }

    pub fn paint(self, bounds: Bounds<Pixels>, grid: GridSize, window: &mut Window, cx: &mut App) {
        let w = px(grid.width as f32);
        let h = px(grid.height as f32);
        let origin = |row: usize, column: usize| {
            bounds.origin + point(px(PAD) + w * column as f32, px(TOP) + h * row as f32)
        };
        for run in self.runs {
            let at = origin(run.row, run.column);
            let width = w * run.cells as f32;
            if run.bg != self.background {
                window.paint_quad(fill(Bounds::new(at, size(width, h)), rgb(run.bg)));
            }
            if run.flags.intersects(Flags::ALL_UNDERLINES) {
                let line = Bounds::new(at + point(px(0.), h - px(2.)), size(width, px(1.)));
                window.paint_quad(fill(line, rgb(run.fg)));
            }
            if run.flags.contains(Flags::STRIKEOUT) {
                let line = Bounds::new(at + point(px(0.), h / 2.), size(width, px(1.)));
                window.paint_quad(fill(line, rgb(run.fg)));
            }
            let text = run.text.trim_end_matches(' ');
            if text.is_empty() {
                continue;
            }
            let mut face = font(varco_ui::assets::MONO);
            if run.flags.contains(Flags::BOLD) {
                face.weight = FontWeight::BOLD;
            }
            if run.flags.contains(Flags::ITALIC) {
                face.style = FontStyle::Italic;
            }
            let style = TextRun {
                len: text.len(),
                font: face,
                color: rgb(run.fg).into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let line = window.text_system().shape_line(
                text.to_owned().into(), px(f32::from(grid.font)), &[style], text.is_ascii().then_some(w),
            );
            let _ = line.paint(at, h, TextAlign::Left, None, window, cx);
        }
        if let Some((row, column, shape, color)) = self.cursor {
            let at = origin(row, column);
            if shape == CursorShape::HollowBlock {
                window.paint_quad(outline(Bounds::new(at, size(w, h)), rgb(color), BorderStyle::Solid));
                return;
            }
            let rect = match shape {
                CursorShape::Underline => Bounds::new(at + point(px(0.), h - px(2.)), size(w, px(2.))),
                _ => Bounds::new(at, size(px(2.), h)),
            };
            window.paint_quad(fill(rect, rgb(color)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Column, DARK, Flags, Frame, GridPoint, GridSize, LIGHT, Line, PAD, Side, TOP, link_at, point, px, size};
    use alacritty_terminal::{Term, event::VoidListener, grid::Scroll, vte::ansi::Processor};

    fn written(columns: u16, rows: u16, text: &str) -> Term<VoidListener> {
        let grid = GridSize { columns, rows, width: 9, height: 20, font: 13 };
        let mut term = Term::new(Default::default(), &grid, VoidListener);
        let mut vt: Processor = Processor::new();
        vt.advance(&mut term, text.as_bytes());
        term
    }

    #[test]
    fn geometry_and_hit_testing_include_scrollback() {
        let grid = GridSize::fit(size(px(860.), px(560.)), 44., 13);
        assert_eq!((grid.columns, grid.rows, grid.width, grid.height), (103, 25, 8, 20));
        let (point, side) = grid.hit(point(px(PAD + 13.), px(TOP)), 4);
        assert_eq!(point, GridPoint::new(Line(-4), Column(1)));
        assert_eq!(side, Side::Right);
        let tiny = GridSize::fit(size(px(0.), px(0.)), 40., 15);
        assert_eq!((tiny.columns, tiny.rows), (2, 1));
    }

    #[test]
    fn vt_sequences_update_colors_text_and_scrollback() {
        let mut term = written(20, 2, "\x1b[1;38;5;202;48;2;1;2;3mOK\x1b[0m界e\u{301}!\r\n2\r\n3");
        term.scroll_display(Scroll::Delta(1));
        let frame = Frame::read(term.renderable_content(), &DARK, true, None);
        assert_eq!(frame.offset, 1);
        let first = &frame.runs[0];
        assert_eq!(first.text, "OK");
        assert!(first.flags.contains(Flags::BOLD));
        assert_eq!((first.fg, first.bg), (0xff5f00, 0x010203));
        assert_eq!(frame.runs[1].cells, 2);
        assert_eq!(frame.runs[2].text, "e\u{301}");
        assert_eq!(frame.runs[3].column, 5);
    }

    #[test]
    fn addresses_are_found_across_lines_and_without_their_punctuation() {
        let term = written(20, 4, "(see https://example.org/a_long(1)). no");
        let link = link_at(&term, GridPoint::new(Line(1), Column(2))).unwrap();
        assert_eq!(link.url, "https://example.org/a_long(1)");
        assert_eq!((link.from, link.to), (GridPoint::new(Line(0), Column(5)), GridPoint::new(Line(1), Column(13))));
        assert_eq!(link_at(&term, GridPoint::new(Line(0), Column(2))), None);
        assert_eq!(link_at(&term, GridPoint::new(Line(1), Column(18))), None);
        let term = written(30, 2, "\x1b]8;;https://example.org/x\x1b\\here\x1b]8;;\x1b\\ \x1b]8;;file:///etc\x1b\\no\x1b]8;;\x1b\\");
        assert_eq!(link_at(&term, GridPoint::new(Line(0), Column(3))).unwrap().url, "https://example.org/x");
        assert_eq!(link_at(&term, GridPoint::new(Line(0), Column(5))), None);
    }

    /// Contrast as WCAG measures it.
    #[test]
    fn named_colors_read_on_both_pages() {
        let light = |c: u32| {
            let part = |shift: u32| {
                let v = (c >> shift & 0xff) as f64 / 255.;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * part(16) + 0.7152 * part(8) + 0.0722 * part(0)
        };
        let contrast = |a: u32, b: u32| {
            let (a, b) = (light(a), light(b));
            (a.max(b) + 0.05) / (a.min(b) + 0.05)
        };
        for (name, scheme, page_like) in [("dark", DARK, [0, 0]), ("light", LIGHT, [7, 15])] {
            for (i, color) in scheme.ansi.iter().enumerate().filter(|(i, _)| !page_like.contains(i)) {
                assert!(contrast(*color, scheme.background) >= 4.5, "{name} {i}");
            }
            assert!(contrast(scheme.bright, scheme.selected) >= 4.5 && contrast(scheme.quiet, scheme.background) >= 4.5);
        }
    }
}

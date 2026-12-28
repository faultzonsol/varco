use crate::session::GridSize;
use alacritty_terminal::index::{Column, Line, Point as GridPoint, Side};
use alacritty_terminal::term::RenderableContent;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::color::{COUNT, Colors};
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor, Rgb};
use gpui_kit::*;
use varco_ui::titlebar::HEIGHT as BAR;

const PAD: f32 = 14.0;
const ANSI: [u32; 16] = [
    0x24272f, 0xf57c87, 0x67d3a1, 0xf2c66e, 0x82a6ff, 0xd59af2, 0x64ceda, 0xcad1de,
    0x798398, 0xff9a9f, 0x98e7b5, 0xffdf8f, 0xa2bdff, 0xe9b7ff, 0x8fe6ed, 0xffffff,
];

impl GridSize {
    pub fn fit(view: Size<Pixels>, font_size: u16) -> Self {
        let width = (font_size * 3 + 2) / 5;
        let height = font_size + 5;
        Self {
            columns: (((f32::from(view.width) - 2. * PAD) / width as f32) as u16).max(2),
            rows: (((f32::from(view.height) - BAR - 2. * PAD) / height as f32) as u16).max(1),
            width,
            height,
        }
    }

    pub fn hit(self, pos: Point<Pixels>, offset: usize) -> (GridPoint, Side) {
        let x = (f32::from(pos.x) - PAD) / self.width as f32;
        let y = (f32::from(pos.y) - BAR - PAD) / self.height as f32;
        let column = (x as usize).min(self.columns as usize - 1);
        let row = (y as usize).min(self.rows as usize - 1);
        let side = if x < column as f32 + 0.5 { Side::Left } else { Side::Right };
        (GridPoint::new(Line(row as i32 - offset as i32), Column(column)), side)
    }
}

fn dim(color: u32) -> u32 {
    (color >> 1) & 0x7f7f7f
}

fn pack(Rgb { r, g, b }: Rgb) -> u32 {
    (r as u32) << 16 | (g as u32) << 8 | b as u32
}

pub fn indexed(index: usize, colors: &Colors) -> u32 {
    if index < COUNT && let Some(color) = colors[index] {
        return pack(color);
    }
    match index {
        0..16 => ANSI[index],
        16..232 => {
            let i = index - 16;
            let ramp = [0, 95, 135, 175, 215, 255];
            pack(Rgb { r: ramp[i / 36], g: ramp[i / 6 % 6], b: ramp[i % 6] })
        }
        232..=255 => (8 + 10 * (index as u32 - 232)) * 0x010101,
        257 => 0x111318,
        258 => 0xa2bdff,
        259..267 => dim(ANSI[index - 259]),
        267 => 0xffffff,
        268 => 0x9197a6,
        _ => 0xe3e6ee,
    }
}

fn resolve(color: Color, colors: &Colors) -> u32 {
    match color {
        Color::Spec(rgb) => pack(rgb),
        Color::Named(name) => indexed(name as usize, colors),
        Color::Indexed(index) => indexed(index as usize, colors),
    }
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
    pub fn read(content: RenderableContent<'_>) -> Self {
        let background = indexed(NamedColor::Background as usize, content.colors);
        let mut frame = Self { background, offset: content.display_offset, runs: Vec::new(), cursor: None };
        for cell in content.display_iter {
            if cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                continue;
            }
            let row = (cell.point.line.0 + frame.offset as i32) as usize;
            let column = cell.point.column.0;
            let mut fg = resolve(cell.fg, content.colors);
            let mut bg = resolve(cell.bg, content.colors);
            if cell.flags.contains(Flags::DIM) {
                fg = dim(fg);
            }
            if cell.flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if content.selection.as_ref().is_some_and(|s| s.contains(cell.point)) {
                fg = 0xffffff;
                bg = 0x354e81;
            }
            if cell.point == content.cursor.point {
                let color = indexed(NamedColor::Cursor as usize, content.colors);
                match content.cursor.shape {
                    CursorShape::Hidden => {}
                    CursorShape::Block => {
                        fg = background;
                        bg = color;
                    }
                    shape => frame.cursor = Some((row, column, shape, color)),
                }
            }

            // Batch plain text on a row. Wide characters and combining marks
            // get their own origin to preserve the cursor's column alignment.
            let flags = cell.flags & (Flags::BOLD_ITALIC | Flags::ALL_UNDERLINES | Flags::STRIKEOUT);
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
            bounds.origin + point(px(PAD) + w * column as f32, px(PAD) + h * row as f32)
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
            let mut face = font("DejaVu Sans Mono");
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
                text.to_owned().into(), h - px(5.), &[style], text.is_ascii().then_some(w),
            );
            let _ = line.paint(at, h, TextAlign::Left, None, window, cx);
        }
        if let Some((row, column, shape, color)) = self.cursor {
            let at = origin(row, column);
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
    use super::{Frame, GridPoint, GridSize, Line, Column, Side, Flags, BAR, PAD, px, point, size};
    use alacritty_terminal::{Term, event::VoidListener, grid::Scroll, vte::ansi::Processor};

    #[test]
    fn geometry_and_hit_testing_include_scrollback() {
        let grid = GridSize::fit(size(px(748.), px(552.)), 15);
        assert_eq!((grid.columns, grid.rows), (80, 24));
        let (point, side) = grid.hit(point(px(PAD + 15.), px(BAR + PAD)), 4);
        assert_eq!(point, GridPoint::new(Line(-4), Column(1)));
        assert_eq!(side, Side::Right);
        let tiny = GridSize::fit(size(px(0.), px(0.)), 15);
        assert_eq!((tiny.columns, tiny.rows), (2, 1));
    }

    #[test]
    fn vt_sequences_update_colors_text_and_scrollback() {
        let grid = GridSize { columns: 20, rows: 2, width: 9, height: 20 };
        let mut term = Term::new(Default::default(), &grid, VoidListener);
        let mut vt: Processor = Processor::new();
        vt.advance(&mut term, "\x1b[1;38;5;202;48;2;1;2;3mOK\x1b[0m界e\u{301}!\r\n2\r\n3".as_bytes());
        term.scroll_display(Scroll::Delta(1));
        let frame = Frame::read(term.renderable_content());
        assert_eq!(frame.offset, 1);
        let first = &frame.runs[0];
        assert_eq!(first.text, "OK");
        assert!(first.flags.contains(Flags::BOLD));
        assert_eq!((first.fg, first.bg), (0xff5f00, 0x010203));
        assert_eq!(frame.runs[1].cells, 2);
        assert_eq!(frame.runs[2].text, "e\u{301}");
        assert_eq!(frame.runs[3].column, 5);
    }
}

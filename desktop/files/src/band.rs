//! The rectangle drawn with the mouse around the items to select.

use crate::{Choose, Files};
use gpui_kit::*;
use std::collections::HashSet;
use std::ops::Range;
use std::path::PathBuf;
use std::time::Duration;
use varco_ui::theme::{Palette, size};

/// The grid at this width: how many tiles stand in a line, and how large each is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    pub columns: usize,
    pub tile: (f32, f32),
}

/// Between two tiles, and between two lines of them.
pub const GAP: (f32, f32) = (8., 12.);
/// Around the picture of a tile, and between it and the name.
pub const PAD: f32 = 8.;

impl Grid {
    /// As many as fit, none narrower than 150. A picture is three wide and two high.
    pub fn of(room: f32) -> Self {
        let columns = (((room + GAP.0) / (150. + GAP.0)) as usize).max(1);
        let wide = ((room - GAP.0 * (columns - 1) as f32) / columns as f32).floor().max(80.);
        Self { columns, tile: (wide, PAD * 3. + Self::picture(wide).1 + 18.) }
    }

    pub fn picture(wide: f32) -> (f32, f32) {
        (wide - PAD * 2., ((wide - PAD * 2.) * 2. / 3.).round())
    }

    pub fn step(&self) -> (f32, f32) {
        (self.tile.0 + GAP.0, self.tile.1 + GAP.1)
    }
}

pub struct Band {
    /// Where it began, from the top left of the first item: that point scrolls with the list.
    from: Point<Pixels>,
    /// The pointer, in the window.
    pointer: Point<Pixels>,
    /// What was selected before, if a key asks to add to it.
    kept: HashSet<PathBuf>,
    /// A press that has not moved is a click.
    drawn: bool,
}

/// The lines, or the columns, that a stretch touches.
fn across(from: f32, to: f32, step: f32, side: f32) -> Range<usize> {
    let (from, to) = (from.min(to), from.max(to));
    if to < 0. { return 0..0 }
    // Past the end of one and before the next there is nothing.
    let first = (from.max(0.) / step) as usize;
    let first = if from > first as f32 * step + side { first + 1 } else { first };
    first..(to / step) as usize + 1
}

fn touched(a: Point<Pixels>, b: Point<Pixels>, grid: Option<Grid>, count: usize) -> Vec<usize> {
    let side = |at: Pixels| f32::from(at);
    let Some(grid) = grid else { return across(side(a.y), side(b.y), size::ROW, size::ROW).filter(|index| *index < count).collect() };
    let (columns, step) = (grid.columns, grid.step());
    let of_line = across(side(a.x), side(b.x), step.0, grid.tile.0);
    let of_line = of_line.start..of_line.end.min(columns);
    across(side(a.y), side(b.y), step.1, grid.tile.1).take_while(|line| line * columns < count)
        .flat_map(|line| of_line.clone().map(move |column| line * columns + column)).filter(|index| *index < count).collect()
}

impl Files {
    fn list_offset(&self) -> Point<Pixels> {
        self.scroll.0.borrow().base_handle.offset()
    }

    /// Whether the press that ends now has drawn a rectangle: then it is not a click.
    pub fn banded(&self) -> bool {
        self.band.as_ref().is_some_and(|band| band.drawn)
    }

    /// A press beside the names. On an icon or a name it is the beginning of a drag.
    pub fn band_from(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let gripped = std::mem::take(&mut self.gripped);
        let area = self.area.get();
        if gripped || self.edit.is_some() || !matches!(self.choose, None | Some(Choose::Files)) || !area.contains(&event.position) { return }
        let kept = if event.modifiers.control || event.modifiers.shift { self.selected.clone() } else { HashSet::new() };
        self.band = Some(Band { from: event.position - area.origin - self.list_offset(), pointer: event.position, kept, drawn: false });
        cx.notify();
    }

    fn band_to(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(band) = &mut self.band else { return };
        if event.pressed_button != Some(MouseButton::Left) {
            self.band = None;
            return cx.notify();
        }
        let far = event.position - band.pointer;
        if !band.drawn && f32::from(far.x).hypot(f32::from(far.y)) < 4. { return }
        band.pointer = event.position;
        if !std::mem::replace(&mut band.drawn, true) { self.follow(cx) }
        self.sweep(cx);
    }

    /// The list scrolls while the pointer is held above or below it.
    fn follow(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(16)).await;
            let go = this.update(cx, |this, cx| {
                let Some(band) = &this.band else { return false };
                let area = this.area.get();
                let past = (band.pointer.y - area.bottom()).max(px(0.)) + (band.pointer.y - area.top()).min(px(0.));
                let lines = if let Some(grid) = this.tiles { this.items.len().div_ceil(grid.columns) as f32 * grid.step().1 } else { this.items.len() as f32 * size::ROW };
                let end = (px(lines) - area.size.height).max(px(0.));
                let old = this.list_offset();
                let new = point(old.x, (old.y - past * 0.25).clamp(-end, px(0.)));
                if past != px(0.) && new != old {
                    this.scroll.0.borrow().base_handle.set_offset(new);
                    this.sweep(cx);
                }
                true
            });
            if !go.unwrap_or(false) { break }
        }).detach();
    }

    fn sweep(&mut self, cx: &mut Context<Self>) {
        let Some(band) = &self.band else { return };
        let to = band.pointer - self.area.get().origin - self.list_offset();
        let found = touched(band.from, to, self.tiles, self.items.len());
        let mut selected = band.kept.clone();
        selected.extend(found.iter().map(|index| self.items[*index].path.clone()));
        if let (Some(first), Some(last)) = (found.first(), found.last()) {
            // The keyboard goes on from the end where the pointer is.
            (self.anchor, self.cursor) = if to.y < band.from.y { (*last, *first) } else { (*first, *last) };
        }
        self.selected = selected;
        cx.notify();
    }

    /// The list or the grid, with the rectangle over it.
    pub fn with_band(&self, list: impl IntoElement, p: &Palette, cx: &Context<Self>) -> Div {
        let (area, files) = (self.area.clone(), cx.entity().downgrade());
        // The window tells it everything: the pointer may leave the list, and be let go anywhere.
        let watch = canvas(move |bounds, _, _| area.set(bounds), move |_, _, window, _| {
            let ended = files.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| if phase.capture() {
                let _ = files.update(cx, |this, cx| this.band_to(event, cx));
            });
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| if phase.capture() && event.button == MouseButton::Left {
                // Once what is under the pointer has heard of it, and seen that it was not a click.
                let ended = ended.clone();
                window.defer(cx, move |_, cx| {
                    let _ = ended.update(cx, |this, cx| if this.band.take().is_some() { cx.notify() });
                });
            });
        }).absolute().size_full();
        let shape = self.band.as_ref().filter(|band| band.drawn).map(|band| {
            let (a, b) = (band.from + self.list_offset(), band.pointer - self.area.get().origin);
            let shape = Bounds::from_corners(point(a.x.min(b.x), a.y.min(b.y)), point(a.x.max(b.x), a.y.max(b.y)));
            div().absolute().left(shape.left()).top(shape.top()).w(shape.size.width).h(shape.size.height)
                .rounded(px(3.)).border_1().border_color(p.accent).bg(p.accent.opacity(0.12))
        });
        div().relative().flex_1().min_h_0().overflow_hidden().child(watch).child(list).children(shape)
    }
}

#[cfg(test)]
mod tests {
    use super::{Grid, touched};
    use gpui_kit::{Pixels, Point, point, px};

    fn at(x: f32, y: f32) -> Point<Pixels> {
        point(px(x), px(y))
    }

    #[test]
    fn the_rectangle_selects_what_it_touches() {
        assert_eq!(touched(at(5., 10.), at(300., 80.), None, 10), [0, 1, 2]);
        assert_eq!(touched(at(300., 80.), at(5., 10.), None, 2), [0, 1]);
        assert_eq!(touched(at(0., 400.), at(9., 500.), None, 5), [0usize; 0]);
        assert_eq!(touched(at(0., -50.), at(9., -5.), None, 5), [0usize; 0]);
        // Three in a line, seven in all: each 124 wide and 114 high, the next 132 to the right and 126 below.
        let grid = Some(Grid { columns: 3, tile: (124., 114.) });
        assert_eq!(touched(at(100., 100.), at(140., 150.), grid, 7), [0, 1, 3, 4]);
        assert_eq!(touched(at(126., 10.), at(130., 20.), grid, 7), [0usize; 0]);
        assert_eq!(touched(at(200., 200.), at(900., 900.), grid, 7), [4, 5]);
        assert_eq!(touched(at(-20., 900.), at(5., 290.), grid, 7), [6]);
    }

    #[test]
    fn the_tiles_fill_the_line() {
        let grid = Grid::of(756.);
        assert_eq!((grid.columns, grid.tile.0), (4, 183.));
        assert_eq!(Grid::of(376.).columns, 2);
        assert_eq!(Grid::of(120.).columns, 1);
    }
}

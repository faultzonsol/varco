//! A page's picture as the window keeps it: GPUI images of [`TILE`] pixels, each made new
//! only when its piece of the page changes. The others stay on the graphics card as they
//! are.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use gpui_kit::{rgb, RenderImage, Rgba};
use varco_api::{Frame, TILE};

/// A page as it was drawn at some moment. Cheap to clone: the pieces are shared.
#[derive(Clone, Default)]
pub(super) struct Page {
    /// Device pixels.
    pub size: (u32, u32),
    /// By row and column.
    tiles: BTreeMap<(u32, u32), Piece>,
}

#[derive(Clone)]
struct Piece {
    image: Arc<RenderImage>,
    white: bool,
}

impl Piece {
    fn size(&self) -> (usize, usize) {
        let size = self.image.size(0);
        (size.width.0 as usize, size.height.0 as usize)
    }

    fn bgra(&self) -> &[u8] {
        self.image.as_bytes(0).unwrap_or_default()
    }

    fn pixel(&self, x: usize, y: usize) -> [u8; 4] {
        let at = (y * self.size().0 + x) * 4;
        self.bgra().get(at..at + 4).map_or([255; 4], |p| [p[0], p[1], p[2], p[3]])
    }
}

impl Page {
    /// The page after `frame`, which has what changed.
    pub fn update(&mut self, frame: Frame) {
        if self.size != (frame.width, frame.height) {
            self.size = (frame.width, frame.height);
            self.tiles.clear();
        }
        for tile in frame.tiles {
            // A block at a time: the compiler makes it many bytes per step, and
            // an animation brings pieces sixty times a second.
            let white = tile.bgra.chunks(4096).all(|block| block.iter().fold(255, |all, b| all & b) == 255);
            let Some(buffer) = image::RgbaImage::from_raw(tile.width, tile.height, tile.bgra) else {
                continue;
            };
            let image = Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]));
            self.tiles.insert((tile.y / TILE, tile.x / TILE), Piece { image, white });
        }
    }

    /// Each piece and its top left corner, in device pixels.
    pub fn pieces(&self) -> impl Iterator<Item = ((u32, u32), &Arc<RenderImage>)> {
        self.tiles.iter().map(|((row, column), piece)| ((column * TILE, row * TILE), &piece.image))
    }

    /// The pieces that `after` does not have any more.
    pub fn gone(&self, after: &Page) -> Vec<Arc<RenderImage>> {
        let stays = |at, image: &Arc<RenderImage>| after.tiles.get(at).is_some_and(|p| Arc::ptr_eq(&p.image, image));
        self.tiles.iter().filter(|(at, piece)| !stays(at, &piece.image)).map(|(_, piece)| piece.image.clone()).collect()
    }

    pub fn all_white(&self) -> bool {
        self.tiles.values().all(|piece| piece.white)
    }

    /// The pixels along the right edge, top to bottom.
    fn right(&self) -> impl Iterator<Item = [u8; 4]> {
        let column = self.size.0.saturating_sub(1) / TILE;
        self.tiles.iter().filter(move |((_, c), _)| *c == column).flat_map(|(_, piece)| {
            let (w, h) = piece.size();
            (0..h).map(move |y| piece.pixel(w - 1, y))
        })
    }

    /// The pixels along the bottom edge, left to right.
    fn bottom(&self) -> impl Iterator<Item = [u8; 4]> {
        let row = self.size.1.saturating_sub(1) / TILE;
        self.tiles.iter().filter(move |((r, _), _)| *r == row).flat_map(|(_, piece)| {
            let (w, h) = piece.size();
            (0..w).map(move |x| piece.pixel(x, h - 1))
        })
    }

    /// The page is larger than the last one shown (`before`, its size) and white
    /// all along the sides that grew: the page as laid out for the old size, and
    /// nothing drawn around it yet.
    pub fn undrawn_margin(&self, before: (u32, u32)) -> bool {
        let (wider, taller) = (self.size.0 > before.0, self.size.1 > before.1);
        (wider || taller)
            && (!wider || self.right().all(|p| p == [255; 4]))
            && (!taller || self.bottom().all(|p| p == [255; 4]))
    }

    /// The color most seen along the right and bottom edges, where a larger
    /// pane shows what the page has not drawn yet.
    pub fn edge_color(&self) -> Rgba {
        let mut seen: HashMap<[u8; 3], u32> = HashMap::new();
        for [b, g, r, _] in self.right().chain(self.bottom()) {
            *seen.entry([r, g, b]).or_default() += 1;
        }
        let color = seen.into_iter().max_by_key(|(_, n)| *n).map(|(c, _)| c);
        let [r, g, b] = color.unwrap_or([255; 3]);
        rgb(u32::from_be_bytes([0, r, g, b]))
    }

}

#[cfg(test)]
mod tests {
    use super::*;
    use varco_api::Tile;

    /// A small page, one tile.
    fn page(width: u32, height: u32, bgra: Vec<u8>) -> Page {
        let mut page = Page::default();
        page.update(Frame { tab: 1, width, height, tiles: vec![Tile { x: 0, y: 0, width, height, bgra }], moving: None });
        page
    }

    #[test]
    fn a_page_keeps_the_pieces_that_did_not_change() {
        let tile = |x, y, width, height, color: [u8; 4]| Tile {
            x, y, width, height, bgra: color.repeat((width * height) as usize),
        };
        let mut page = Page::default();
        let whole = vec![tile(0, 0, 256, 256, [255; 4]), tile(256, 0, 44, 256, [255; 4])];
        page.update(Frame { tab: 1, width: 300, height: 256, tiles: whole, moving: None });
        assert!(page.all_white());
        let before = page.clone();
        page.update(Frame { tab: 1, width: 300, height: 256, tiles: vec![tile(256, 0, 44, 256, [1, 2, 3, 255])], moving: None });
        assert!(!page.all_white());
        assert_eq!(before.gone(&page).len(), 1);
        // A new size: nothing of the old one stays.
        let before = page.clone();
        page.update(Frame { tab: 1, width: 10, height: 10, tiles: vec![tile(0, 0, 10, 10, [0, 0, 0, 255])], moving: None });
        assert_eq!((before.gone(&page).len(), page.pieces().count()), (2, 1));
    }

    #[test]
    fn the_color_behind_a_page_is_the_one_along_its_edges() {
        // A dark page 4 wide and 3 high, a black bar on top and a light picture inside.
        let (bar, dark, picture) = ([0, 0, 0, 255], [23, 17, 13, 255], [250, 250, 250, 255]);
        let rows = [[bar; 4], [dark, picture, picture, dark], [dark; 4]];
        assert_eq!(page(4, 3, rows.concat().concat()).edge_color(), rgb(0x0d1117));
        assert_eq!(Page::default().edge_color(), rgb(0xffffff));
    }

    #[test]
    fn a_white_margin_on_the_grown_sides_is_not_drawn_yet() {
        // A dark page 2x2 in a picture of 3x3, then the same page drawn in full.
        let (dark, white) = ([23, 17, 13, 255], [255; 4]);
        let rows = [[dark, dark, white], [dark, dark, white], [white; 3]];
        let margin = page(3, 3, rows.concat().concat());
        assert!(margin.undrawn_margin((2, 2)));
        assert!(margin.undrawn_margin((2, 3)), "only wider");
        assert!(!margin.undrawn_margin((3, 3)), "same size");
        assert!(!page(3, 3, [dark; 9].concat()).undrawn_margin((2, 2)));
    }
}

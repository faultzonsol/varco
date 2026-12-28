use super::*;
use crate::native::Raster;

const RED: [u8; 4] = [0, 0, 255, 255];
const BLUE: [u8; 4] = [255, 0, 0, 255];
const WHITE: [u8; 4] = [255; 4];

fn page(html: &str) -> Document {
    let mut doc = Document::parse(html.into());
    doc.images.push(Raster { width: 2, height: 1, rgba: vec![255, 0, 0, 255, 0, 0, 255, 255] });
    doc
}

fn draw(doc: &Document, size: (u32, u32), scale: f32, scroll: f32) -> (Layout, Picture) {
    let fonts = Fonts::new();
    let layout = Layout::new(doc, &fonts, size.0 as f32 / scale);
    let mut picture = Picture::default();
    layout.draw((&fonts, &doc.images), 1, size, scale, scroll, &mut picture);
    (layout, picture)
}

fn pixel(picture: &Picture, x: u32, y: u32) -> &[u8] {
    let start = ((y * picture.width + x) * 4) as usize;
    &picture.bgra[start..start + 4]
}

#[test]
fn intrinsic_dimensions_html_hints_and_css_constraints() {
    let doc = page("<style>img{display:block} #c{width:50%;height:auto} #d{max-width:100%}
        #e{box-sizing:border-box;border:2px solid;padding:1px;width:46px}
        #f{aspect-ratio:3/1} #g{max-height:1px}</style>
        <img data-varco-image=0 id=a>
        <img data-varco-image=0 id=b height=10>
        <img data-varco-image=0 id=c width=7 height=8>
        <img data-varco-image=0 id=d width=300>
        <img data-varco-image=0 id=e>
        <img data-varco-image=0 id=f width=30>
        <img data-varco-image=0 id=g width=40 height=10>");
    for width in [80., 160.] {
        let layout = Layout::new(&doc, &Fonts::new(), width);
        let size = |id| {
            let b = by_id(&layout, id);
            (b.width, b.height)
        };
        assert_eq!(size("a"), (2., 1.));
        assert_eq!(size("b"), (20., 10.));
        assert_eq!(size("c"), (width / 2., width / 4.));
        assert_eq!(size("d"), (width, width / 2.));
        assert_eq!(size("e"), (46., 26.));
        assert_eq!(size("f"), (30., 10.));
        assert_eq!(size("g"), (40., 1.));
    }
}

#[test]
fn scaled_image_scroll_and_parent_clip_preserve_source_coordinates_and_hit_area() {
    let doc = page("<div style='height:4px'></div>
        <div style='width:6px;height:3px;overflow:hidden'>
            <a href='next'><img id=a data-varco-image=0 width=8 style='image-rendering:pixelated'></a>
        </div>");
    let (layout, picture) = draw(&doc, (16, 8), 2., 5.);
    assert_eq!(pixel(&picture, 0, 0), RED);
    assert_eq!(pixel(&picture, 7, 3), RED);
    assert_eq!(pixel(&picture, 8, 3), BLUE);
    assert_eq!(pixel(&picture, 11, 3), BLUE);
    assert_eq!(pixel(&picture, 12, 3), WHITE);
    assert_eq!(pixel(&picture, 0, 4), WHITE);
    assert_eq!(layout.height, 7.);
    assert_eq!(layout.link_at(5., 1., 5.), Some(0));
    assert_eq!(layout.link_at(6., 1., 5.), None);
    assert_eq!(layout.link_at(4., 2., 5.), None);
    assert_eq!(layout.inspect(3., 1., 5.).unwrap().y, -1.);
}

#[test]
fn cropping_the_viewport_does_not_rescale_the_source() {
    let mut doc = page("<img data-varco-image=0>");
    doc.images[0].width = 1;
    doc.images[0].height = 2;
    let (_, picture) = draw(&doc, (2, 1), 1., 1.);
    assert_eq!(pixel(&picture, 0, 0), BLUE);
    assert_eq!(pixel(&picture, 1, 0), WHITE);
}

#[test]
fn interpolation_weights_transparent_samples_before_blending() {
    let mut doc = page("<body style='background:blue'><img data-varco-image=0 width=3 height=1>");
    // Transparent green must not bleed into the red-to-blue transition.
    doc.images[0].rgba[4..].copy_from_slice(&[0, 255, 0, 0]);
    let (_, picture) = draw(&doc, (4, 1), 1., 0.);
    assert_eq!(pixel(&picture, 0, 0), RED);
    assert_eq!(pixel(&picture, 1, 0), [128, 0, 128, 255]);
    assert_eq!(pixel(&picture, 2, 0), BLUE);
    doc.images[0].rgba[3] = 128;
    let (_, picture) = draw(&doc, (3, 1), 1., 0.);
    assert_eq!(pixel(&picture, 0, 0), [127, 0, 128, 255]);
}

#[test]
fn object_fit_centers_the_raster_and_clips_to_the_content_box() {
    let doc = page("<style>img{display:block;width:4px;height:4px;padding:1px;image-rendering:pixelated}</style>
        <img data-varco-image=0 style='object-fit:contain'>
        <img data-varco-image=0 style='object-fit:cover'>");
    let (_, picture) = draw(&doc, (6, 12), 1., 0.);
    assert_eq!(pixel(&picture, 1, 1), WHITE);
    assert_eq!(pixel(&picture, 1, 2), RED);
    assert_eq!(pixel(&picture, 4, 3), BLUE);
    assert_eq!(pixel(&picture, 4, 4), WHITE);
    assert_eq!(pixel(&picture, 0, 7), WHITE);
    assert_eq!(pixel(&picture, 1, 7), RED);
    assert_eq!(pixel(&picture, 4, 10), BLUE);
    assert_eq!(pixel(&picture, 5, 10), WHITE);
}

#[test]
fn inline_images_share_text_lines_and_move_with_alignment() {
    let doc = page("<p style='text-align:center'>A<img id=a data-varco-image=0 width=10>B</p>
        <p><img id=b data-varco-image=0 width=60><img id=c data-varco-image=0 width=60></p>");
    let (layout, picture) = draw(&doc, (100, 100), 1., 0.);
    let a = by_id(&layout, "a");
    assert!((43.0..47.0).contains(&a.x));
    assert!(a.y > 0. && a.y + a.height <= 20.);
    assert_eq!(pixel(&picture, 46, a.y.round() as u32), RED);
    let b = by_id(&layout, "b");
    let c = by_id(&layout, "c");
    assert_eq!((b.x, b.y, c.x, c.y), (0., 20., 0., 50.));
}

#[test]
fn missing_and_invalid_images_use_searchable_alternative_text() {
    let mut doc = page("<img alt='No source'><img data-varco-image=9 alt='Out of range'>
        <img data-varco-image=1 alt='Truncated'><img data-varco-image=0 alt='Not displayed'>");
    doc.images.push(Raster { width: 2, height: 2, rgba: vec![0; 8] });
    let (layout, picture) = draw(&doc, (500, 60), 1., 0.);
    let runs = layout.items.iter().filter_map(|item| match item {
        Paint::Text { text, .. } => Some(text.as_str()),
        _ => None,
    }).collect::<Vec<_>>();
    assert_eq!(runs, ["No source", "Out of range", "Truncated"]);
    assert!(picture.bgra.as_chunks::<4>().0.iter().any(|p| p[0] == p[1] && p[1] == p[2] && p[2] < 128));
}

#[test]
fn crossing_a_tile_boundary_and_repainting_use_the_current_document_pixels() {
    let mut doc = page("<img style='display:block;margin-left:255px' data-varco-image=0>");
    let (layout, mut picture) = draw(&doc, (260, 10), 1., 0.);
    let fonts = Fonts::new();
    let redraw = |doc: &Document, picture: &mut Picture| layout.draw((&fonts, &doc.images), 1, (260, 10), 1., 0., picture);
    assert!(redraw(&doc, &mut picture).tiles.is_empty());
    assert_eq!(pixel(&picture, 255, 0), RED);
    assert_eq!(pixel(&picture, 256, 0), BLUE);
    doc.images[0].rgba[4..].copy_from_slice(&[0, 0, 0, 255]);
    let changed = redraw(&doc, &mut picture);
    assert_eq!(changed.tiles.len(), 1);
    assert_eq!(changed.tiles[0].x, 256);
    assert_eq!(pixel(&picture, 256, 0), [0, 0, 0, 255]);
}

#[test]
fn object_position_uses_the_free_space_for_letterboxing_and_cropping() {
    let doc = page("<style>img{display:block;width:4px;height:4px;image-rendering:pixelated}</style>
        <img data-varco-image=0 style='object-fit:contain;object-position:bottom center'>
        <img data-varco-image=0 style='object-fit:cover;object-position:100% 50%'>");
    let (_, picture) = draw(&doc, (4, 8), 1., 0.);
    assert_eq!(pixel(&picture, 1, 1), WHITE);
    assert_eq!(pixel(&picture, 1, 2), RED);
    assert_eq!(pixel(&picture, 3, 3), BLUE);
    assert_eq!(pixel(&picture, 0, 4), BLUE);
    assert_eq!(pixel(&picture, 3, 7), BLUE);
}

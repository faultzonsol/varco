use super::*;
use super::super::document::Selector;
use crate::Picture;

fn render(html: &str, width: f32) -> Layout {
    Layout::new(&Document::parse(html.to_owned()), &Fonts::new(), width)
}

fn by_id<'a>(layout: &'a Layout, id: &str) -> &'a Element {
    layout.items.iter().find_map(|item| match item {
        Paint::Block { bounds, .. } if bounds.element_id == id => Some(bounds),
        _ => None,
    }).unwrap_or_else(|| panic!("no box for #{id}"))
}

#[test]
fn compound_selectors_specificity_important_and_inheritance() {
    let html = r#"<style>
        html { font-size: 20px; color: red }
        * { color: blue }
        body > div.a p.b.c[data-index="1"] { padding:2px 6px; background: green }
        div.a p.b, .unused { padding: 18px }
        #title { background: red; color: blue !important }
        p { color: green !important; background: white; }
        /* later important id wins */ #title { color: #fed !important }
        #title:hover { display: none }
    </style>
    <div class="a"><section><p id=title class="b c" data-index=1 style="color: red; background:#9cf">OK</p></section></div>"#;
    let doc = Document::parse(html.into());
    let layout = Layout::new(&doc, &Fonts::new(), 200.);
    let p = layout.node_at(1., 1., 0.).unwrap();
    assert_eq!(tag(&p), "p");
    assert!(Selector::parse("html div.a > section > p#title.b").unwrap().matches(&p));
    assert!(!Selector::parse("body > p").unwrap().matches(&p));
    assert!(Selector::parse("p:unknown").is_none());
    assert_eq!(layout.bounds(&p).unwrap().height, 29.);
    assert!(layout.items.iter().any(|item| matches!(item,
        Paint::Block { background: Some([255, 204, 153]), .. })));
    assert!(layout.items.iter().any(|item| matches!(item,
        Paint::Text { x, style, .. } if *x == 6. && style.font_size == 20. && style.color == [221, 238, 255])));
}

#[test]
fn content_width_margins_and_percentage_padding_resolve_on_resize() {
    let html = "<div id=a style='max-width:200px;margin:10px auto;padding:10px 5%;border:2px solid red'>
        <div id=b style='width:50%;height:20px;margin-left:10%'></div>
        </div><div id=c style='height:5px'></div>";
    for (width, x, inner_width) in [(400., 78., 200.), (160., 0., 140.)] {
        let layout = render(html, width);
        let a = by_id(&layout, "a");
        let b = by_id(&layout, "b");
        assert_eq!((a.x, a.y, a.height), (x, 10., 44.));
        assert_eq!((b.x, b.y, b.width), (x + 2. + width * 0.05 + inner_width * 0.1, 22., inner_width / 2.));
        assert_eq!(by_id(&layout, "c").y, 64.);
    }
}

#[test]
fn inline_fragments_wrap_and_only_the_link_words_are_clickable() {
    let layout = render("<p>Read <a href='next'>the <b>next</b> article now</a> here</p>", 110.);
    assert_eq!(layout.links.len(), 1);
    assert_eq!(layout.link_at(1., 1., 0.), None);
    let mut positions = Vec::new();
    for item in &layout.items {
        if let Paint::Block { bounds, .. } = item && matches!(bounds.tag.as_str(), "a" | "b") {
            assert_eq!(layout.link_at(bounds.x + 1., bounds.y + 1., 0.), Some(0));
            positions.push((bounds.x, bounds.y));
        }
    }
    assert!(positions[0].0 > 0. && positions[0].1 == 0.);
    assert!(positions.iter().any(|&(x, y)| x == 0. && y > 0.));
    assert_eq!(layout.link_at(109., 1., 0.), None);
}

#[test]
fn flex_row_reserves_gaps_and_distributes_remaining_space() {
    let layout = render("<div style='display:flex;align-items:center;gap:12px;height:60px'>
        <div id=a style='height:20px;width:40px'></div>
        <div id=b style='height:10px;flex:1'></div><div id=c style='height:30px;flex:2'></div>
        </div>", 304.);
    let (a, b, c) = (by_id(&layout, "a"), by_id(&layout, "b"), by_id(&layout, "c"));
    assert_eq!((a.x, a.y, a.width), (0., 20., 40.));
    assert_eq!((b.x, b.y, b.width), (52., 25., 80.));
    assert_eq!((c.x, c.y, c.width), (144., 15., 160.));
}

#[test]
fn border_and_contents_are_rasterized_at_device_scale() {
    let layout = render("<div style='box-sizing:border-box;width:16px;height:12px;border:2px solid #f00;background:rgb(0, 0, 255)'></div>", 20.);
    let mut picture = Picture::default();
    layout.draw((&Fonts::new(), &[]), 1, (40, 40), 2., 0., &mut picture);
    let pixel = |x: usize, y: usize| &picture.bgra[(40 * y + x) * 4..][..4];
    assert_eq!(pixel(3, 10), [0, 0, 255, 255]);
    assert_eq!(pixel(4, 10), [255, 0, 0, 255]);
    assert_eq!(pixel(10, 20), [0, 0, 255, 255]);
    assert_eq!(pixel(32, 10), [255; 4]);
}

#[test]
fn unsupported_or_hidden_fields_are_not_painted_or_focusable() {
    let layout = render("<input type=password value=secret><input type=hidden value=secret>
        <div hidden><input value=secret></div><input style='display:none' value=secret>
        <input type=search value=query>", 200.);
    assert_eq!(layout.controls.len(), 1);
    assert_eq!(layout.control_at(8., 8., 0.), Some(0));
    assert!(!layout.items.iter().any(|item| matches!(item, Paint::Text { text, .. } if text.contains("secret"))));
}

#[test]
fn small_page_geometry_agrees_with_the_firefox_measurements() {
    use serde_json::{Value, json};
    let pages: Vec<Value> = serde_json::from_str(include_str!("../../../tests/small_pages.json")).unwrap();
    for name in [
        "line-clamp",
        "the lh unit with a normal line height",
        "a <br> with display: block",
        "aspect-ratio with a height",
        "a column of flex items in a min-height",
        "percentages in a table cell with a height",
        "computed sizes of a border box",
        "overflow-wrap",
    ] {
        let page = pages.iter().find(|p| p["name"] == name).unwrap();
        let layout = render(page["html"].as_str().unwrap(), 800.);
        if name == "the lh unit with a normal line height" {
            let heights: Vec<_> = layout.items.iter().filter_map(|item| match item {
                Paint::Block { bounds, .. } if bounds.tag == "p" => Some(bounds.height),
                _ => None,
            }).collect();
            let [a, b, c] = heights[..] else { panic!("expected three lines") };
            assert_eq!(json!([a > 20., b == a, c == 2. * a]), page["firefox"], "{name}");
            continue;
        }
        let a = by_id(&layout, "a");
        let actual = match name {
            "line-clamp" | "a <br> with display: block" => json!(a.height as i32),
            "aspect-ratio with a height" => json!(["a", "b", "c"].map(|id| by_id(&layout, id).width as i32)),
            "a column of flex items in a min-height" => json!(a.y as i32),
            "percentages in a table cell with a height" => json!([a.y as i32, a.height as i32]),
            "computed sizes of a border box" => json!([format!("{}px", a.width), format!("{}px", a.height)]),
            "overflow-wrap" => {
                let fonts = Fonts::new();
                let fits = layout.items.iter().all(|item| {
                    let Paint::Text { text, style, x, .. } = item else { return true };
                    let font = fonts.scaled(*style, 1.);
                    x + text.chars().map(|ch| font.h_advance(font.glyph_id(ch))).sum::<f32>() <= 50.
                });
                json!([fits, a.height > 20.])
            }
            _ => unreachable!(),
        };
        assert_eq!(actual, page["firefox"], "{name}");
    }
}

#[test]
fn deeply_nested_layout_is_bounded_and_later_siblings_still_paint() {
    let html = format!("{}deep{}<p id=end>done</p>", "<div>".repeat(1000), "</div>".repeat(1000));
    let layout = render(&html, 200.);
    assert_eq!(by_id(&layout, "end").height, 20.);
}

#[test]
fn has_checks_live_descendants_and_direct_children_with_argument_specificity() {
    let doc = Document::parse("<style>div:has(> i.on) {height:30px}
        div:has(.on) {height:20px} div {height:10px}</style>
        <div id=a><div id=b><i class=on></i></div></div>".to_owned());
    let layout = Layout::new(&doc, &Fonts::new(), 200.);
    assert_eq!(by_id(&layout, "a").height, 20.);
    assert_eq!(by_id(&layout, "b").height, 30.);
    let outer = doc.body.children.borrow()[0].clone();
    let inner = outer.children.borrow()[0].clone();
    inner.children.borrow_mut().clear();
    let layout = Layout::new(&doc, &Fonts::new(), 200.);
    assert_eq!(by_id(&layout, "a").height, 10.);
    assert_eq!(by_id(&layout, "b").height, 10.);
    assert!(Selector::parse("div:has(:has(.on))").is_none());
    assert!(Selector::parse("div:has(>)").is_none());
}

#[test]
fn scroll_width_measures_descendant_line_advances_excluding_borders_and_siblings() {
    let doc = Document::parse("<style>div {width:50px;border:2px solid;padding:4px}</style>
        <div><span>aaaaaaaaaaaaaaaaaaa</span></div><div style='overflow-wrap:break-word'>aaaaaaaaaaaaaaaaaaa</div>
        <div><p style='width:120px'>text</p></div>".to_owned());
    let layout = Layout::new(&doc, &Fonts::new(), 300.);
    let widths = doc.body.children.borrow().iter().filter(|n| tag(n) == "div")
        .map(|n| layout.scroll_width(n)).collect::<Vec<_>>();
    assert!(widths[0] > 100.);
    assert_eq!(&widths[1..], [58., 124.]);
}

mod images;
mod media;

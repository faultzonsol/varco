use super::*;
use crate::native::document::supported_media;

#[test]
fn resize_recomputes_root_and_descendant_styles_at_inclusive_bounds() {
    let doc = Document::parse(r#"<style>
        html { font-size: 30px }
        #box { width: 3em; height: 1em }
        @media only SCREEN and (min-width: 20em) and (max-width: 40REM) {
            html { font-size: 22px; background: green }
            #box { width: 2em }
        }
    </style><div id=box></div>"#.into());
    let fonts = Fonts::new();
    // Media query em and rem use the initial 16px font, even when matching
    // the rule itself changes the computed root font size.
    for width in [319.5, 320., 450., 640., 640.5, 400., 280.] {
        let layout = Layout::new(&doc, &fonts, width);
        let b = by_id(&layout, "box");
        if (320.0..=640.).contains(&width) {
            assert_eq!((b.width, b.height), (44., 22.), "viewport {width}");
            assert_eq!(layout.background, [0, 128, 0]);
        } else {
            assert_eq!((b.width, b.height), (90., 30.), "viewport {width}");
            assert_eq!(layout.background, [255; 3]);
        }
    }
}

#[test]
fn alternatives_are_disjunctive_and_nested_groups_restrict_their_parent() {
    let doc = Document::parse(r#"<style>
        div { width: 10px; height: 1px }
        @media print, (max-width: 300px), screen and (min-width: 700px) {
            div { width: 20px }
            @media all and (min-width: 200px) and (max-width: 800px) {
                div { height: 2px }
            }
        }
        @media (width: 700px) { div { width: 30px } }
    </style><div id=box></div>"#.into());
    let fonts = Fonts::new();
    for (width, expected) in [(180., (20., 1.)), (240., (20., 2.)), (500., (10., 1.)),
        (700., (30., 2.)), (800., (20., 2.)), (900., (20., 1.))] {
        let layout = Layout::new(&doc, &fonts, width);
        let b = by_id(&layout, "box");
        assert_eq!((b.width, b.height), expected, "viewport {width}");
    }
}

#[test]
fn media_preserves_importance_specificity_and_source_order() {
    let html = r#"<style>
        #box { width: 15px; height: 5px !important }
        @media screen {
            div { width: 25px; height: 25px !important }
            #box { height: /* note */ 12px !important }
        }
        #box { width: 30px }
    </style>
    <style media="all and (min-width: 500px)">
        @media (max-width: 600px) { #box { width: 35px } }
    </style>
    <style media="print">#box { height: 50px !important }</style>
    <div id=box></div>"#;
    for (width, expected) in [(300., 30.), (550., 35.), (610., 30.)] {
        let layout = render(html, width);
        let b = by_id(&layout, "box");
        assert_eq!((b.width, b.height), (expected, 12.));
    }
}

#[test]
fn comments_in_and_after_functions_preserve_the_enclosing_rule() {
    let html = r#"<style>@media screen {
        div:has(span)/* selector */ { background: rgb(1, /* green */2, 3)/* rgb */; height: 20px }
    }</style><div><span></span></div>"#;
    let layout = render(html, 300.);
    assert!(layout.items.iter().any(|item| matches!(item,
        Paint::Block { background: Some([3, 2, 1]), .. })));
}

#[test]
fn unsupported_groups_and_excessive_nesting_do_not_leak_rules() {
    let css = format!("{} #box {{ width: 80px }} {}", "@media screen {".repeat(200), "}".repeat(200));
    let html = format!(r#"<style>
        div {{ width: 40px }}
        @media print {{ div {{ width: 50px }} #box {{ width: 60px }} }}
        @media (orientation: landscape) {{ #box {{ width: 65px }} }}
        @supports (display:grid) {{ div {{ width: 66px }} #box {{ width: 70px }} }}
        {css}
        @media screen /* note */ and (min-width: 0) {{ #box {{ height: 8px }} }}
    </style><div id=box></div>"#);
    let layout = render(&html, 400.);
    let b = by_id(&layout, "box");
    assert_eq!((b.width, b.height), (40., 8.));
}

#[test]
fn reader_accepts_only_complete_supported_query_lists() {
    for query in ["screen", "Only ALL", "(min-width: 0)", "screen and (max-width: 35.5em)",
        "(min-width: 10px) and (max-width: 30rem), (width: 991.5px)"] {
        assert!(supported_media(query), "{query}");
    }
    for query in ["", "only", "screen,", ",screen", "screen,print", "all and", "screen (min-width:80px)",
        "(min-width: 1)", "(min-width: -2px)", "(min-width: 1e99px)", "(max-width: 55%)",
        "screen and (width: 1px", "screen and (width: 1px))", "screen and ()", "screen or all",
        "screen/**/", "scr\\65 en", "all {}", "all;</style>", "print and (min-width: 1px)"] {
        assert!(!supported_media(query), "{query}");
    }
    assert!(!supported_media(&format!("screen{}", " ".repeat(512))));
}

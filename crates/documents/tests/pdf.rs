//! The words of a page, and where they are.
#![cfg(feature = "pdf")]

use varco_documents::pdf::{Book, Text, TextCache};

/// One page of 200 by 100 with this content.
fn text(content: &str) -> Text {
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".into(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 4 0 R /Resources << /Font << /F 5 0 R >> >> >>".into(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".into(),
    ];
    let mut file = "%PDF-1.4\n".to_owned();
    let mut table = "xref\n0 6\n0000000000 65535 f \n".to_owned();
    for (index, object) in objects.iter().enumerate() {
        table += &format!("{:010} 00000 n \n", file.len());
        file += &format!("{} 0 obj\n{object}\nendobj\n", index + 1);
    }
    let end = file.len();
    file += &format!("{table}trailer << /Size 6 /Root 1 0 R >>\nstartxref\n{end}\n%%EOF");
    let book = Book::open(file.into_bytes()).unwrap();
    book.text(&TextCache::new(), 0).unwrap()
}

#[test]
fn a_page_is_read_in_lines_and_words() {
    // Two lines, a gap in place of a space, and a word drawn twice to be bold.
    let page = text("BT /F 10 Tf 20 70 Td [(Two) -400 (small)] TJ 0 -14 Td (Gardens, here) Tj ET BT /F 10 Tf 20.1 56 Td (Gardens) Tj ET");
    assert_eq!(page.slice(0..usize::MAX), "Two small\nGardens, here");
    let [x0, y0, x1, y1] = page.letters[0].area;
    assert!((x0 - 20.).abs() < 0.1 && x1 > 24. && y0 < 30. && y1 > 30. && y1 - y0 < 11., "{:?}", page.letters[0]);
    // A press on the second line, near its beginning, and one far to its right.
    assert_eq!(page.word(page.nearest(22., 42.).0), 8..15);
    assert_eq!(page.slice(8..15), "Gardens");
    assert_eq!(page.nearest(190., 42.).1, page.letters.len());
    assert_eq!(page.nearest(0., 0.), (0, 0));
    assert_eq!(page.areas(0..usize::MAX).len(), 2);
}

#[test]
fn words_are_found_in_any_case_and_across_lines() {
    let page = text("BT /F 10 Tf 20 70 Td (The Moon and the) Tj 0 -14 Td (moon rose) Tj ET");
    let found = |words: &str| page.find(words).into_iter().map(|range| page.slice(range)).collect::<Vec<_>>();
    assert_eq!(found("MOON"), ["Moon", "moon"]);
    assert_eq!(found("  the moon"), ["The Moon", "the\nmoon"]);
    assert!(found(" ").is_empty() && found("sun").is_empty());
    let none = text("");
    assert!(none.letters.is_empty() && none.find("a").is_empty() && none.slice(0..9).is_empty() && none.word(0).is_empty());
}

#[test]
fn text_that_goes_up_is_one_line() {
    let page = text("BT /F 10 Tf 0 1 -1 0 100 20 Tm (Up the side) Tj ET");
    assert_eq!(page.slice(0..usize::MAX), "Up the side");
}

//! What a version brought, as its notes say it: headings, paragraphs and lists, without their signs.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use varco_ui::theme::{Palette, size};

#[derive(Debug, PartialEq)]
enum Part { Heading(String), Point(String), Text(String) }

/// The words of a line: no stars, no back quotes, and of a link its name.
fn words(line: &str) -> String {
    let mut plain = String::new();
    let mut rest = line;
    while let Some((before, after)) = rest.split_once('[') {
        let Some((name, (address, end))) = after.split_once("](").and_then(|(name, after)| Some((name, after.split_once(')')?))) else { break };
        let _ = address;
        plain.extend([before, name]);
        rest = end;
    }
    plain.push_str(rest);
    plain.replace("**", "").replace('`', "")
}

/// A line that goes on from the one before belongs to it. Tables and rules are left out.
fn parts(notes: &str) -> Vec<Part> {
    let mut all = Vec::new();
    let mut open = false;
    for line in notes.lines() {
        let text = line.trim();
        if text.is_empty() || text.starts_with('|') || text.starts_with("---") { open = false; continue }
        if let Some(heading) = text.strip_prefix('#') {
            all.push(Part::Heading(words(heading.trim_start_matches('#').trim())));
            open = false;
        } else if let Some(point) = text.strip_prefix("- ") {
            all.push(Part::Point(words(point)));
            open = true;
        } else if open && let Some(Part::Point(last) | Part::Text(last)) = all.last_mut() {
            last.push(' ');
            last.push_str(&words(text));
        } else {
            all.push(Part::Text(words(text)));
            open = true;
        }
    }
    all
}

pub fn view(notes: &str, p: &Palette) -> Vec<AnyElement> {
    parts(notes).into_iter().enumerate().map(|(i, part)| match part {
        Part::Heading(text) => div().when(i > 0, |el| el.pt(px(16.))).pb(px(4.)).text_size(px(size::TITLE)).line_height(px(20.)).font_weight(FontWeight::SEMIBOLD).child(text),
        Part::Point(text) => div().flex().gap(px(8.)).py(px(3.)).child(div().flex_none().text_color(p.muted).child("•")).child(div().flex_1().min_w_0().child(text)),
        Part::Text(text) => div().py(px(4.)).child(text),
    }.into_any_element()).collect()
}

#[cfg(test)]
mod tests {
    use super::{Part, parts};

    #[test]
    fn the_notes_without_their_signs() {
        assert_eq!(parts("# One\n\n**Bold** and [a link](https://example.com/a) here,\non two lines.\n\n- `first`\n  goes on\n- second\n\n| a | b |\n"), [
            Part::Heading("One".into()), Part::Text("Bold and a link here, on two lines.".into()), Part::Point("first goes on".into()), Part::Point("second".into()),
        ]);
        assert_eq!(parts("an [open bracket"), [Part::Text("an [open bracket".into())]);
    }
}

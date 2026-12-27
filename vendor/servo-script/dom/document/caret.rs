/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: the caret moved through a page's text, by the arrows in an editable
//! element and by `Selection.modify`. Upstream had neither: in editors like Lexical Backspace
//! took nothing away, and the arrows did nothing in any.
//!
//! The text around the caret is read into [`Piece`]s, as it is on the page: spaces that collapse
//! are one, a new block and a `<br>` are a line's end, what is not editable is one character.

use euclid::{Point2D, Rect, Size2D};
use js::context::JSContext;
use layout_api::HitTestFlags;
use script_bindings::inheritance::Castable;
use servo_base::{Rope, RopeMovement};
use servo_base::text::Utf8CodeUnits;
use style::computed_values::direction::T as Direction;
use style::computed_values::white_space_collapse::T as WhiteSpaceCollapse;
use style_traits::CSSPixel;

use crate::dom::bindings::codegen::Bindings::DOMRectBinding::DOMRectMethods;
use crate::dom::bindings::codegen::Bindings::DocumentBinding::DocumentMethods;
use crate::dom::bindings::codegen::Bindings::ElementBinding::ElementMethods;
use crate::dom::bindings::codegen::Bindings::HTMLElementBinding::HTMLElementMethods;
use crate::dom::bindings::codegen::Bindings::NodeBinding::NodeMethods;
use crate::dom::bindings::codegen::Bindings::SelectionBinding::SelectionMethods;
use crate::dom::bindings::root::DomRoot;
use crate::dom::bindings::str::DOMString;
use crate::dom::characterdata::CharacterData;
use crate::dom::document::Document;
use crate::dom::element::Element;
use crate::dom::execcommand::basecommand::CommandName;
use crate::dom::html::htmlbrelement::HTMLBRElement;
use crate::dom::html::htmlelement::HTMLElement;
use crate::dom::html::htmlimageelement::HTMLImageElement;
use crate::dom::iterators::ShadowIncluding;
use crate::dom::node::{Node, NodeTraits};
use crate::dom::range::Range;
use crate::dom::selection::Selection;
use crate::dom::staticrange::StaticRange;
use crate::dom::text::Text;

/// Where a caret is: a node and an offset in it.
type Place = (DomRoot<Node>, u32);

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Unit {
    Character,
    Word,
    Line,
    LineBoundary,
    DocumentBoundary,
}

enum Piece {
    /// Characters of a text, from an offset in it.
    Text(Place, String),
    /// Spaces that are one on the page, from an offset to another.
    Space(Place, u32),
    /// A picture, or what is not editable among what is: before it.
    Atom(Place),
    /// Nothing, on a line of its own.
    Empty(Place),
    Break,
}

impl Piece {
    fn text(&self) -> &str {
        match self {
            Piece::Text(_, text) => text,
            Piece::Space(..) => " ",
            Piece::Atom(_) => "\u{fffc}",
            Piece::Empty(_) => "",
            Piece::Break => "\n",
        }
    }

    /// The place `at` bytes into its text.
    fn place(&self, at: usize) -> Option<Place> {
        let ((node, offset), more) = match self {
            Piece::Text(place, text) => (place, text[..at].encode_utf16().count() as u32),
            Piece::Space(place, end) => (place, if at == 0 { 0 } else { end - place.1 }),
            Piece::Atom(place) => (place, (at != 0) as u32),
            Piece::Empty(place) => (place, 0),
            Piece::Break => return None,
        };
        Some((node.clone(), offset + more))
    }
}

/// The pieces from `from` on, in the order of the page, until `breaks` lines have ended and
/// another does. (Collected walking away from the caret, one kind of end of a line at a time.)
struct Walk {
    pieces: Vec<Piece>,
    forward: bool,
    /// A line has ended, and nothing has come after it yet.
    pending: bool,
    ended: usize,
}

impl Walk {
    fn push(&mut self, piece: Piece) {
        if std::mem::take(&mut self.pending) {
            self.pieces.push(Piece::Break);
            self.ended += 1;
        }
        self.pieces.push(piece);
    }

    fn push_text(&mut self, cx: &mut JSContext, node: &DomRoot<Node>, from: u32, to: u32) {
        let Some(data) = node.downcast::<CharacterData>().map(|text| text.data().to_string()) else {
            return;
        };
        let units: Vec<u16> = data.encode_utf16().collect();
        let Some(units) = units.get(from as usize..to as usize) else {
            return;
        };
        let collapse = node
            .GetParentElement()
            .and_then(|parent| parent.style(cx))
            .map(|style| style.get_inherited_text().white_space_collapse);
        let space = |unit: u16| match collapse {
            Some(WhiteSpaceCollapse::Collapse) => matches!(unit, 9 | 10 | 13 | 32),
            Some(WhiteSpaceCollapse::PreserveBreaks) => matches!(unit, 9 | 13 | 32),
            _ => false,
        };
        let mut offset = from;
        let mut pieces: Vec<Piece> = units
            .chunk_by(|a, b| space(*a) == space(*b))
            .map(|run| {
                let start = (node.clone(), offset);
                offset += run.len() as u32;
                if space(run[0]) {
                    Piece::Space(start, offset)
                } else {
                    Piece::Text(start, String::from_utf16_lossy(run))
                }
            })
            .collect();
        if !self.forward {
            pieces.reverse();
        }
        for piece in pieces {
            self.push(piece);
        }
    }

    fn run(cx: &mut JSContext, root: &Node, from: &Place, forward: bool, breaks: usize) -> Vec<Piece> {
        let mut walk = Walk { pieces: vec![], forward, pending: false, ended: 0 };
        let (start, offset) = from;
        let on = |node: &Node| {
            if forward {
                node.following_nodes(root, ShadowIncluding::No).next()
            } else {
                node.preceding_nodes(root).next()
            }
        };
        let past = |node: &Node| {
            if forward {
                node.following_nodes(root, ShadowIncluding::No).next_skipping_children()
            } else {
                node.preceding_nodes(root).next()
            }
        };
        let mut next = if start.is::<Text>() {
            let (from, to) = if forward { (*offset, start.len()) } else { (0, *offset) };
            walk.push_text(cx, start, from, to);
            past(start)
        } else if forward {
            start.children().nth(*offset as usize).or_else(|| past(start))
        } else {
            let before = offset.checked_sub(1).and_then(|index| start.children().nth(index as usize));
            before
                .map(|mut last| {
                    while let Some(child) = last.GetLastChild() {
                        last = child;
                    }
                    last
                })
                .or_else(|| past(start))
        };

        let mut block = start.block_node_of(cx);
        // Going back, the `<br>` just met, before what is on its line: with nothing there, the
        // line is empty and the caret stands before it.
        let mut empty: Option<Place> = None;
        let mut last_atom: Option<DomRoot<Node>> = None;
        while let Some(node) = next {
            if &*node == root {
                break;
            }
            next = on(&node);
            let atom = node
                .inclusive_ancestors(ShadowIncluding::No)
                .take_while(|ancestor| &**ancestor != root)
                .filter(|ancestor| {
                    ancestor
                        .downcast::<HTMLElement>()
                        .is_some_and(|element| element.ContentEditable().str() == "false")
                })
                .last();
            if atom.is_some() && atom == last_atom {
                continue;
            }
            let is_atom = atom.is_some() || node.is::<HTMLImageElement>();
            let is_br = !is_atom && node.is::<HTMLBRElement>();
            if !is_atom && !is_br && !node.is::<Text>() {
                continue;
            }
            last_atom = atom.clone();
            let node = atom.unwrap_or(node);
            if !is_br && !node.is_visible(cx) {
                continue;
            }

            let its_block = node.block_node_of(cx);
            if its_block != block {
                block = its_block;
                if let Some(place) = empty.take() {
                    walk.push(Piece::Empty(place));
                }
                walk.pending = true;
            }
            let before = || Some((node.GetParentNode()?, node.index()));
            if is_br {
                if forward && walk.pending {
                    empty = before();
                }
                if let Some(place) = empty.take() {
                    walk.push(Piece::Empty(place));
                }
                if !forward {
                    empty = before();
                }
                walk.pending = true;
            }
            if walk.pending && walk.ended >= breaks {
                break;
            }
            if is_br {
                continue;
            }
            empty = None;
            if is_atom {
                if let Some(place) = before() {
                    walk.push(Piece::Atom(place));
                }
            } else {
                walk.push_text(cx, &node, 0, node.len());
            }
        }
        if let Some(place) = empty {
            if walk.ended < breaks {
                walk.push(Piece::Empty(place));
            }
        }

        let mut pieces = walk.pieces;
        // Spaces that end or begin a line are not on the page. (The first is the caret's.)
        let edge = |piece: Option<&Piece>| matches!(piece, None | Some(Piece::Break | Piece::Space(..)));
        let mut index = pieces.len();
        while index > forward as usize {
            index -= 1;
            if matches!(pieces[index], Piece::Space(..)) &&
                (edge(pieces.get(index + 1)) ||
                    index > 0 && matches!(pieces[index - 1], Piece::Break))
            {
                pieces.remove(index);
            }
        }
        if !forward {
            pieces.reverse();
        }
        pieces
    }
}

/// What a character is to a word, as in Firefox.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Space,
    Punctuation,
    Letter,
    Ideograph,
    Hiragana,
    Katakana,
    Emoji,
    Atom,
}

impl Kind {
    /// `None`: it goes with the character before it.
    fn of(c: char) -> Option<Kind> {
        Some(match c {
            '\u{300}'..='\u{36f}' | '\u{200b}' | '\u{200d}' | '\u{20d0}'..='\u{20ff}' | '\u{30fc}' |
            '\u{fe00}'..='\u{fe0f}' | '\u{feff}' => return None,
            c if c.is_whitespace() => Kind::Space,
            '\u{fffc}' => Kind::Atom,
            '\u{3041}'..='\u{309f}' => Kind::Hiragana,
            '\u{30a0}'..='\u{30ff}' => Kind::Katakana,
            '\u{3005}' | '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{3ffff}' => {
                Kind::Ideograph
            },
            '\u{2600}'..='\u{27bf}' | '\u{1f000}'..='\u{1faff}' => Kind::Emoji,
            c if c == '_' || c.is_alphanumeric() => Kind::Letter,
            _ => Kind::Punctuation,
        })
    }
}

/// How many bytes of `text` a move by a word passes, from its start or from its end. The
/// punctuation after a word goes with it: `one,|` `foo.|bar`.
fn word_length(text: &str, forward: bool) -> usize {
    let chars: Box<dyn Iterator<Item = char>> =
        if forward { Box::new(text.chars()) } else { Box::new(text.chars().rev()) };
    let (mut passed, mut marks) = (0, 0);
    let mut last = None;
    let mut after_a_word = false;
    for c in chars {
        let Some(kind) = Kind::of(c) else {
            marks += c.len_utf8();
            continue;
        };
        if forward {
            passed += std::mem::take(&mut marks);
        }
        if let Some(last) = last {
            let stop = kind == Kind::Space || match (last, kind) {
                (Kind::Punctuation, Kind::Punctuation) => false,
                (Kind::Punctuation, _) => forward && after_a_word,
                (_, Kind::Punctuation) => !forward,
                _ => last != kind,
            };
            if stop {
                return passed;
            }
        }
        if kind != Kind::Space {
            last = Some(kind);
            after_a_word |= kind != Kind::Punctuation;
        }
        passed += c.len_utf8() + std::mem::take(&mut marks);
    }
    passed + marks
}

/// The place after a move of `unit`, a character or a word, from the start of `pieces` or from
/// their end.
fn moved_in(pieces: &[Piece], forward: bool, unit: Unit) -> Option<Place> {
    let text: String = pieces.iter().map(Piece::text).collect();
    let start = if forward { 0 } else { text.len() };
    let at = if unit == Unit::Word {
        let length = word_length(&text, forward);
        if forward { length } else { start - length }
    } else {
        character_beside(&text, start, forward)
    };
    if at == start {
        return None;
    }
    place_in(pieces, at, forward)
}

fn character_beside(text: &str, start: usize, forward: bool) -> usize {
    let rope = Rope::new(text.to_owned());
    let mut at = start;
    loop {
        let index = rope.utf8_offset_to_rope_index(Utf8CodeUnits(at as u32));
        let index = rope.move_by(index, RopeMovement::Grapheme, if forward { 1 } else { -1 });
        let next = rope.index_to_utf8_offset(index).0 as usize;
        if next == at {
            break;
        }
        // Characters that take no room are passed with the one after them.
        let passed = &text[at.min(next)..at.max(next)];
        at = next;
        if !passed.chars().all(|c| matches!(c, '\u{200b}' | '\u{feff}')) {
            break;
        }
    }
    at
}

/// The place `at` bytes into the text of `pieces`.
fn place_in(pieces: &[Piece], at: usize, forward: bool) -> Option<Place> {
    let mut from = 0;
    let places = pieces.iter().filter_map(|piece| {
        let len = piece.text().len();
        let place = (from <= at && at <= from + len).then(|| piece.place(at - from)).flatten();
        from += len;
        place
    });
    // Between two nodes, the one it comes from; beside what is not editable, the text.
    let mut places: Vec<Place> = places.collect();
    if !forward {
        places.reverse();
    }
    let text = places.iter().position(|(node, _)| node.is::<Text>());
    (!places.is_empty()).then(|| places.swap_remove(text.unwrap_or(0)))
}

/// The last place before the caret's line ends, or the first.
fn end_of_line(pieces: &[Piece], forward: bool) -> Option<Place> {
    let on_line = |piece: &&Piece| !matches!(piece, Piece::Break);
    if forward {
        let piece = pieces.iter().take_while(on_line).last()?;
        piece.place(piece.text().len())
    } else {
        pieces.iter().rev().take_while(on_line).last()?.place(0)
    }
}

/// The place of the next line that begins its text, or the end of the one before.
fn over_the_break(pieces: &[Piece], forward: bool) -> Option<Place> {
    let not_break = |piece: &&Piece| !matches!(piece, Piece::Break);
    if forward {
        pieces.iter().skip_while(not_break).nth(1)?.place(0)
    } else {
        let piece = pieces.iter().rev().skip_while(not_break).nth(1)?;
        piece.place(piece.text().len())
    }
}

fn bounds(cx: &mut JSContext, node: &Node) -> Option<Rect<f32, CSSPixel>> {
    let rect = node.downcast::<Element>()?.GetBoundingClientRect(cx);
    Some(Rect::new(
        Point2D::new(rect.X() as f32, rect.Y() as f32),
        Size2D::new(rect.Width() as f32, rect.Height() as f32),
    ))
}

/// Where the caret is drawn.
pub(crate) fn caret_rect(cx: &mut JSContext, (node, offset): &Place) -> Option<Rect<f32, CSSPixel>> {
    if node.is::<Text>() {
        let mut rects = |end: u32| {
            Range::new(cx, &node.owner_doc(), node, *offset, node, end).client_rects(cx)
        };
        let mut rect = *rects(*offset).last()?;
        // Where a line wraps, the caret is at the start of the next.
        if *offset < node.len() {
            if let Some(after) = rects(*offset + 1).last() {
                if after.origin.y > rect.origin.y && after.size.width > rect.size.width {
                    rect = *after;
                }
            }
        }
        return Some(Rect::new(
            Point2D::new(rect.origin.x.to_f32_px(), rect.origin.y.to_f32_px()),
            Size2D::new(rect.size.width.to_f32_px(), rect.size.height.to_f32_px()),
        ));
    }
    let child = node.children().nth(*offset as usize);
    if let Some(rect) = child.and_then(|child| bounds(cx, &child)) {
        if rect.size.height > 0.0 {
            return Some(rect);
        }
    }
    bounds(cx, node)
}

/// The place at a point of the page's view, if it is in `root`.
fn place_at(cx: &mut JSContext, root: &Node, x: f32, y: f32) -> Option<Place> {
    let place = root
        .owner_window()
        .hit_test_from_point_in_viewport(cx, HitTestFlags::IncludeDomPosition, Point2D::new(x, y))?
        .dom_position_for_selection?;
    root.is_inclusive_ancestor_of(&place.container)
        .then_some((place.container, place.offset))
}

/// The place on the line above or below, `column` pixels from the left of `root`.
fn other_line(cx: &mut JSContext, root: &Node, from: &Place, forward: bool, column: f32) -> Option<Place> {
    let caret = caret_rect(cx, from)?;
    let is_past = |rect: &Rect<f32, CSSPixel>| {
        let middle = rect.center().y;
        if forward { middle > caret.max_y() } else { middle < caret.min_y() }
    };
    let area = bounds(cx, root)?;
    let step = (caret.size.height / 3.0).max(3.0);
    let mut found = None;
    let mut y = if forward { caret.max_y() + 1.0 } else { caret.min_y() - 1.0 };
    for _ in 0..200 {
        if y < area.min_y() || y > area.max_y() {
            break;
        }
        if let Some(place) = place_at(cx, root, area.min_x() + column, y) {
            if let Some(rect) = caret_rect(cx, &place).filter(is_past) {
                found = Some((place, rect));
                break;
            }
        }
        y += if forward { step } else { -step };
    }
    // A line with nothing on it is not found by its text.
    let pieces = Walk::run(cx, root, from, forward, 1);
    let next = over_the_break(&pieces, forward).and_then(|place| {
        let rect = caret_rect(cx, &place).filter(is_past)?;
        Some((place, rect))
    });
    match (found, next) {
        (Some((place, rect)), Some((next, next_rect))) => {
            let nearer = if forward {
                next_rect.max_y() <= rect.min_y() + 1.0
            } else {
                next_rect.min_y() >= rect.max_y() - 1.0
            };
            Some(if nearer { next } else { place })
        },
        (found, next) => found.or(next).map(|(place, _)| place),
    }
}

/// The end of the caret's line as it is laid out, or its start.
fn line_boundary(cx: &mut JSContext, root: &Node, from: &Place, forward: bool) -> Option<Place> {
    let caret = caret_rect(cx, from)?;
    if let Some(area) = from.0.block_node_of(cx).and_then(|block| bounds(cx, &block)) {
        let x = if forward { area.max_x() - 1.0 } else { area.min_x() + 1.0 };
        let y = caret.center().y;
        if let Some(place) = place_at(cx, root, x, y) {
            let on_it = |rect: &Rect<f32, CSSPixel>| rect.min_y() < y && y < rect.max_y();
            if caret_rect(cx, &place).as_ref().is_some_and(on_it) {
                return Some(place);
            }
            // A line that wraps ends before its last space: after it is the next line.
            let pieces = Walk::run(cx, root, &place, false, 1);
            let before = moved_in(&pieces, false, Unit::Character)?;
            if forward && caret_rect(cx, &before).as_ref().is_some_and(on_it) {
                return Some(before);
            }
        }
    }
    let pieces = Walk::run(cx, root, from, forward, 0);
    end_of_line(&pieces, forward)
}

fn document_boundary(cx: &mut JSContext, root: &Node, forward: bool) -> Option<Place> {
    let end = if forward { root.len() } else { 0 };
    let pieces = Walk::run(cx, root, &(DomRoot::from_ref(root), end), !forward, 1);
    let mut pieces = pieces.iter().filter(|piece| !matches!(piece, Piece::Break));
    if forward {
        let piece = pieces.next_back()?;
        piece.place(piece.text().len())
    } else {
        pieces.next()?.place(0)
    }
}

impl Selection {
    fn focus_place(&self, cx: &mut JSContext) -> Option<Place> {
        Some((self.GetFocusNode(cx)?, self.FocusOffset(cx)))
    }

    /// Whether what goes left there goes forward.
    pub(crate) fn is_right_to_left(&self, cx: &mut JSContext) -> bool {
        self.GetFocusNode(cx)
            .and_then(|node| node.inclusive_ancestors(ShadowIncluding::No).find_map(DomRoot::downcast::<Element>))
            .and_then(|element| element.style(cx))
            .is_some_and(|style| style.get_inherited_box().direction == Direction::Rtl)
    }

    /// Move the selection's focus, and with it its anchor unless `extend`. It does not leave the
    /// editable element it is in.
    pub(crate) fn move_focus(&self, cx: &mut JSContext, extend: bool, forward: bool, unit: Unit) {
        let Some(from) = self.focus_place(cx) else {
            return;
        };
        let root = from
            .0
            .editing_host_of()
            .or_else(|| from.0.owner_doc().GetBody().map(DomRoot::upcast))
            .filter(|root| root.is_inclusive_ancestor_of(&from.0));
        let Some(root) = root else {
            return;
        };
        // Up and Down keep the column they began at, also through a shorter line.
        let column = self.kept_column(&from.0, from.1);
        self.forget_column();
        let to = match unit {
            Unit::Character | Unit::Word => {
                let pieces = Walk::run(cx, &root, &from, forward, 1);
                moved_in(&pieces, forward, unit)
            },
            // On the last line it goes to its end, on the first to its start.
            Unit::Line => {
                let column = column.or_else(|| {
                    Some(caret_rect(cx, &from)?.min_x() - bounds(cx, &root)?.min_x())
                });
                let place = column.and_then(|column| {
                    let (node, offset) = other_line(cx, &root, &from, forward, column)?;
                    self.keep_column(&node, offset, column);
                    Some((node, offset))
                });
                place.or_else(|| document_boundary(cx, &root, forward))
            },
            Unit::LineBoundary => line_boundary(cx, &root, &from, forward),
            Unit::DocumentBoundary => document_boundary(cx, &root, forward),
        };
        let (node, offset) = to.unwrap_or(from);
        let _ = if extend {
            self.Extend(cx, &node, offset)
        } else {
            self.Collapse(cx, Some(&node), offset)
        };
    }

    /// What Ctrl+Backspace or Ctrl+Delete takes away: from a place to another, and whether the
    /// word is of another block than the caret's. The two blocks then stay two, as in Firefox,
    /// unless there is no text between them to take.
    fn word_beside(&self, cx: &mut JSContext, forward: bool) -> Option<(Place, Place, bool)> {
        let caret = self.focus_place(cx)?;
        let root = caret.0.editing_host_of()?;
        let pieces = Walk::run(cx, &root, &caret, forward, 1);
        let beside = if forward { pieces.first() } else { pieces.last() };
        let unit = if matches!(beside, Some(Piece::Atom(_))) { Unit::Character } else { Unit::Word };
        let to = moved_in(&pieces, forward, unit)?;
        if caret.0.block_node_of(cx) != to.0.block_node_of(cx) &&
            let Some(edge) = over_the_break(&pieces, forward) &&
            edge != to
        {
            return Some((edge, to, true));
        }
        Some((caret, to, false))
    }

    /// Where the word that [`Self::delete_word`] would delete begins and ends.
    pub(crate) fn word_to_delete(
        &self,
        cx: &mut JSContext,
        document: &Document,
        forward: bool,
    ) -> Option<DomRoot<StaticRange>> {
        let caret = self.focus_place(cx)?;
        let to = self.word_beside(cx, forward).map_or_else(|| caret.clone(), |(_, to, _)| to);
        let (start, end) = if forward { (caret, to) } else { (to, caret) };
        Some(StaticRange::new(cx, document, &start.0, start.1, &end.0, end.1))
    }

    /// `false`: there is none.
    pub(crate) fn delete_word(&self, cx: &mut JSContext, document: &Document, forward: bool) -> bool {
        let Some((from, to, other_block)) = self.word_beside(cx, forward) else {
            return false;
        };
        let caret = self.focus_place(cx);
        let _ = self.Collapse(cx, Some(&from.0), from.1);
        let _ = self.Extend(cx, &to.0, to.1);
        CommandName::Delete.execute(cx, document, self, DOMString::new());
        if other_block && forward && let Some((node, offset)) = caret {
            let _ = self.Collapse(cx, Some(&node), offset);
        }
        true
    }
}

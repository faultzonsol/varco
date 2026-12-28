//! Compile each comma-separated alternative to an inclusive width interval.
//! Nested groups share a parent condition, avoiding a product of the lists.

use std::{cell::Cell, ops::RangeInclusive, rc::Rc};

use cssparser::{ParseError, Parser, Token};

use super::Style;

pub(super) struct Media {
    parent: Option<Rc<Media>>,
    alternatives: Vec<RangeInclusive<f32>>,
    cached: Cell<Option<(f32, bool)>>,
}

impl Media {
    pub fn parse(input: &mut Parser<'_>, parent: Option<Rc<Self>>) -> Result<Rc<Self>, ParseError<()>> {
        // A print or unknown alternative does not invalidate its screen siblings.
        let alternatives = input.parse_comma_separated_ignoring_errors(query);
        if alternatives.is_empty() { return Err(ParseError::unexpected_token()) }
        Ok(Rc::new(Self { parent, alternatives, cached: Cell::new(None) }))
    }

    pub fn matches(&self, width: f32) -> bool {
        if let Some((previous, matched)) = self.cached.get() && previous == width {
            return matched;
        }
        let matched = self.parent.as_ref().is_none_or(|outer| outer.matches(width))
            && self.alternatives.iter().any(|range| range.contains(&width));
        self.cached.set(Some((width, matched)));
        matched
    }
}

pub(super) fn query(input: &mut Parser<'_>) -> Result<RangeInclusive<f32>, ParseError<()>> {
    let mut min: f32 = 0.;
    let mut max = f32::MAX;
    let mut needs_and = false;
    if let Ok(mut medium) = input.try_parse(|p| p.expect_ident_cloned()) {
        if medium.eq_ignore_ascii_case("only") { medium = input.expect_ident_cloned()? }
        if !medium.eq_ignore_ascii_case("screen") && !medium.eq_ignore_ascii_case("all") {
            return Err(ParseError::unexpected_token());
        }
        needs_and = true;
    }
    while !needs_and || !input.is_exhausted() {
        if needs_and { input.expect_ident_matching("and")? }
        needs_and = true;
        input.expect_parenthesis_block()?;
        input.parse_nested_block(|feature| {
            let name = feature.expect_ident_cloned()?;
            feature.expect_colon()?;
            let px = match feature.next()? {
                Token::Number { value: 0., .. } => 0.,
                Token::Dimension { value, unit, .. } if unit.eq_ignore_ascii_case("px") => *value,
                // Both units refer to the initial font, independent of author styles.
                Token::Dimension { value, unit, .. } if unit.eq_ignore_ascii_case("em") || unit.eq_ignore_ascii_case("rem") => {
                    *value * Style::default().font_size
                }
                _ => return Err(ParseError::unexpected_token()),
            };
            if !px.is_finite() || px < 0. { return Err(ParseError::unexpected_token()) }
            match name.to_ascii_lowercase().as_str() {
                "min-width" => min = min.max(px),
                "max-width" => max = max.min(px),
                "width" => { min = min.max(px); max = max.min(px); }
                _ => return Err(ParseError::unexpected_token()),
            }
            Ok(())
        })?;
    }
    Ok(min..=max)
}

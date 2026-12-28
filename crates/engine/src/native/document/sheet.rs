//! Parse complete blocks so ignored at-rules cannot leak nested selectors
//! into the containing stylesheet. Keep accepted rules in source order.

use std::rc::Rc;
use cssparser::{AtRuleParser, CowRcStr, ParseError, Parser, ParserState, QualifiedRuleParser, StyleSheetParser, Token};

use super::{Rule, Selector, declarations, media::Media};

pub(super) fn stylesheet(css: &str, media: &str, rules: &mut Vec<Rule>) {
    let media = if media.trim().is_empty() {
        None
    } else {
        let Ok(group) = Media::parse(&mut Parser::new(media), None) else { return };
        Some(group)
    };
    Sheet { rules, media, depth: 0 }.parse(&mut Parser::new(css));
}

struct Sheet<'a> {
    rules: &'a mut Vec<Rule>,
    media: Option<Rc<Media>>,
    depth: u8,
}

impl Sheet<'_> {
    fn parse(&mut self, input: &mut Parser<'_>) {
        // Each parser callback appends its own rules. A failed parse skips the
        // entire unsupported construct and resumes at its next sibling.
        StyleSheetParser::new(input, self).for_each(drop);
    }
}

impl<'i> AtRuleParser<'i> for Sheet<'_> {
    type Prelude = Rc<Media>;
    type AtRule = ();
    type Error = ();

    fn parse_prelude(&mut self, name: CowRcStr<'i>, input: &mut Parser<'i>) -> Result<Self::Prelude, ParseError<()>> {
        // Reject in the prelude, letting cssparser skip the entire group iteratively.
        if self.depth >= 16 || !name.eq_ignore_ascii_case("media") { return Err(ParseError::unexpected_token()) }
        Media::parse(input, self.media.clone())
    }

    fn parse_block(&mut self, media: Rc<Media>, _: &ParserState, input: &mut Parser<'i>) -> Result<(), ParseError<()>> {
        Sheet { rules: self.rules, media: Some(media), depth: self.depth + 1 }.parse(input);
        Ok(())
    }
}

// Keep original token spelling, including quoted strings. Walk nested blocks
// explicitly so a comment after a function cannot swallow its arguments.
fn source(input: &mut Parser<'_>) -> Result<String, ParseError<()>> {
    let mut text = String::new();
    loop {
        let start = input.position();
        let close = match input.next_including_whitespace_and_comments() {
            Ok(Token::Comment(_)) => continue,
            Ok(Token::Function(_) | Token::ParenthesisBlock) => Some(')'),
            Ok(Token::SquareBracketBlock) => Some(']'),
            Ok(Token::CurlyBracketBlock) => Some('}'),
            Ok(_) => None,
            Err(_) => break,
        };
        text.push_str(input.slice_from(start));
        if let Some(close) = close {
            text.push_str(&input.parse_nested_block(source)?);
            text.push(close);
        }
    }
    Ok(text)
}

impl<'i> QualifiedRuleParser<'i> for Sheet<'_> {
    type Prelude = Vec<Selector>;
    type QualifiedRule = ();
    type Error = ();

    fn parse_prelude(&mut self, input: &mut Parser<'i>) -> Result<Self::Prelude, ParseError<()>> {
        Ok(input.parse_comma_separated_ignoring_errors(|selector| {
            Selector::parse(&source(selector)?).ok_or_else(ParseError::<()>::unexpected_token)
        }))
    }

    fn parse_block(&mut self, selectors: Vec<Selector>, _: &ParserState, input: &mut Parser<'i>) -> Result<(), ParseError<()>> {
        let declarations = Rc::new(declarations(&source(input)?));
        for selector in selectors {
            self.rules.push(Rule { selector, declarations: declarations.clone(), media: self.media.clone() });
        }
        Ok(())
    }
}

//! Rebuild a limited set of author rules from validated names and values.
//! Page rules are scoped to content. No at-rules, URL values or generated content.
use std::fmt::Write as _;
use cssparser::{AtRuleParser, ParseError, Parser, ParserState, QualifiedRuleParser, StyleSheetParser};

const MAX_RULES: usize = 192;
const MAX_OUTPUT: usize = 32 * 1024;

#[derive(Default)]
pub(super) struct Styles {
    pub css: String,
    rules: usize,
}

impl Styles {
    pub fn add(&mut self, css: &str) {
        let mut input = Parser::new(css);
        for (head, declarations) in StyleSheetParser::new(&mut input, &mut Rules).flatten() {
            if declarations.is_empty() { continue }
            for selector in head.split(',').filter_map(selector) {
                if self.rules == MAX_RULES || self.css.len() + selector.len() + declarations.len() + 2 > MAX_OUTPUT {
                    return;
                }
                write!(self.css, "{selector}{{{declarations}}}").unwrap();
                self.rules += 1;
            }
        }
    }
}

struct Rules;

impl<'i> AtRuleParser<'i> for Rules {
    type Prelude = ();
    type AtRule = (&'i str, String);
    type Error = ();
}

fn source<'i>(input: &mut Parser<'i>) -> &'i str {
    let start = input.position();
    while input.next_including_whitespace_and_comments().is_ok() {}
    input.slice_from(start)
}

impl<'i> QualifiedRuleParser<'i> for Rules {
    type Prelude = &'i str;
    type QualifiedRule = (&'i str, String);
    type Error = ();

    fn parse_prelude(&mut self, input: &mut Parser<'i>) -> Result<Self::Prelude, ParseError<()>> {
        Ok(source(input))
    }

    fn parse_block(&mut self, head: Self::Prelude, _: &ParserState, input: &mut Parser<'i>)
        -> Result<Self::QualifiedRule, ParseError<()>> {
        Ok((head, inline(source(input))))
    }
}

pub(super) fn ident(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

fn selector(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() || s.len() > 96 || !s.bytes().all(|b| b.is_ascii_alphanumeric() || b".#-_ >".contains(&b)) {
        return None;
    }
    if matches!(s, "html" | "body" | "html body") { return Some("varco-page".into()) }
    let s = s.strip_prefix("body ").unwrap_or(s);
    if s.split_ascii_whitespace().count() > 6 || s.matches('>').count() > 3 { return None }
    let last = s.rsplit([' ', '>']).next()?;
    // Labels and controls, including the origin of a form, belong to the browser.
    if matches!(last, "varco-page" | "varco-origin" | "varco-form" | "varco-destination" | "form" | "button" | "input" | "label") { return None }
    Some(format!("varco-page {s}"))
}

fn pixels(raw: &str, min: f32, max: f32) -> Option<String> {
    let value = if raw == "0" { 0. } else if let Some(px) = raw.strip_suffix("px") {
        px.parse::<f32>().ok()?
    } else {
        raw.strip_suffix("rem")?.parse::<f32>().ok()? * 16.
    };
    (min..=max).contains(&value).then(|| format!("{value}px"))
}

fn value(name: &str, val: &str) -> Option<String> {
    let pass = match name {
        "color" | "background-color" | "background" => {
            if let Some(hex) = val.strip_prefix('#') {
                matches!(hex.len(), 3 | 6) && hex.bytes().all(|c| c.is_ascii_hexdigit())
            } else if let Some(rgb) = val.strip_prefix("rgb(").and_then(|v| v.strip_suffix(')')) {
                rgb.split(',').count() == 3 && rgb.split(',').all(|v| v.trim().parse::<u8>().is_ok())
            } else {
                matches!(val, "blue" | "green" | "red" | "black" | "white" | "gray" | "grey" | "yellow" | "lime")
            }
        }
        "font-size" => return pixels(val, 12., 56.),
        "font-weight" => matches!(val, "bold" | "normal" | "400" | "500" | "600" | "700" | "800" | "900"),
        "text-align" => matches!(val, "left" | "right" | "center" | "start" | "end"),
        "padding" | "margin" => {
            let edges = val.split_ascii_whitespace().take(5).map(|p| pixels(p, 0., 48.)).collect::<Option<Vec<_>>>()?;
            return (1..=4).contains(&edges.len()).then(|| edges.join(" "));
        }
        "overflow-wrap" => matches!(val, "break-word" | "anywhere"),
        _ => false,
    };
    pass.then(|| val.to_owned())
}

pub(super) fn inline(raw: &str) -> String {
    let mut css = String::new();
    if raw.contains(['{', '}', '<', '>', '\\']) || raw.contains("/*") { return css }
    for property in raw.split(';') {
        let Some((name, v)) = property.split_once(':') else { continue };
        let name = name.trim().to_ascii_lowercase();
        let val = v.trim().to_ascii_lowercase();
        if let Some(v) = value(&name, &val) {
            write!(css, "{name}:{v};").unwrap();
            if css.len() >= 512 { break }
        }
    }
    css
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_reconstructed_rules_can_enter_the_template() {
        let mut styles = Styles::default();
        styles.add(r#"@import "bad.css"; body {background: #fff} #headline, .lead > p {
            color: #aabbcc; padding: 1rem 2px; position: absolute; background: url(x); }
            @media print {p { color:red }} p:has(i) {color:blue}
            h2 {text-align: center; display:none; font-size: 4000px}"#);
        assert_eq!(styles.css, "varco-page{background:#fff;}varco-page #headline{color:#aabbcc;padding:16px 2px;}varco-page .lead > p{color:#aabbcc;padding:16px 2px;}varco-page h2{text-align:center;}");
        assert_eq!(inline("color:red;</style><script>"), "");
        assert_eq!(inline("background:url(x);font-size:NaNpx;color:rgb(1,2,3)"), "color:rgb(1,2,3);");
        assert!(selector("a</style>").is_none());
    }
}

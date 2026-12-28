//! Keep percentages unresolved until the containing block has a definite size.

use super::Color;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Length {
    Auto,
    Px(f32),
    Percent(f32),
    Em(f32),
    Lh(f32),
}

impl Length {
    pub const ZERO: Self = Self::Px(0.0);

    pub fn html_dimension(value: &str) -> Self {
        let value = value.trim();
        if let Some(percent) = value.strip_suffix('%').and_then(number) {
            Self::Percent(percent / 100.)
        } else {
            number(value).map_or(Self::Auto, Self::Px)
        }
    }

    fn parse(value: &str) -> Option<Self> {
        if value == "auto" { return Some(Self::Auto) }
        if value == "0" { return Some(Self::ZERO) }
        let length = if let Some(percent) = value.strip_suffix('%') {
            Self::Percent(number(percent)? / 100.)
        } else if let Some(em) = value.strip_suffix("em") {
            Self::Em(number(em)?)
        } else if let Some(lines) = value.strip_suffix("lh") {
            Self::Lh(number(lines)?)
        } else {
            Self::Px(number(value.strip_suffix("px")?)?)
        };
        Some(length)
    }

    fn computed(self, font: f32, line: f32) -> Self {
        match self {
            Self::Em(n) => Self::Px((font * n).min(65536.)),
            Self::Lh(n) => Self::Px((line * n).min(65536.)),
            _ => self,
        }
    }

    pub fn resolve(self, reference: Option<f32>) -> Option<f32> {
        match self {
            Self::Auto | Self::Em(_) | Self::Lh(_) => None,
            Self::Px(px) => Some(px),
            Self::Percent(factor) => reference.map(|size| (size * factor).min(65536.)),
        }
    }

    pub fn px(self, reference: f32) -> f32 {
        self.resolve(Some(reference)).unwrap_or_default()
    }
}

fn number(value: &str) -> Option<f32> {
    let n: f32 = value.parse().ok()?;
    (0.0..=65536.).contains(&n).then_some(n)
}

fn color(value: &str) -> Option<Color> {
    if let Some(digits) = value.strip_prefix('#') {
        if !digits.is_ascii() { return None }
        let channels = match digits.len() {
            3 => digits.chars().flat_map(|ch| [ch, ch]).collect::<String>(),
            6 => digits.into(),
            _ => return None,
        };
        let byte = |at| u8::from_str_radix(&channels[at..at + 2], 16).ok();
        return Some([byte(4)?, byte(2)?, byte(0)?]);
    }
    if let Some(rgb) = value.strip_prefix("rgb(").and_then(|v| v.strip_suffix(')')) {
        let mut parts = rgb.split(',').map(|s| s.trim().parse::<u8>().ok());
        let (r, g, b) = (parts.next()??, parts.next()??, parts.next()??);
        return parts.next().is_none().then_some([b, g, r]);
    }
    Some(match value {
        "red" => [0, 0, 255],
        "blue" => [255, 0, 0],
        "green" => [0, 128, 0],
        "lime" => [0, 255, 0],
        "yellow" => [0, 255, 255],
        "black" => [0; 3],
        "white" => [255; 3],
        "gray" | "grey" => [128; 3],
        _ => return None,
    })
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Display { Auto, Block, Inline, Flex, None }

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Fit { Fill, Contain, Cover, None, ScaleDown }

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Align { Start, Center, End, Between, Stretch }

fn alignment(value: &str) -> Option<Align> {
    Some(match value {
        "flex-start" | "start" | "left" => Align::Start,
        "center" => Align::Center,
        "flex-end" | "end" | "right" => Align::End,
        "space-between" => Align::Between,
        "stretch" => Align::Stretch,
        _ => return None,
    })
}

#[derive(Clone, Copy)]
pub(crate) struct Style {
    pub color: Color,
    pub background: Option<Color>,
    pub font_size: f32,
    pub bold: bool,
    pub leading: Length,
    pub wrap_words: bool,
    pub line_limit: Option<usize>,
    pub text_align: Align,
    pub display: Display,
    pub padding: [Length; 4],
    pub margin: [Length; 4],
    pub border: f32,
    pub border_color: Option<Color>,
    pub border_box: bool,
    pub width: Length,
    pub height: Length,
    pub min_width: Length,
    pub max_width: Length,
    pub min_height: Length,
    pub max_height: Length,
    pub aspect: Option<f32>,
    pub fit: Fit,
    pub object_position: [Length; 2],
    pub pixelated: bool,
    pub clip_overflow: bool,
    pub column: bool,
    pub grow: f32,
    pub gap: Length,
    pub justify: Align,
    pub align: Align,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            color: [0; 3], background: None, font_size: 16., bold: false, leading: Length::Percent(1.25),
            line_limit: None, wrap_words: false, text_align: Align::Start, display: Display::Block,
            padding: [Length::ZERO; 4], margin: [Length::ZERO; 4], border: 0., border_color: None,
            border_box: false, width: Length::Auto, height: Length::Auto, min_width: Length::ZERO, max_width: Length::Auto,
            min_height: Length::ZERO, max_height: Length::Auto, aspect: None, fit: Fit::Fill, object_position: [Length::Percent(0.5); 2],
            pixelated: false, clip_overflow: false,
            column: false, grow: 0., gap: Length::ZERO,
            justify: Align::Start, align: Align::Stretch,
        }
    }
}

fn edges(slot: &mut [Length; 4], value: &str, allow_auto: bool) {
    let Some(sides) = value.split_ascii_whitespace().map(Length::parse).collect::<Option<Vec<_>>>() else { return };
    if !allow_auto && sides.contains(&Length::Auto) { return }
    *slot = match sides.as_slice() {
        [all] => [*all; 4],
        [y, x] => [*y, *x, *y, *x],
        [top, x, bottom] => [*top, *x, *bottom, *x],
        [top, right, bottom, left] => [*top, *right, *bottom, *left],
        _ => return,
    };
}

fn object_position(value: &str) -> Option<[Length; 2]> {
    let mut parts = value.split_ascii_whitespace();
    let mut x = parts.next()?;
    let mut y = parts.next().unwrap_or("center");
    if parts.next().is_some() { return None }
    if matches!(x, "top" | "bottom") || matches!(y, "left" | "right") {
        std::mem::swap(&mut x, &mut y);
    }
    let position = |value, start, end| match value {
        "center" => Some(Length::Percent(0.5)),
        name if name == start => Some(Length::ZERO),
        name if name == end => Some(Length::Percent(1.)),
        _ => Length::parse(value).filter(|l| *l != Length::Auto),
    };
    Some([position(x, "left", "right")?, position(y, "top", "bottom")?])
}

impl Style {
    pub fn inherited(parent: Self, tag: &str) -> Self {
        let mut style = Self {
            color: parent.color, font_size: parent.font_size, leading: parent.leading, bold: parent.bold,
            text_align: parent.text_align, wrap_words: parent.wrap_words, pixelated: parent.pixelated, ..Self::default()
        };
        match tag {
            "a" | "b" | "strong" | "i" | "em" | "small" | "span" | "code" | "label" | "u" | "mark" => {
                style.display = Display::Auto;
                style.bold |= matches!(tag, "b" | "strong");
            }
            "img" => style.display = Display::Inline,
            "input" | "button" => {
                style.border = 1.;
                style.border_color = Some([190, 182, 170]);
                style.padding = [Length::Px(6.), Length::Px(10.), Length::Px(6.), Length::Px(10.)];
                style.background = Some(if tag == "input" { [255; 3] } else { [247, 241, 238] });
                style.color = [64, 47, 31];
                style.border_box = true;
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                style.bold = true;
                style.font_size *= match tag { "h1" => 2., "h2" => 1.5, "h3" => 1.17, _ => 1. };
                style.font_size = style.font_size.min(128.);
            }
            _ => {}
        }
        style
    }

    // Resolve font units only after the cascade, independently of property order.
    pub fn compute_units(&mut self, parent: Self) {
        self.leading = self.leading.computed(self.font_size, parent.line_height());
        let font = self.font_size;
        let line = self.line_height();
        for length in [&mut self.width, &mut self.height, &mut self.min_width, &mut self.min_height,
            &mut self.max_width, &mut self.max_height, &mut self.gap]
            .into_iter().chain(&mut self.padding).chain(&mut self.margin).chain(&mut self.object_position)
        {
            *length = length.computed(font, line);
        }
    }

    pub fn line_height(self) -> f32 {
        self.leading.px(self.font_size).max(1.)
    }

    pub fn apply(&mut self, name: &str, value: &str, parent: Self) {
        let length = || Length::parse(value);
        match name {
            "background" | "background-color" if value == "transparent" => self.background = None,
            "background" | "background-color" => self.background = color(value).or(self.background),
            "color" => self.color = color(value).unwrap_or(self.color),
            "font" => {
                let mut bold = false;
                for token in value.split_ascii_whitespace() {
                    let (size, line) = token.split_once('/').unwrap_or((token, "normal"));
                    if Length::parse(size).is_some() {
                        self.bold = bold;
                        self.apply("font-size", size, parent);
                        self.apply("line-height", line, parent);
                        break;
                    }
                    bold |= token == "bold" || number(token).is_some_and(|weight| weight >= 600.);
                }
            }
            "font-size" => {
                if let Some(size) = length().and_then(|size| size.computed(parent.font_size, parent.line_height()).resolve(Some(parent.font_size))).filter(|n| (1.0..=128.).contains(n)) {
                    self.font_size = size;
                }
            }
            "font-weight" => match value {
                "bold" | "bolder" => self.bold = true,
                "normal" | "lighter" => self.bold = false,
                _ => if let Some(n) = number(value) { self.bold = n >= 600. }
            },
            "line-height" => {
                if value == "normal" { self.leading = Length::Percent(1.25) }
                else if let Some(n) = number(value) { self.leading = Length::Percent(n) }
                else if let Some(l) = length().filter(|l| *l != Length::Auto) { self.leading = l }
            }
            "-webkit-line-clamp" | "line-clamp" => {
                if value == "none" { self.line_limit = None }
                else if let Ok(n) = value.parse::<usize>() && n > 0 { self.line_limit = Some(n) }
            }
            "overflow-wrap" | "word-wrap" | "word-break" => self.wrap_words = matches!(value, "break-word" | "anywhere" | "break-all"),
            "text-align" => self.text_align = alignment(value).unwrap_or(self.text_align),
            "display" => self.display = match value {
                "block" | "inline-block" => Display::Block,
                "inline" => Display::Inline,
                "none" => Display::None,
                "flex" | "inline-flex" => Display::Flex,
                _ => self.display,
            },
            "padding" => edges(&mut self.padding, value, false),
            "margin" => edges(&mut self.margin, value, true),
            "border" if matches!(value, "none" | "0") => self.border = 0.,
            "border" | "border-width" => {
                for part in value.split_ascii_whitespace() {
                    if let Some(Length::Px(n)) = Length::parse(part) { self.border = n }
                    if let Some(c) = color(part) { self.border_color = Some(c) }
                    if matches!(part, "none" | "hidden") { self.border = 0. }
                }
            }
            "border-color" => self.border_color = color(value).or(self.border_color),
            "box-sizing" if matches!(value, "border-box" | "content-box") => self.border_box = value == "border-box",
            "width" => self.width = length().unwrap_or(self.width),
            "height" => self.height = length().unwrap_or(self.height),
            "min-width" => self.min_width = length().unwrap_or(self.min_width),
            "max-width" => self.max_width = length().unwrap_or(self.max_width),
            "min-height" => self.min_height = length().unwrap_or(self.min_height),
            "max-height" => self.max_height = length().unwrap_or(self.max_height),
            "object-fit" => self.fit = match value {
                "contain" => Fit::Contain,
                "cover" => Fit::Cover,
                "none" => Fit::None,
                "scale-down" => Fit::ScaleDown,
                "fill" => Fit::Fill,
                _ => self.fit,
            },
            "object-position" => self.object_position = object_position(value).unwrap_or(self.object_position),
            "image-rendering" => self.pixelated = matches!(value, "pixelated" | "crisp-edges"),
            "overflow" => self.clip_overflow = matches!(value, "hidden" | "clip"),
            "aspect-ratio" if value == "auto" => self.aspect = None,
            "aspect-ratio" => {
                let ratio = if let Some((w, h)) = value.split_once('/') {
                    number(w.trim()).zip(number(h.trim())).map(|(w,h)| w/h)
                } else { number(value) };
                if let Some(n) = ratio.filter(|n| n.is_finite() && *n > 0.) { self.aspect = Some(n) }
            }
            "flex-direction" => self.column = value == "column",
            "flex" | "flex-grow" => {
                if let Some(grow) = value.split_ascii_whitespace().next().and_then(number) { self.grow = grow }
            }
            "justify-content" => self.justify = alignment(value).unwrap_or(self.justify),
            "align-items" => self.align = alignment(value).unwrap_or(self.align),
            "gap" => self.gap = length().unwrap_or(self.gap),
            _ => {
                let Some((group, side)) = name.split_once('-') else { return };
                let Some(index) = ["top", "right", "bottom", "left"].iter().position(|&s| s == side) else { return };
                let Some(l) = length() else { return };
                match group {
                    "margin" => self.margin[index] = l,
                    "padding" if l != Length::Auto => self.padding[index] = l,
                    _ => {}
                }
            }
        }
    }
}

/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: how the value of a counter is written, in the styles
//! that CSS defines, in `symbols()` and in the page's own `@counter-style`:
//! <https://drafts.csswg.org/css-counter-styles-3/>.

use style::Atom;
use style::counter_style::{
    CounterBound, CounterStyle, CounterStyleRule, Symbol, Symbols, SymbolsType, System,
};
use stylo_atoms::atom;

use crate::context::LayoutContext;

/// The value of a counter, written in a counter style.
pub(crate) struct Representation {
    prefix: String,
    text: String,
    suffix: String,
}

impl Representation {
    /// What `counter()` gives.
    pub(crate) fn text(self) -> String {
        self.text
    }

    /// <https://drafts.csswg.org/css-lists-3/#marker-string>
    pub(crate) fn marker(self) -> String {
        self.prefix + &self.text + &self.suffix
    }
}

/// <https://drafts.csswg.org/css-counter-styles-3/#generate-a-counter>
pub(crate) fn represent(
    context: &LayoutContext,
    style: &CounterStyle,
    value: i32,
) -> Representation {
    match style {
        CounterStyle::None => with_suffix(String::new(), ""),
        CounterStyle::String(string) => with_suffix(string.to_string(), ""),
        CounterStyle::Name(name) => named(context, &name.0, value, 0),
        CounterStyle::Symbols { ty, symbols } => {
            let symbols = to_strings(symbols);
            let text = match ty {
                SymbolsType::Cyclic => cyclic(&symbols, value),
                SymbolsType::Numeric => signed(value, |value| numeric(&symbols, value)),
                SymbolsType::Alphabetic => alphabetic(&symbols, value),
                SymbolsType::Symbolic => symbolic(&symbols, value),
                SymbolsType::Fixed => fixed(&symbols, 1, value),
            };
            with_suffix(text.unwrap_or_else(|| value.to_string()), " ")
        },
    }
}

fn with_suffix(text: String, suffix: &str) -> Representation {
    Representation {
        prefix: String::new(),
        text,
        suffix: suffix.to_owned(),
    }
}

/// Styles that fall back on each other or extend each other, at most.
const MAX_DEPTH: usize = 8;

fn named(context: &LayoutContext, name: &Atom, value: i32, depth: usize) -> Representation {
    let decimal = || with_suffix(value.to_string(), ". ");
    if depth > MAX_DEPTH {
        return decimal();
    }
    let guards = &context.style_context.guards;
    let rule = context
        .style_context
        .stylist
        .iter_extra_data_origins()
        .filter_map(|(data, origin)| Some((data.counter_styles.get(name)?, origin)))
        .last();
    match rule {
        Some((rule, origin)) => of_rule(
            context,
            rule.read_with(guards.for_origin(origin)),
            value,
            depth,
        ),
        None => predefined(name, value).unwrap_or_else(decimal),
    }
}

/// A `@counter-style` of the page.
fn of_rule(
    context: &LayoutContext,
    rule: &CounterStyleRule,
    value: i32,
    depth: usize,
) -> Representation {
    let descriptors = rule.descriptors();
    let symbols = descriptors.symbols.as_ref().map(to_strings);
    let symbols = symbols.as_deref().unwrap_or_default();
    let system = rule.resolved_system();
    let extended =
        |value| matches!(system, System::Extends(_)).then(|| named_by(context, system, value, depth));

    let (minimum, maximum) = match system {
        System::Alphabetic | System::Symbolic => (1, i32::MAX),
        System::Additive => (0, i32::MAX),
        _ => (i32::MIN, i32::MAX),
    };
    let bound = |bound: &CounterBound, infinite: i32| match bound {
        CounterBound::Integer(integer) => integer.resolve().unwrap_or(infinite),
        CounterBound::Infinite => infinite,
    };
    let in_range = match descriptors.range.as_ref() {
        Some(ranges) if !ranges.0.is_empty() => ranges.0.iter().any(|range| {
            (bound(&range.start, i32::MIN)..=bound(&range.end, i32::MAX)).contains(&value)
        }),
        _ => (minimum..=maximum).contains(&value),
    };

    // > Only the symbolic, alphabetic, numeric, additive and extends systems
    // > use the negative sign.
    let uses_sign = !matches!(system, System::Cyclic | System::Fixed { .. });
    let is_negative = value < 0 && uses_sign;
    let absolute = if uses_sign {
        value.saturating_abs()
    } else {
        value
    };
    let text = in_range
        .then(|| match system {
            System::Cyclic => cyclic(symbols, absolute),
            System::Numeric => numeric(symbols, absolute),
            System::Alphabetic => alphabetic(symbols, absolute),
            System::Symbolic => symbolic(symbols, absolute),
            System::Additive => {
                let tuples = descriptors.additive_symbols.as_ref()?;
                additive(
                    tuples.0.iter().map(|tuple| {
                        (
                            tuple.weight.resolve().unwrap_or(0),
                            to_string(&tuple.symbol),
                        )
                    }),
                    absolute,
                )
            },
            System::Fixed { first_symbol_value } => fixed(
                symbols,
                first_symbol_value
                    .as_ref()
                    .and_then(|first| first.resolve())
                    .unwrap_or(1),
                absolute,
            ),
            System::Extends(_) => extended(absolute).map(Representation::text),
        })
        .flatten();

    let affixes = extended(1);
    let affix = |own: Option<&Symbol>, extended: Option<&String>, initial: &str| {
        own.map(to_string)
            .or_else(|| extended.cloned())
            .unwrap_or_else(|| initial.to_owned())
    };
    let prefix = affix(
        descriptors.prefix.as_ref(),
        affixes.as_ref().map(|extended| &extended.prefix),
        "",
    );
    let suffix = affix(
        descriptors.suffix.as_ref(),
        affixes.as_ref().map(|extended| &extended.suffix),
        ". ",
    );

    let text = match text {
        Some(mut text) => {
            let negative = descriptors.negative.as_ref();
            let before = negative.map_or_else(|| "-".to_owned(), |negative| to_string(&negative.0));
            let after = negative
                .and_then(|negative| negative.1.as_ref())
                .map(to_string)
                .unwrap_or_default();
            if let Some(pad) = descriptors.pad.as_ref() {
                let mut length = text.chars().count();
                if is_negative {
                    length += before.chars().count() + after.chars().count();
                }
                let missing = (pad.0.resolve().unwrap_or(0).clamp(0, 100) as usize)
                    .saturating_sub(length);
                text = to_string(&pad.1).repeat(missing) + &text;
            }
            if is_negative {
                before + &text + &after
            } else {
                text
            }
        },
        None => {
            let decimal = atom!("decimal");
            let fallback = descriptors
                .fallback
                .as_ref()
                .map_or(&decimal, |fallback| &fallback.0.0);
            named(context, fallback, value, depth + 1).text
        },
    };
    Representation {
        prefix,
        text,
        suffix,
    }
}

fn named_by(context: &LayoutContext, system: &System, value: i32, depth: usize) -> Representation {
    match system {
        System::Extends(name) => named(context, &name.0, value, depth + 1),
        _ => with_suffix(value.to_string(), ". "),
    }
}

fn to_string(symbol: &Symbol) -> String {
    match symbol {
        Symbol::String(string) => string.to_string(),
        Symbol::Ident(ident) => ident.0.to_string(),
    }
}

fn to_strings(symbols: &Symbols) -> Vec<String> {
    symbols.0.iter().map(to_string).collect()
}

/// No symbol is written more times than this for one value.
const MAX_LENGTH: usize = 60;

fn signed(value: i32, absolute: impl Fn(i32) -> Option<String>) -> Option<String> {
    let text = absolute(value.saturating_abs())?;
    Some(if value < 0 { format!("-{text}") } else { text })
}

fn cyclic<S: AsRef<str>>(symbols: &[S], value: i32) -> Option<String> {
    let index = (i64::from(value) - 1).rem_euclid(symbols.len().max(1) as i64);
    Some(symbols.get(index as usize)?.as_ref().to_owned())
}

fn fixed<S: AsRef<str>>(symbols: &[S], first: i32, value: i32) -> Option<String> {
    let index = usize::try_from(i64::from(value) - i64::from(first)).ok()?;
    Some(symbols.get(index)?.as_ref().to_owned())
}

fn symbolic<S: AsRef<str>>(symbols: &[S], value: i32) -> Option<String> {
    let index = usize::try_from(value).ok()?.checked_sub(1)?;
    let times = index.checked_div(symbols.len())? + 1;
    (times <= MAX_LENGTH).then(|| symbols[index % symbols.len()].as_ref().repeat(times))
}

fn alphabetic<S: AsRef<str>>(symbols: &[S], value: i32) -> Option<String> {
    let mut left = usize::try_from(value).ok().filter(|value| *value > 0)?;
    if symbols.len() < 2 {
        return None;
    }
    let mut written = Vec::new();
    while left > 0 {
        left -= 1;
        written.push(symbols[left % symbols.len()].as_ref());
        left /= symbols.len();
    }
    written.reverse();
    Some(written.concat())
}

fn numeric<S: AsRef<str>>(symbols: &[S], value: i32) -> Option<String> {
    let mut left = usize::try_from(value).ok()?;
    if symbols.len() < 2 {
        return None;
    }
    let mut written = Vec::new();
    loop {
        written.push(symbols[left % symbols.len()].as_ref());
        left /= symbols.len();
        if left == 0 {
            break;
        }
    }
    written.reverse();
    Some(written.concat())
}

/// The tuples go from the largest weight to the smallest.
fn additive<S: AsRef<str>>(
    tuples: impl Iterator<Item = (i32, S)>,
    value: i32,
) -> Option<String> {
    let mut left = value;
    let mut written = String::new();
    for (weight, symbol) in tuples {
        if weight == 0 {
            if value == 0 {
                return Some(symbol.as_ref().to_owned());
            }
            continue;
        }
        let times = (left / weight) as usize;
        if times > MAX_LENGTH {
            return None;
        }
        written.push_str(&symbol.as_ref().repeat(times));
        left %= weight;
    }
    (left == 0 && value > 0).then_some(written)
}

/// The counter styles that CSS defines. Those that go only so far give `None`
/// past there, and the value is written in decimal.
/// <https://drafts.csswg.org/css-counter-styles-3/#predefined-counters>
fn predefined(name: &Atom, value: i32) -> Option<Representation> {
    let bullet = match *name {
        atom!("disc") => "\u{2022}",
        atom!("circle") => "\u{25E6}",
        atom!("square") => "\u{25AA}",
        atom!("disclosure-open") => "\u{25BE}",
        // TODO: U+25C2 when the text goes from right to left.
        atom!("disclosure-closed") => "\u{25B8}",
        _ => "",
    };
    if !bullet.is_empty() {
        return Some(with_suffix(bullet.to_owned(), " "));
    }

    let digits_from = |zero: char| {
        let symbols: Vec<String> = (0..10)
            .filter_map(|digit| char::from_u32(zero as u32 + digit))
            .map(String::from)
            .collect();
        signed(value, |value| numeric(&symbols, value))
    };
    let characters = |symbols: &str| symbols.chars().map(String::from).collect::<Vec<_>>();
    let letters = |symbols: &str| alphabetic(&characters(symbols), value);
    let cjk_decimal =
        || signed(value, |value| numeric(&characters("〇一二三四五六七八九"), value));
    let enumerated = |symbols: &str| fixed(&characters(symbols), 1, value).or_else(cjk_decimal);
    let additive_up_to = |maximum: i32, tuples: &[(i32, &str)]| {
        (value <= maximum).then(|| additive(tuples.iter().copied(), value))?
    };

    let (text, suffix) = match *name {
        atom!("decimal-leading-zero") => (
            // The sign counts too for the two characters.
            Some(format!("{value:02}")),
            ". ",
        ),
        atom!("arabic-indic") => (digits_from('\u{660}'), ". "),
        atom!("bengali") => (digits_from('\u{9E6}'), ". "),
        atom!("cambodian") | atom!("khmer") => (digits_from('\u{17E0}'), ". "),
        atom!("devanagari") => (digits_from('\u{966}'), ". "),
        atom!("gujarati") => (digits_from('\u{AE6}'), ". "),
        atom!("gurmukhi") => (digits_from('\u{A66}'), ". "),
        atom!("kannada") => (digits_from('\u{CE6}'), ". "),
        atom!("lao") => (digits_from('\u{ED0}'), ". "),
        atom!("malayalam") => (digits_from('\u{D66}'), ". "),
        atom!("mongolian") => (digits_from('\u{1810}'), ". "),
        atom!("myanmar") => (digits_from('\u{1040}'), ". "),
        atom!("oriya") => (digits_from('\u{B66}'), ". "),
        atom!("persian") => (digits_from('\u{6F0}'), ". "),
        atom!("tamil") => (digits_from('\u{BE6}'), ". "),
        atom!("telugu") => (digits_from('\u{C66}'), ". "),
        atom!("thai") => (digits_from('\u{E50}'), ". "),
        atom!("tibetan") => (digits_from('\u{F20}'), ". "),
        atom!("cjk-decimal") => (cjk_decimal(), "、"),

        atom!("lower-alpha") | atom!("lower-latin") => {
            (letters("abcdefghijklmnopqrstuvwxyz"), ". ")
        },
        atom!("upper-alpha") | atom!("upper-latin") => {
            (letters("ABCDEFGHIJKLMNOPQRSTUVWXYZ"), ". ")
        },
        atom!("lower-greek") => (letters("αβγδεζηθικλμνξοπρστυφχψω"), ". "),
        atom!("hiragana") => (
            letters("あいうえおかきくけこさしすせそたちつてとなにぬねのはひふへほまみむめもやゆよらりるれろわゐゑをん"),
            "、",
        ),
        atom!("hiragana-iroha") => (
            letters("いろはにほへとちりぬるをわかよたれそつねならむうゐのおくやまけふこえてあさきゆめみしゑひもせす"),
            "、",
        ),
        atom!("katakana") => (
            letters("アイウエオカキクケコサシスセソタチツテトナニヌネノハヒフヘホマミムメモヤユヨラリルレロワヰヱヲン"),
            "、",
        ),
        atom!("katakana-iroha") => (
            letters("イロハニホヘトチリヌルヲワカヨタレソツネナラムウヰノオクヤマケフコエテアサキユメミシヱヒモセス"),
            "、",
        ),
        atom!("cjk-earthly-branch") => (enumerated("子丑寅卯辰巳午未申酉戌亥"), "、"),
        atom!("cjk-heavenly-stem") => (enumerated("甲乙丙丁戊己庚辛壬癸"), "、"),

        atom!("lower-roman") => (additive_up_to(3999, &LOWER_ROMAN), ". "),
        atom!("upper-roman") => (additive_up_to(3999, &UPPER_ROMAN), ". "),
        atom!("armenian") | atom!("upper-armenian") => (armenian('\u{531}', value), ". "),
        atom!("lower-armenian") => (armenian('\u{561}', value), ". "),
        atom!("georgian") => (additive_up_to(19999, &GEORGIAN), ". "),
        atom!("hebrew") => (additive_up_to(999, &HEBREW), ". "),

        atom!("simp-chinese-informal") | atom!("cjk-ideographic") => (
            chinese("零一二三四五六七八九", "十百千", true, value).or_else(cjk_decimal),
            "、",
        ),
        atom!("trad-chinese-informal") => (
            chinese("零一二三四五六七八九", "十百千", true, value).or_else(cjk_decimal),
            "、",
        ),
        atom!("simp-chinese-formal") => (
            chinese("零壹贰叁肆伍陆柒捌玖", "拾佰仟", false, value).or_else(cjk_decimal),
            "、",
        ),
        atom!("trad-chinese-formal") => (
            chinese("零壹貳參肆伍陸柒捌玖", "拾佰仟", false, value).or_else(cjk_decimal),
            "、",
        ),
        atom!("japanese-informal") => (
            japanese_or_korean("〇一二三四五六七八九", "十百千", true, value)
                .or_else(cjk_decimal),
            "、",
        ),
        atom!("japanese-formal") => (
            japanese_or_korean("零壱弐参四伍六七八九", "拾百阡", false, value)
                .or_else(cjk_decimal),
            "、",
        ),
        atom!("korean-hangul-formal") => (
            japanese_or_korean("영일이삼사오육칠팔구", "십백천", false, value)
                .or_else(cjk_decimal),
            ", ",
        ),
        atom!("korean-hanja-informal") => (
            japanese_or_korean("零一二三四五六七八九", "十百千", true, value)
                .or_else(cjk_decimal),
            ", ",
        ),
        atom!("korean-hanja-formal") => (
            japanese_or_korean("零壹貳參四五六七八九", "拾百仟", false, value)
                .or_else(cjk_decimal),
            ", ",
        ),
        // `ethiopic-numeric` is missing: decimal, as for a name nobody defined.
        _ => return None,
    };
    Some(with_suffix(
        text.unwrap_or_else(|| value.to_string()),
        suffix,
    ))
}

const LOWER_ROMAN: [(i32, &str); 13] = [
    (1000, "m"),
    (900, "cm"),
    (500, "d"),
    (400, "cd"),
    (100, "c"),
    (90, "xc"),
    (50, "l"),
    (40, "xl"),
    (10, "x"),
    (9, "ix"),
    (5, "v"),
    (4, "iv"),
    (1, "i"),
];

const UPPER_ROMAN: [(i32, &str); 13] = [
    (1000, "M"),
    (900, "CM"),
    (500, "D"),
    (400, "CD"),
    (100, "C"),
    (90, "XC"),
    (50, "L"),
    (40, "XL"),
    (10, "X"),
    (9, "IX"),
    (5, "V"),
    (4, "IV"),
    (1, "I"),
];

const GEORGIAN: [(i32, &str); 37] = [
    (10000, "ჵ"),
    (9000, "ჰ"),
    (8000, "ჯ"),
    (7000, "ჴ"),
    (6000, "ხ"),
    (5000, "ჭ"),
    (4000, "წ"),
    (3000, "ძ"),
    (2000, "ც"),
    (1000, "ჩ"),
    (900, "შ"),
    (800, "ყ"),
    (700, "ღ"),
    (600, "ქ"),
    (500, "ფ"),
    (400, "ჳ"),
    (300, "ტ"),
    (200, "ს"),
    (100, "რ"),
    (90, "ჟ"),
    (80, "პ"),
    (70, "ო"),
    (60, "ჲ"),
    (50, "ნ"),
    (40, "მ"),
    (30, "ლ"),
    (20, "კ"),
    (10, "ი"),
    (9, "თ"),
    (8, "ჱ"),
    (7, "ზ"),
    (6, "ვ"),
    (5, "ე"),
    (4, "დ"),
    (3, "გ"),
    (2, "ბ"),
    (1, "ა"),
];

const HEBREW: [(i32, &str); 27] = [
    (400, "ת"),
    (300, "ש"),
    (200, "ר"),
    (100, "ק"),
    (90, "צ"),
    (80, "פ"),
    (70, "ע"),
    (60, "ס"),
    (50, "נ"),
    (40, "מ"),
    (30, "ל"),
    (20, "כ"),
    // 15 to 19: 15 and 16 are not written as 10 and 5 or 6.
    (19, "יט"),
    (18, "יח"),
    (17, "יז"),
    (16, "טז"),
    (15, "טו"),
    (10, "י"),
    (9, "ט"),
    (8, "ח"),
    (7, "ז"),
    (6, "ו"),
    (5, "ה"),
    (4, "ד"),
    (3, "ג"),
    (2, "ב"),
    (1, "א"),
];

/// The letters are in order: nine for the units, nine for the tens and so on.
fn armenian(first: char, value: i32) -> Option<String> {
    let digits = four_digits(value).filter(|_| value > 0)?;
    Some(
        digits
            .iter()
            .enumerate()
            .filter(|(_, digit)| **digit > 0)
            .filter_map(|(index, digit)| {
                char::from_u32(first as u32 + (3 - index as u32) * 9 + digit - 1)
            })
            .collect(),
    )
}

/// Thousands, hundreds, tens and units.
fn four_digits(value: i32) -> Option<[u32; 4]> {
    let value = u32::try_from(value).ok().filter(|value| *value < 10_000)?;
    Some([value / 1000, value / 100 % 10, value / 10 % 10, value % 10])
}

/// <https://drafts.csswg.org/css-counter-styles-3/#limited-chinese>
fn chinese(digits: &str, markers: &str, informal: bool, value: i32) -> Option<String> {
    let of_value = four_digits(value)?;
    let digits: Vec<char> = digits.chars().collect();
    let markers: Vec<char> = markers.chars().collect();
    if value == 0 {
        return Some(digits[0].to_string());
    }
    let mut written = String::new();
    let mut zeros = false;
    for (index, digit) in of_value.into_iter().enumerate() {
        if digit == 0 {
            zeros = !written.is_empty();
            continue;
        }
        if std::mem::take(&mut zeros) {
            written.push(digits[0]);
        }
        if !(informal && index == 2 && (10..20).contains(&value)) {
            written.push(digits[digit as usize]);
        }
        if index < 3 {
            written.push(markers[2 - index]);
        }
    }
    Some(written)
}

/// <https://drafts.csswg.org/css-counter-styles-3/#complex-cjk>
fn japanese_or_korean(digits: &str, markers: &str, informal: bool, value: i32) -> Option<String> {
    let of_value = four_digits(value)?;
    let digits: Vec<char> = digits.chars().collect();
    let markers: Vec<char> = markers.chars().collect();
    if value == 0 {
        return Some(digits[0].to_string());
    }
    let mut written = String::new();
    for (index, digit) in of_value.into_iter().enumerate() {
        if digit == 0 {
            continue;
        }
        if !(informal && digit == 1 && index < 3) {
            written.push(digits[digit as usize]);
        }
        if index < 3 {
            written.push(markers[2 - index]);
        }
    }
    Some(written)
}

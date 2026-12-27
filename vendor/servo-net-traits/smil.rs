/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: the drawings that move by themselves, with `<animate>`, `<set>`,
//! `<animateTransform>` and `<animateMotion>`. resvg draws an SVG as it is written: here is how it
//! would be written at a given time.
//! <https://svgwg.org/specs/animations/>

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

use kurbo::{BezPath, ParamCurve, ParamCurveArclen, ParamCurveDeriv, PathSeg, Point};
use resvg::usvg::roxmltree::{Document, Node, NodeId, ParsingOptions};
use svgtypes::PathSegment;

const XLINK: &str = "http://www.w3.org/1999/xlink";

/// Two moments nearer than this are one.
const MOMENT: f64 = 1e-6;

/// The longest that a drawing is followed at once, in beginnings and ends.
const MOST_STEPS: usize = 100_000;

/// An SVG with something that moves in it.
#[derive(Clone, Debug)]
pub struct MovingDrawing {
    source: String,
    animations: Vec<Animation>,
    targets: Vec<Target>,
    /// How far the beginnings and the ends are known.
    known_until: f64,
}

/// An element that something moves.
#[derive(Clone, Debug)]
struct Target {
    /// Where a new attribute can be written.
    after_name: usize,
    /// Its attributes, and where each is with its name and quotes.
    attributes: HashMap<String, (String, Range<usize>)>,
    /// What it takes from the elements around it.
    inherited: HashMap<String, String>,
}

#[derive(Clone, Debug)]
struct Animation {
    target: usize,
    id: String,
    what: What,
    timing: Timing,
    /// The times at which it is to begin and to end, as far as they are known.
    begins: Vec<f64>,
    ends: Vec<f64>,
    interval: Option<Interval>,
    /// Its place among those of the drawing, those that do nothing too.
    order: usize,
}

#[derive(Clone, Copy, Debug)]
struct Interval {
    begin: f64,
    end: f64,
    /// Its end was told to those that wait for it.
    is_told: bool,
}

#[derive(Clone, Debug)]
struct Timing {
    /// Those that wait for another one.
    begin_after: Vec<After>,
    end_after: Vec<After>,
    first_begins: Vec<f64>,
    first_ends: Vec<f64>,
    /// It has no other ends than those that it says.
    has_end: bool,
    duration: f64,
    /// How long it goes on, with all the times it is repeated.
    active: f64,
    freezes: bool,
    restart: Restart,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Restart {
    Always,
    WhenNotActive,
    Never,
}

/// So long after another one begins, or ends.
#[derive(Clone, Debug)]
struct After {
    id: String,
    end: bool,
    offset: f64,
}

#[derive(Clone, Debug)]
enum What {
    Attribute {
        name: String,
        values: Values,
    },
    Transform {
        kind: &'static str,
        values: Values,
    },
    Motion {
        path: Vec<(PathSeg, f64)>,
        length: f64,
        /// How far along it is at each of its times. None: as far as the time.
        points: Vec<f64>,
        steps: Steps,
        turns: Turns,
        adds: bool,
        accumulates: bool,
    },
}

#[derive(Clone, Copy, Debug)]
enum Turns {
    To(f64),
    Along(f64),
}

#[derive(Clone, Debug)]
struct Values {
    /// With only `to`, it starts from what is there.
    from_base: bool,
    list: Vec<Value>,
    steps: Steps,
    adds: bool,
    accumulates: bool,
}

#[derive(Clone, Debug)]
struct Steps {
    mode: Mode,
    /// The time of each value, from 0 to 1. None: they are all as long.
    times: Vec<f64>,
    splines: Vec<[f64; 4]>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    Discrete,
    Linear,
    Paced,
}

/// A value, as the numbers in it and what is between them.
#[derive(Clone, Debug, PartialEq)]
struct Value {
    /// One more than the numbers.
    between: Vec<String>,
    numbers: Vec<f64>,
    is_color: bool,
}

/// Where an animation is in its values.
#[derive(Clone, Copy, Debug)]
struct Progress {
    at: f64,
    repeated: f64,
}

impl MovingDrawing {
    /// None when nothing moves in it.
    pub fn new(source: &str) -> Option<Self> {
        if !source.contains("<animate") && !source.contains("<set") && !source.contains(":animate")
        {
            return None;
        }
        let options = ParsingOptions {
            allow_dtd: true,
            ..ParsingOptions::default()
        };
        let document = Document::parse_with_options(source, options).ok()?;
        let mut drawing = Self {
            source: source.to_owned(),
            animations: Vec::new(),
            targets: Vec::new(),
            known_until: f64::NEG_INFINITY,
        };
        let ids: HashMap<&str, Node<'_, '_>> = document
            .descendants()
            .filter_map(|node| Some((node.attribute("id")?, node)))
            .collect();
        let mut targets: HashMap<NodeId, usize> = HashMap::new();
        let mut order = 0;
        for node in document.descendants().filter(Node::is_element) {
            let kind = node.tag_name().name();
            if !matches!(
                kind,
                "animate" | "set" | "animateTransform" | "animateMotion"
            ) {
                continue;
            }
            order += 1;
            let target = match reference(node) {
                Some(id) => ids.get(id).copied(),
                None => node.parent_element(),
            };
            let Some(target) = target else {
                continue;
            };
            let next = drawing.targets.len();
            let index = *targets.entry(target.id()).or_insert(next);
            if index == next {
                drawing.targets.push(Target::new(target, source));
            }
            if let Some(animation) = Animation::new(node, kind, index, &ids) {
                drawing.animations.push(Animation {
                    order: order - 1,
                    ..animation
                });
            }
        }
        if drawing.animations.is_empty() {
            return None;
        }
        drawing.start_again();
        Some(drawing)
    }

    fn start_again(&mut self) {
        self.known_until = f64::NEG_INFINITY;
        for animation in &mut self.animations {
            animation.begins = animation.timing.first_begins.clone();
            animation.ends = animation.timing.first_ends.clone();
            animation.interval = None;
        }
    }

    /// Follows the beginnings and the ends up to this time.
    fn follow(&mut self, time: f64) {
        if time < self.known_until {
            self.start_again();
        }
        for _ in 0..MOST_STEPS {
            // The next thing that happens. An end goes before what begins with it.
            let mut next: Option<(f64, bool, usize)> = None;
            for (index, animation) in self.animations.iter().enumerate() {
                for (moment, is_begin) in [
                    (animation.next_end(), false),
                    (animation.next_begin(), true),
                ] {
                    let Some(moment) = moment.filter(|moment| *moment <= time + MOMENT) else {
                        continue;
                    };
                    if next.is_none_or(|(first, first_is_begin, _)| {
                        moment < first - MOMENT ||
                            (moment < first + MOMENT && first_is_begin && !is_begin)
                    }) {
                        next = Some((moment, is_begin, index));
                    }
                }
            }
            let Some((moment, is_begin, index)) = next else {
                break;
            };
            if is_begin {
                self.begin(index, moment);
            } else {
                self.animations[index].interval.as_mut().unwrap().is_told = true;
                self.tell(index, true, moment, |offset| offset >= 0.);
            }
        }
        self.known_until = time;
    }

    fn begin(&mut self, index: usize, moment: f64) {
        // One that is still going ends here.
        if let Some(interval) = &mut self.animations[index].interval &&
            !interval.is_told
        {
            interval.is_told = true;
            interval.end = interval.end.min(moment);
            self.tell(index, true, moment, |offset| offset >= 0.);
        }
        let animation = &mut self.animations[index];
        animation.begins.retain(|begin| *begin > moment + MOMENT);
        let end = animation.end_of(moment);
        animation.interval = end.map(|end| Interval {
            begin: moment,
            end,
            is_told: false,
        });
        if let Some(end) = end {
            self.tell(index, false, moment, |_| true);
            if end.is_finite() {
                self.tell(index, true, end, |offset| offset < 0.);
            }
        }
    }

    /// Those that wait for this one know when they begin and end.
    fn tell(&mut self, index: usize, end: bool, moment: f64, is_for: impl Fn(f64) -> bool) {
        let id = self.animations[index].id.clone();
        if id.is_empty() {
            return;
        }
        for animation in &mut self.animations {
            let Animation {
                timing,
                begins,
                ends,
                interval,
                ..
            } = animation;
            let moments = |after: &Vec<After>| -> Vec<f64> {
                after
                    .iter()
                    .filter(|after| after.id == id && after.end == end && is_for(after.offset))
                    .map(|after| moment + after.offset)
                    .collect()
            };
            begins.extend(moments(&timing.begin_after));
            for moment in moments(&timing.end_after) {
                ends.push(moment);
                if let Some(interval) = interval &&
                    !interval.is_told &&
                    moment >= interval.begin
                {
                    interval.end = interval.end.min(moment);
                }
            }
        }
    }

    /// When one of them began, if it is going.
    pub fn began(&self, order: usize) -> Option<f64> {
        let animation = self
            .animations
            .iter()
            .find(|animation| animation.order == order)?;
        let interval = animation.interval?;
        (interval.end > self.known_until).then_some(interval.begin)
    }

    /// Whether anything moves after the time it was last drawn at, and if not yet, when.
    pub fn moves_after(&self, time: f64) -> Option<f64> {
        self.animations
            .iter()
            .filter_map(|animation| {
                if animation
                    .interval
                    .is_some_and(|interval| interval.begin <= time && time < interval.end)
                {
                    return Some(time);
                }
                animation.next_begin()
            })
            .reduce(f64::min)
    }

    /// How it is written at this time, in seconds from its start.
    pub fn at(&mut self, time: f64) -> String {
        self.follow(time);

        // Those that began later go over the others.
        let mut order: Vec<(&Animation, Interval, Progress)> = self
            .animations
            .iter()
            .filter_map(|animation| {
                let interval = animation.interval?;
                Some((animation, interval, animation.progress(interval, time)?))
            })
            .collect();
        order.sort_by(|one, other| one.1.begin.total_cmp(&other.1.begin));

        let mut attributes: BTreeMap<(usize, &str), String> = BTreeMap::new();
        let mut transforms: BTreeMap<usize, String> = BTreeMap::new();
        let mut motions: BTreeMap<usize, kurbo::Affine> = BTreeMap::new();
        for (animation, _, progress) in &order {
            let index = animation.target;
            let target = &self.targets[index];
            match &animation.what {
                What::Attribute { name, values } => {
                    let base = attributes
                        .get(&(index, name.as_str()))
                        .cloned()
                        .or_else(|| target.value_of(name));
                    if let Some(value) = values.at(*progress, base.as_deref(), None) {
                        attributes.insert((index, name.as_str()), value);
                    }
                },
                What::Transform { kind, values } => {
                    let base = transforms
                        .get(&index)
                        .cloned()
                        .unwrap_or_else(|| target.transform());
                    if let Some(value) = values.at(*progress, None, Some(kind)) {
                        let mut value = format!("{kind}({value})");
                        if values.adds && !values.from_base {
                            value = format!("{base} {value}");
                        }
                        transforms.insert(index, value);
                    }
                },
                What::Motion { adds, .. } => {
                    let motion = animation.what.motion(*progress);
                    let base = motions.get(&index).filter(|_| *adds).copied();
                    motions.insert(index, base.unwrap_or_default() * motion);
                },
            }
        }
        for (index, motion) in motions {
            let base = transforms
                .get(&index)
                .cloned()
                .unwrap_or_else(|| self.targets[index].transform());
            let [a, b, c, d, e, f] = motion.as_coeffs();
            transforms.insert(index, format!("matrix({a} {b} {c} {d} {e} {f}) {base}"));
        }

        let mut written: Vec<BTreeMap<String, String>> = vec![BTreeMap::new(); self.targets.len()];
        for ((index, name), value) in attributes {
            self.targets[index].write(&mut written[index], name, &value);
        }
        for (index, value) in transforms {
            self.targets[index].write(&mut written[index], "transform", &value);
        }
        self.source_with(written)
    }

    fn source_with(&self, written: Vec<BTreeMap<String, String>>) -> String {
        let mut edits: Vec<(Range<usize>, String)> = Vec::new();
        for (target, attributes) in self.targets.iter().zip(written) {
            for (name, value) in attributes {
                let value = value
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('"', "&quot;");
                match target.attributes.get(&name) {
                    Some((_, range)) => edits.push((range.clone(), format!("{name}=\"{value}\""))),
                    None => edits.push((
                        target.after_name..target.after_name,
                        format!(" {name}=\"{value}\""),
                    )),
                }
            }
        }
        edits.sort_by_key(|(range, _)| range.start);
        let mut source = String::with_capacity(self.source.len() + 256);
        let mut done = 0;
        for (range, text) in edits {
            source.push_str(&self.source[done..range.start]);
            source.push_str(&text);
            done = range.end;
        }
        source.push_str(&self.source[done..]);
        source
    }
}

/// The element that this one is for, by `href`.
fn reference<'a>(node: Node<'a, '_>) -> Option<&'a str> {
    node.attribute("href")
        .or_else(|| node.attribute((XLINK, "href")))?
        .trim()
        .strip_prefix('#')
}

/// The properties that CSS gives too, where what moves goes over it.
fn is_property(name: &str) -> bool {
    name.starts_with("fill") ||
        name.starts_with("stroke") ||
        name.starts_with("font") ||
        name.starts_with("stop-") ||
        name.starts_with("flood-") ||
        matches!(
            name,
            "opacity" |
                "display" |
                "visibility" |
                "color" |
                "clip-path" |
                "clip-rule" |
                "mask" |
                "filter" |
                "letter-spacing" |
                "word-spacing" |
                "text-anchor" |
                "lighting-color" |
                "color-interpolation-filters" |
                "marker-start" |
                "marker-mid" |
                "marker-end" |
                "paint-order" |
                "mix-blend-mode"
        )
}

/// What a property is where nothing says it.
fn initial(name: &str) -> &'static str {
    match name {
        "opacity" | "fill-opacity" | "stroke-opacity" | "stop-opacity" | "flood-opacity" |
        "stroke-width" => "1",
        "fill" | "stop-color" | "flood-color" | "color" => "black",
        "stroke" => "none",
        "stroke-miterlimit" => "4",
        "font-size" => "16",
        _ => "0",
    }
}

fn declared(style: &str, name: &str) -> Option<String> {
    style
        .split(';')
        .filter_map(|declaration| declaration.split_once(':'))
        .filter(|(property, _)| property.trim() == name)
        .last()
        .map(|(_, value)| value.trim().to_owned())
}

impl Target {
    fn new(node: Node<'_, '_>, source: &str) -> Self {
        let start = node.range().start;
        let after_name = source[start + 1..]
            .find(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/')
            .map_or(start + 1, |length| start + 1 + length);
        let attributes = node
            .attributes()
            .filter(|attribute| attribute.namespace().is_none())
            .map(|attribute| {
                let value = (attribute.value().to_owned(), attribute.range());
                (attribute.name().to_owned(), value)
            })
            .collect();
        let mut inherited = HashMap::new();
        for ancestor in node.ancestors().skip(1).filter(Node::is_element) {
            let style = ancestor.attribute("style").unwrap_or_default();
            for name in [
                "fill",
                "stroke",
                "stroke-width",
                "fill-opacity",
                "stroke-opacity",
                "color",
                "stroke-dashoffset",
                "stroke-dasharray",
                "font-size",
                "visibility",
            ] {
                if !inherited.contains_key(name) &&
                    let Some(value) = declared(style, name)
                        .or_else(|| ancestor.attribute(name).map(str::to_owned))
                {
                    inherited.insert(name.to_owned(), value);
                }
            }
        }
        Self {
            after_name,
            attributes,
            inherited,
        }
    }

    fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes.get(name).map(|(value, _)| value.as_str())
    }

    /// What this one is before anything moves it.
    fn value_of(&self, name: &str) -> Option<String> {
        let style = self.attribute("style").unwrap_or_default();
        is_property(name)
            .then(|| declared(style, name))
            .flatten()
            .or_else(|| self.attribute(name).map(str::to_owned))
            .or_else(|| self.inherited.get(name).cloned())
            .or_else(|| Some(initial(name).to_owned()))
    }

    fn transform(&self) -> String {
        let style = self.attribute("style").unwrap_or_default();
        declared(style, "transform")
            .or_else(|| self.attribute("transform").map(str::to_owned))
            .unwrap_or_default()
    }

    fn write(&self, written: &mut BTreeMap<String, String>, name: &str, value: &str) {
        let style = written
            .get("style")
            .cloned()
            .or_else(|| self.attribute("style").map(str::to_owned))
            .unwrap_or_default();
        if is_property(name) || (name == "transform" && declared(&style, name).is_some()) {
            // The last one counts.
            let style = match style.trim().trim_end_matches(';') {
                "" => format!("{name}:{value}"),
                style => format!("{style};{name}:{value}"),
            };
            written.insert("style".to_owned(), style);
        } else {
            written.insert(name.to_owned(), value.to_owned());
        }
    }
}

/// Where the times are at which a script had an element begin and end.
pub const BEGINS: &str = "engine-begins";
pub const ENDS: &str = "engine-ends";

/// `2s`, `300ms`, `1.5min`, `01:30`, `.5`.
pub fn clock(text: &str) -> Option<f64> {
    let text = text.trim();
    let (sign, text) = match text.strip_prefix('-') {
        Some(rest) => (-1., rest.trim_start()),
        None => (1., text.strip_prefix('+').unwrap_or(text).trim_start()),
    };
    if !text.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
        return None;
    }
    if text.contains(':') {
        let mut time = 0.;
        for part in text.split(':') {
            time = time * 60. + part.parse::<f64>().ok()?;
        }
        return Some(sign * time);
    }
    for (unit, seconds) in [
        ("ms", 0.001),
        ("min", 60.),
        ("h", 3600.),
        ("s", 1.),
        ("", 1.),
    ] {
        if let Some(number) = text.strip_suffix(unit) {
            return Some(sign * number.trim().parse::<f64>().ok()? * seconds);
        }
    }
    None
}

/// The times of a `begin` or an `end`: those known, and those after another one. What a pointer or
/// a key starts is not here.
fn moments(text: &str) -> (Vec<f64>, Vec<After>) {
    let (mut known, mut after) = (Vec::new(), Vec::new());
    for part in text.split(';') {
        if let Some(time) = clock(part) {
            known.push(time);
            continue;
        }
        let part = part.replace("\\-", "-").replace("\\.", ".");
        for (word, end) in [(".begin", false), (".end", true)] {
            let Some(at) = part.rfind(word) else {
                continue;
            };
            let offset = part[at + word.len()..].trim();
            let offset = if offset.is_empty() {
                Some(0.)
            } else {
                clock(offset)
            };
            if let Some(offset) = offset {
                let id = part[..at].trim().to_owned();
                after.push(After { id, end, offset });
            }
            break;
        }
    }
    (known, after)
}

impl Timing {
    fn new(node: Node<'_, '_>) -> Self {
        let attribute = |name: &str| node.attribute(name).map(str::trim);
        let (mut first_begins, begin_after) = moments(attribute("begin").unwrap_or("0"));
        let (mut first_ends, end_after) = moments(attribute("end").unwrap_or_default());
        let has_end = !first_ends.is_empty() && end_after.is_empty();
        first_begins.extend(moments(attribute(BEGINS).unwrap_or_default()).0);
        first_ends.extend(moments(attribute(ENDS).unwrap_or_default()).0);
        let duration = attribute("dur")
            .and_then(clock)
            .filter(|duration| *duration > 0.)
            .unwrap_or(f64::INFINITY);
        let count = attribute("repeatCount").and_then(|count| match count {
            "indefinite" => Some(f64::INFINITY),
            count => count.parse::<f64>().ok().filter(|count| *count > 0.),
        });
        let repeat_for = attribute("repeatDur").and_then(|time| match time {
            "indefinite" => Some(f64::INFINITY),
            time => clock(time).filter(|time| *time > 0.),
        });
        let active = match (count, repeat_for) {
            (None, None) => duration,
            (Some(count), None) => duration * count,
            (None, Some(time)) => time,
            (Some(count), Some(time)) => time.min(duration * count),
        };
        Self {
            begin_after,
            end_after,
            first_begins,
            first_ends,
            has_end,
            duration,
            active,
            freezes: attribute("fill") == Some("freeze"),
            restart: match attribute("restart") {
                Some("whenNotActive") => Restart::WhenNotActive,
                Some("never") => Restart::Never,
                _ => Restart::Always,
            },
        }
    }
}

impl Animation {
    fn new(
        node: Node<'_, '_>,
        kind: &str,
        target: usize,
        ids: &HashMap<&str, Node<'_, '_>>,
    ) -> Option<Self> {
        let what = match kind {
            "animateMotion" => What::new_motion(node, ids)?,
            "animateTransform" => {
                let kind = match node.attribute("type").map_or("translate", str::trim) {
                    "translate" => "translate",
                    "scale" => "scale",
                    "rotate" => "rotate",
                    "skewX" => "skewX",
                    "skewY" => "skewY",
                    _ => return None,
                };
                let values = Values::new(node, false, |text| Value::of_transform(text, kind))?;
                What::Transform { kind, values }
            },
            _ => {
                let name = node.attribute("attributeName")?.trim();
                let name = name.rsplit(':').next()?.to_owned();
                if matches!(name.as_str(), "" | "id" | "style" | "class" | "transform") {
                    return None;
                }
                let values = Values::new(node, kind == "set", |text| Some(Value::of(text, &name)))?;
                What::Attribute { name, values }
            },
        };
        Some(Self {
            target,
            id: node.attribute("id").unwrap_or_default().to_owned(),
            what,
            timing: Timing::new(node),
            begins: Vec::new(),
            ends: Vec::new(),
            interval: None,
            order: 0,
        })
    }

    fn next_end(&self) -> Option<f64> {
        let interval = self.interval?;
        (!interval.is_told && interval.end.is_finite()).then_some(interval.end)
    }

    fn next_begin(&self) -> Option<f64> {
        let mut earliest = f64::NEG_INFINITY;
        if let Some(interval) = self.interval {
            earliest = match self.timing.restart {
                Restart::Always => interval.begin,
                Restart::WhenNotActive => interval.end,
                Restart::Never => return None,
            };
        }
        self.begins
            .iter()
            .copied()
            .filter(|begin| *begin >= earliest)
            .reduce(f64::min)
    }

    /// When it ends if it begins now. None: it does not begin.
    fn end_of(&self, begin: f64) -> Option<f64> {
        let end = begin + self.timing.active;
        let given = self
            .ends
            .iter()
            .copied()
            .filter(|end| *end > begin || (*end == begin && self.timing.active > 0.))
            .reduce(f64::min);
        match given {
            Some(given) => Some(end.min(given)),
            // All of its ends are past.
            None if self.timing.has_end => None,
            None => Some(end),
        }
    }

    fn progress(&self, interval: Interval, time: f64) -> Option<Progress> {
        let is_active = time + MOMENT >= interval.begin && time < interval.end - MOMENT;
        if !is_active && !self.timing.freezes {
            return None;
        }
        let elapsed = time.min(interval.end) - interval.begin;
        let duration = self.timing.duration;
        if !duration.is_finite() {
            return Some(Progress {
                at: 0.,
                repeated: 0.,
            });
        }
        let mut repeated = ((elapsed + MOMENT) / duration).floor();
        let mut at = (elapsed / duration - repeated).clamp(0., 1.);
        // It stays at its end, not at a new start.
        if !is_active && repeated >= 1. && at * duration < 2. * MOMENT {
            repeated -= 1.;
            at = 1.;
        }
        Some(Progress { at, repeated })
    }
}

fn numbers(text: &str) -> Vec<f64> {
    text.split(|c: char| c.is_ascii_whitespace() || c == ',' || c == ';')
        .filter(|number| !number.is_empty())
        .map_while(|number| number.parse().ok())
        .collect()
}

impl Steps {
    fn new(node: Node<'_, '_>, mode: Mode) -> Self {
        let (mode, is_spline) = match node.attribute("calcMode").map(str::trim) {
            Some("discrete") => (Mode::Discrete, false),
            Some("linear") => (Mode::Linear, false),
            Some("paced") => (Mode::Paced, false),
            Some("spline") => (Mode::Linear, true),
            _ => (mode, false),
        };
        let splines = node.attribute("keySplines").filter(|_| is_spline);
        Self {
            mode,
            times: match mode {
                Mode::Paced => Vec::new(),
                _ => numbers(node.attribute("keyTimes").unwrap_or_default()),
            },
            splines: splines
                .unwrap_or_default()
                .split(';')
                .filter_map(|spline| numbers(spline).try_into().ok())
                .collect(),
        }
    }

    /// Which of so many values is it at, and how far on the way to the next.
    fn place(&self, count: usize, at: f64, is_discrete: bool) -> (usize, f64) {
        if count < 2 {
            return (0, 0.);
        }
        let is_discrete = is_discrete || self.mode == Mode::Discrete;
        if self.times.len() == count {
            let index = self.times.iter().rposition(|time| *time <= at).unwrap_or(0);
            let start = self.times[index];
            if is_discrete || index + 1 == count {
                return (index, 0.);
            }
            let share = (at - start) / (self.times[index + 1] - start);
            return self.eased(index, share);
        }
        if is_discrete {
            return (((at * count as f64 + MOMENT) as usize).min(count - 1), 0.);
        }
        let place = at * (count - 1) as f64;
        let index = (place as usize).min(count - 2);
        self.eased(index, place - index as f64)
    }

    fn eased(&self, index: usize, share: f64) -> (usize, f64) {
        let share = share.clamp(0., 1.);
        let Some([x1, y1, x2, y2]) = self.splines.get(index).copied() else {
            return (index, share);
        };
        let bezier = |a: f64, b: f64, t: f64| {
            let u = 1. - t;
            3. * u * u * t * a + 3. * u * t * t * b + t * t * t
        };
        let (mut low, mut high) = (0., 1.);
        for _ in 0..40 {
            let middle = (low + high) / 2.;
            if bezier(x1, x2, middle) < share {
                low = middle;
            } else {
                high = middle;
            }
        }
        (index, bezier(y1, y2, low))
    }
}

impl Values {
    fn new(
        node: Node<'_, '_>,
        is_set: bool,
        parse: impl Fn(&str) -> Option<Value>,
    ) -> Option<Self> {
        let steps = Steps::new(node, if is_set { Mode::Discrete } else { Mode::Linear });
        let mut values = Self {
            from_base: false,
            list: Vec::new(),
            steps,
            adds: node.attribute("additive").map(str::trim) == Some("sum"),
            accumulates: node.attribute("accumulate").map(str::trim) == Some("sum"),
        };
        let get = |name: &str| node.attribute(name).and_then(&parse);
        if is_set {
            values.list = vec![get("to")?];
            return Some(values);
        }
        if let Some(list) = node.attribute("values") {
            values.list = list
                .trim()
                .trim_end_matches(';')
                .split(';')
                .map(|text| parse(text.trim()))
                .collect::<Option<_>>()?;
            return Some(values);
        }
        values.list = match (get("from"), get("to"), get("by")) {
            (Some(from), Some(to), _) => vec![from, to],
            (Some(from), None, Some(by)) => {
                let to = from.plus(&by, 1.)?;
                vec![from, to]
            },
            (None, Some(to), _) => {
                values.from_base = true;
                vec![to]
            },
            (None, None, Some(by)) => {
                values.adds = true;
                vec![by.times(0.), by]
            },
            _ => return None,
        };
        Some(values)
    }

    /// `kind`: of a transform, whose base is where it does nothing.
    fn at(&self, progress: Progress, base: Option<&str>, kind: Option<&str>) -> Option<String> {
        let read = |base: &str| Value::of(base, "");
        if self.from_base {
            let to = &self.list[0];
            let from = match kind {
                Some("scale") => Value {
                    numbers: vec![1.; to.numbers.len()],
                    ..to.clone()
                },
                Some(_) => to.times(0.),
                None => read(base?),
            };
            let list = [from, to.clone()];
            let is_discrete = list[0].alike(&list[1]).is_none();
            let (index, share) = self.steps.place(2, progress.at, is_discrete);
            return Some(between(&list, index, share).write());
        }
        let is_discrete = self
            .list
            .windows(2)
            .any(|pair| pair[0].alike(&pair[1]).is_none());
        let mut value = match self.steps.mode {
            Mode::Paced if !is_discrete && self.list.len() > 2 => self.paced(progress.at),
            _ => {
                let (index, share) = self.steps.place(self.list.len(), progress.at, is_discrete);
                between(&self.list, index, share)
            },
        };
        if self.accumulates && progress.repeated > 0. {
            value = value
                .plus(self.list.last()?, progress.repeated)
                .unwrap_or(value);
        }
        if self.adds && kind.is_none() {
            value = read(base?).plus(&value, 1.).unwrap_or(value);
        }
        Some(value.write())
    }

    /// As fast all the way.
    fn paced(&self, at: f64) -> Value {
        let ways: Vec<f64> = self
            .list
            .windows(2)
            .map(|pair| pair[0].distance(&pair[1]))
            .collect();
        let mut left = at * ways.iter().sum::<f64>();
        for (index, way) in ways.iter().enumerate() {
            if left <= *way && *way > 0. {
                return between(&self.list, index, left / way);
            }
            left -= way;
        }
        self.list.last().unwrap().clone()
    }
}

fn between(list: &[Value], index: usize, share: f64) -> Value {
    let from = &list[index];
    let Some(to) = list.get(index + 1).filter(|_| share > 0.) else {
        return from.clone();
    };
    let Some(words) = from.alike(to) else {
        return if share < 0.5 {
            from.clone()
        } else {
            to.clone()
        };
    };
    let mix = |from: f64, to: f64| from + (to - from) * share;
    let numbers = from.numbers.iter().zip(&to.numbers);
    let numbers = if from.is_color && from.numbers[3] != to.numbers[3] {
        // A color counts as much as it can be seen.
        let (one, two) = (from.numbers[3], to.numbers[3]);
        let alpha = mix(one, two);
        numbers
            .enumerate()
            .map(|(index, (from, to))| {
                if index == 3 {
                    alpha
                } else {
                    mix(from * one, to * two) / alpha
                }
            })
            .collect()
    } else {
        numbers.map(|(from, to)| mix(*from, *to)).collect()
    };
    Value {
        between: words,
        numbers,
        is_color: from.is_color,
    }
}

impl Value {
    fn of(text: &str, name: &str) -> Self {
        let text = text.trim();
        if name == "d" &&
            let Some(path) = Self::of_path(text)
        {
            return path;
        }
        if let Ok(color) = text.parse::<svgtypes::Color>() {
            return Self {
                between: ["rgba(", ",", ",", ",", ")"].map(str::to_owned).into(),
                numbers: vec![
                    color.red.into(),
                    color.green.into(),
                    color.blue.into(),
                    color.alpha as f64 / 255.,
                ],
                is_color: true,
            };
        }
        let (mut between, mut numbers) = (vec![String::new()], Vec::new());
        let mut rest = text;
        while let Some(first) = rest.chars().next() {
            let after_word = between
                .last()
                .unwrap()
                .ends_with(|c: char| c.is_alphabetic() || c == '#');
            let length = if after_word {
                0
            } else {
                length_of_number(rest)
            };
            if length > 0 &&
                let Ok(number) = rest[..length].parse()
            {
                numbers.push(number);
                between.push(String::new());
                rest = &rest[length..];
                continue;
            }
            let word = between.last_mut().unwrap();
            match first {
                // However they are set apart.
                c if c.is_ascii_whitespace() || c == ',' => {
                    if !word.ends_with(' ') {
                        word.push(' ');
                    }
                },
                c => word.push(c),
            }
            rest = &rest[first.len_utf8()..];
        }
        // Numbers that touch, as `1-2`.
        let last = between.len() - 1;
        for word in &mut between[1..last.max(1)] {
            if word.is_empty() {
                word.push(' ');
            }
        }
        Self {
            between,
            numbers,
            is_color: false,
        }
    }

    /// Its commands, one by one and with all their numbers.
    fn of_path(text: &str) -> Option<Self> {
        let mut value = Self {
            between: vec![String::new()],
            numbers: Vec::new(),
            is_color: false,
        };
        for segment in svgtypes::PathParser::from(text) {
            let (letter, abs, numbers): (char, bool, Vec<f64>) = match segment.ok()? {
                PathSegment::MoveTo { abs, x, y } => ('m', abs, vec![x, y]),
                PathSegment::LineTo { abs, x, y } => ('l', abs, vec![x, y]),
                PathSegment::HorizontalLineTo { abs, x } => ('h', abs, vec![x]),
                PathSegment::VerticalLineTo { abs, y } => ('v', abs, vec![y]),
                PathSegment::CurveTo {
                    abs,
                    x1,
                    y1,
                    x2,
                    y2,
                    x,
                    y,
                } => ('c', abs, vec![x1, y1, x2, y2, x, y]),
                PathSegment::SmoothCurveTo { abs, x2, y2, x, y } => ('s', abs, vec![x2, y2, x, y]),
                PathSegment::Quadratic { abs, x1, y1, x, y } => ('q', abs, vec![x1, y1, x, y]),
                PathSegment::SmoothQuadratic { abs, x, y } => ('t', abs, vec![x, y]),
                PathSegment::EllipticalArc {
                    abs,
                    rx,
                    ry,
                    x_axis_rotation,
                    large_arc,
                    sweep,
                    x,
                    y,
                } => {
                    // The two that are yes or no are words.
                    let letter = if abs { 'A' } else { 'a' };
                    value.between.last_mut().unwrap().push(letter);
                    value.numbers.extend([rx, ry, x_axis_rotation, x, y]);
                    let flags = format!(" {} {} ", large_arc as u8, sweep as u8);
                    value.between.extend([
                        " ".into(),
                        " ".into(),
                        flags,
                        " ".into(),
                        String::new(),
                    ]);
                    continue;
                },
                PathSegment::ClosePath { .. } => ('z', false, Vec::new()),
            };
            let letter = if abs {
                letter.to_ascii_uppercase()
            } else {
                letter
            };
            value.between.last_mut().unwrap().push(letter);
            let count = numbers.len();
            value.numbers.extend(numbers);
            for index in 0..count {
                value.between.push(if index + 1 < count {
                    " ".into()
                } else {
                    String::new()
                });
            }
        }
        Some(value)
    }

    /// With all the numbers that this transform has.
    fn of_transform(text: &str, kind: &str) -> Option<Self> {
        let mut numbers = numbers(text);
        let first = *numbers.first()?;
        let (count, missing) = match kind {
            "translate" => (2, 0.),
            "scale" => (2, first),
            "rotate" => (3, 0.),
            _ => (1, 0.),
        };
        numbers.resize(count, missing);
        let mut between = vec![" ".to_owned(); count + 1];
        between[0].clear();
        between[count].clear();
        Some(Self {
            between,
            numbers,
            is_color: false,
        })
    }

    /// The words between the numbers, if those of the other are the same: then it can go from one to
    /// the other. A 0 has any unit.
    fn alike(&self, other: &Self) -> Option<Vec<String>> {
        if self.numbers.len() != other.numbers.len() || self.numbers.is_empty() {
            return None;
        }
        let pairs = self.between.iter().zip(&other.between).enumerate();
        pairs
            .map(|(index, (one, two))| {
                if one.trim() == two.trim() {
                    return Some(if one.len() > two.len() {
                        one.clone()
                    } else {
                        two.clone()
                    });
                }
                let is_zero = |value: &Self| index > 0 && value.numbers[index - 1] == 0.;
                if one.trim().is_empty() && is_zero(self) {
                    return Some(two.clone());
                }
                (two.trim().is_empty() && is_zero(other)).then(|| one.clone())
            })
            .collect()
    }

    fn plus(&self, other: &Self, times: f64) -> Option<Self> {
        let between = self.alike(other)?;
        let numbers = self.numbers.iter().zip(&other.numbers);
        let numbers = numbers.map(|(one, two)| one + two * times).collect();
        Some(Self {
            between,
            numbers,
            is_color: self.is_color,
        })
    }

    fn times(&self, times: f64) -> Self {
        let numbers = self.numbers.iter().map(|number| number * times).collect();
        Self {
            numbers,
            ..self.clone()
        }
    }

    fn distance(&self, other: &Self) -> f64 {
        let numbers = self.numbers.iter().zip(&other.numbers);
        numbers
            .map(|(one, two)| (one - two).powi(2))
            .sum::<f64>()
            .sqrt()
    }

    fn write(&self) -> String {
        let mut text = self.between[0].clone();
        for (index, number) in self.numbers.iter().enumerate() {
            let number = match (self.is_color, index) {
                (true, 0..=2) => number.round().clamp(0., 255.),
                (true, _) => number.clamp(0., 1.),
                _ => (number * 1e6).round() / 1e6,
            };
            text.push_str(&number.to_string());
            text.push_str(&self.between[index + 1]);
        }
        text
    }
}

/// How many bytes of this are a number.
fn length_of_number(text: &str) -> usize {
    let bytes = text.as_bytes();
    let digits = |mut at: usize| {
        while bytes.get(at).is_some_and(u8::is_ascii_digit) {
            at += 1;
        }
        at
    };
    let start = usize::from(matches!(bytes.first(), Some(b'-' | b'+')));
    let mut end = digits(start);
    let mut count = end - start;
    if bytes.get(end) == Some(&b'.') {
        let after = digits(end + 1);
        count += after - end - 1;
        end = after;
    }
    if count == 0 {
        return 0;
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(bytes.get(end + 1), Some(b'-' | b'+')));
        let after = digits(end + 1 + sign);
        if after > end + 1 + sign {
            end = after;
        }
    }
    end
}

impl What {
    fn new_motion(node: Node<'_, '_>, ids: &HashMap<&str, Node<'_, '_>>) -> Option<Self> {
        let point = |text: &str| match numbers(text)[..] {
            [x, y] => Some(Point::new(x, y)),
            _ => None,
        };
        let through = |points: Vec<Point>| {
            let mut path = BezPath::new();
            path.move_to(*points.first()?);
            points[1..].iter().for_each(|point| path.line_to(*point));
            Some(path)
        };
        let of_other = node
            .children()
            .find(|child| child.has_tag_name(("http://www.w3.org/2000/svg", "mpath")))
            .and_then(|mpath| ids.get(reference(mpath)?)?.attribute("d"));
        let get = |name: &str| node.attribute(name).and_then(point);
        let mut adds = node.attribute("additive").map(str::trim) == Some("sum");
        // The corners, where the times of `keyTimes` are.
        let mut corners = None;
        let path = if let Some(path) = of_other.or_else(|| node.attribute("path")) {
            BezPath::from_svg(path).ok()?
        } else {
            let points = if let Some(values) = node.attribute("values") {
                let values = values.trim().trim_end_matches(';').split(';');
                values.map(point).collect::<Option<Vec<_>>>()?
            } else {
                match (get("from"), get("to"), get("by")) {
                    (from, Some(to), _) => vec![from.unwrap_or_default(), to],
                    (Some(from), None, Some(by)) => vec![from, from + by.to_vec2()],
                    (None, None, Some(by)) => {
                        adds = true;
                        vec![Point::ORIGIN, by]
                    },
                    _ => return None,
                }
            };
            corners = Some(points.clone());
            through(points)?
        };
        let segments: Vec<(PathSeg, f64)> = path
            .segments()
            .map(|segment| (segment, segment.arclen(1e-3)))
            .collect();
        let length: f64 = segments.iter().map(|(_, length)| length).sum();
        let steps = Steps::new(node, Mode::Paced);
        let mut points = numbers(node.attribute("keyPoints").unwrap_or_default());
        if points.is_empty() && steps.mode != Mode::Paced && length > 0. {
            // At a corner, or at the end of a part of the path, each time.
            let mut way = 0.;
            points = vec![0.];
            points.extend(segments.iter().map(|(_, length_of_one)| {
                way += length_of_one;
                way / length
            }));
            if corners.is_some_and(|corners| corners.len() != points.len()) {
                points.clear();
            }
        }
        Some(Self::Motion {
            path: segments,
            length,
            points,
            steps,
            turns: match node.attribute("rotate").map(str::trim) {
                Some("auto") => Turns::Along(0.),
                Some("auto-reverse") => Turns::Along(180.),
                rotate => Turns::To(rotate.and_then(|angle| angle.parse().ok()).unwrap_or(0.)),
            },
            adds,
            accumulates: node.attribute("accumulate").map(str::trim) == Some("sum"),
        })
    }

    fn motion(&self, progress: Progress) -> kurbo::Affine {
        let Self::Motion {
            path,
            length,
            points,
            steps,
            turns,
            accumulates,
            ..
        } = self
        else {
            return kurbo::Affine::IDENTITY;
        };
        let along = if points.is_empty() {
            progress.at
        } else {
            let (index, share) = steps.place(points.len(), progress.at, false);
            let next = points.get(index + 1).unwrap_or(&points[index]);
            points[index] + (next - points[index]) * share
        };
        let mut left = along * length;
        let mut place = path.last().map(|(segment, _)| (*segment, 1.));
        for (segment, length) in path {
            if left <= *length && *length > 0. {
                place = Some((*segment, segment.inv_arclen(left, 1e-3)));
                break;
            }
            left -= length;
        }
        let Some((segment, at)) = place else {
            return kurbo::Affine::IDENTITY;
        };
        let mut point = segment.eval(at).to_vec2();
        if *accumulates && let Some((last, _)) = path.last() {
            point += last.eval(1.).to_vec2() * progress.repeated;
        }
        let angle = match turns {
            Turns::To(angle) => *angle,
            Turns::Along(more) => direction(segment, at).to_degrees() + more,
        };
        kurbo::Affine::translate(point) * kurbo::Affine::rotate(angle.to_radians())
    }
}

fn direction(segment: PathSeg, at: f64) -> f64 {
    let curve = segment.to_cubic();
    let mut tangent = curve.deriv().eval(at).to_vec2();
    if tangent.hypot2() < 1e-12 {
        let near = if at < 0.5 { at + 1e-3 } else { at - 1e-3 };
        let step = curve.eval(near) - curve.eval(at);
        tangent = if at < 0.5 { step } else { -step };
    }
    tangent.atan2()
}

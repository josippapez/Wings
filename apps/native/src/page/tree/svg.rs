//! The `Svg` a page draws: a small drawing of its own, like an icon. The page sends its shapes as data, only the
//! elements, attributes and values below get through, and the app writes the markup from them itself. So nothing the
//! page wrote reaches the SVG renderer as text: no `<image>` or `href` to load a file with, no `<style>`, no `<text>`
//! that looks up fonts, no entity.
//!
//! A top-level shape may carry a `tone` (Wings 0.2.187), one of the names `Tone` takes. GPUI draws an svg as one mask in
//! one colour, so the drawing is split into layers: the shapes with no `tone` make the Svg's own layer (`markup`, in the
//! Svg's `tone`), and each distinct shape tone makes one more complete `<svg>` of its own (`toned`, in that tone's
//! colour), its shapes in the order they were given. The view draws the layers on top of one another. The tone is only
//! ever read into a `Tone` here and becomes a colour in Rust, never a part of any markup. A top-level `g` may carry a
//! `tone` too, which tones the whole group; a `tone` on a shape or `g` inside a `g` is not drawn: the whole Svg is left
//! out, as for any other prop a shape doesn't take there. An Svg with no shape
//! tone is one layer, written exactly as before.

use std::fmt::Write;

use serde_json::{Map, Value};

use super::{Choice, Tone, cut, number, str_prop};

/// The most shapes an `Svg` holds, its `g`s included, and the longest markup they make.
pub const MAX_SHAPES: usize = 32;
pub const MAX_MARKUP_BYTES: usize = 4 * 1024;
/// How deep `g`s go in one another.
const MAX_GROUPS: usize = 4;
/// The largest coordinate or length, either way.
const MAX_NUMBER: f64 = 10_000.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Svg {
    pub id: u64,
    /// Points square.
    pub size: f32,
    /// The colour it's drawn in; the text's when there is none.
    pub tone: Option<Tone>,
    /// A named icon (`mark`, one of the names `Icon` draws) centred over the drawing, `markSize` points wide: an AI provider's
    /// mark in its own colour inside a ring.
    pub mark: Option<(super::IconName, f32)>,
    /// What a screen reader says; without one it's decoration.
    pub label: Option<String>,
    /// `<svg …>…</svg>`, written here from what was checked: the shapes with no `tone` of their own.
    pub markup: String,
    /// Whether `markup` holds any shape. It always does but for an Svg whose shapes all have a tone.
    pub plain: bool,
    /// One `<svg …>…</svg>` for each tone a top-level shape has, in the order they first appear.
    pub toned: Vec<(Tone, String)>,
}

impl Svg {
    /// The layers to draw, each in its colour (`None` for the Svg's own tone), bottom first. One for an Svg with no shape
    /// tones.
    pub fn layers(&self) -> Vec<(Option<Tone>, &str)> {
        let own = (self.plain || self.toned.is_empty()).then_some((None, self.markup.as_str()));
        own.into_iter()
            .chain(self.toned.iter().map(|(tone, markup)| (Some(*tone), markup.as_str())))
            .collect()
    }
}

/// The props the svg and each shape can paint with, by their names in JSX and in SVG.
const PAINT: [(&str, &str); 7] = [
    ("fill", "fill"),
    ("stroke", "stroke"),
    ("strokeWidth", "stroke-width"),
    ("strokeLinecap", "stroke-linecap"),
    ("strokeLinejoin", "stroke-linejoin"),
    ("fillRule", "fill-rule"),
    ("opacity", "opacity"),
];

/// The `Svg` in `props`, or `None` when it holds anything not drawn here or is over the limits.
pub fn parse(id: u64, props: &Map<String, Value>) -> Option<Svg> {
    let mut head = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{}""#,
        view_box(str_prop(props, "viewBox")?)?
    );
    for (prop, name) in PAINT {
        if let Some(value) = props.get(prop) {
            attribute(&mut head, name, value)?;
        }
    }
    head.push('>');
    // The shapes' markup by layer: the Svg's own first, then one for each shape tone as it comes.
    let mut layers: Vec<(Option<Tone>, String)> = vec![(None, String::new())];
    let mut count = 0;
    for shape in props.get("shapes")?.as_array()? {
        let mut written = String::new();
        let tone = one(shape, 0, &mut count, &mut written, true)?;
        let at = match layers.iter().position(|(layer, _)| *layer == tone) {
            Some(at) => at,
            None => {
                layers.push((tone, String::new()));
                layers.len() - 1
            }
        };
        layers[at].1.push_str(&written);
    }
    let plain = !layers[0].1.is_empty();
    let wrap = |body: &str| format!("{head}{body}</svg>");
    let toned: Vec<(Tone, String)> = layers
        .iter()
        .filter_map(|(tone, body)| Some(((*tone)?, wrap(body))))
        .collect();
    let markup = wrap(&layers[0].1);
    // All the layers' markup together is within the limit.
    let total = toned.iter().map(|(_, markup)| markup.len()).sum::<usize>()
        + if plain || toned.is_empty() { markup.len() } else { 0 };
    if total > MAX_MARKUP_BYTES {
        return None;
    }
    Some(Svg {
        id,
        size: number(props, "size").unwrap_or(16.0).clamp(1.0, 64.0) as f32,
        tone: str_prop(props, "tone").and_then(Tone::choose),
        mark: str_prop(props, "mark")
            .and_then(super::IconName::choose)
            .map(|name| (name, number(props, "markSize").unwrap_or(12.0).clamp(1.0, 64.0) as f32)),
        label: str_prop(props, "label").map(|label| cut(label.to_owned())),
        markup,
        plain,
        toned,
    })
}

/// `minX minY width height`, square: the app draws an `Svg` in a square, as the browser fits it in one.
fn view_box(text: &str) -> Option<String> {
    let parts: Vec<f64> = text
        .split(|c: char| c == ',' || c.is_ascii_whitespace())
        .filter(|part| !part.is_empty())
        .map(|part| coordinate(part.parse().ok()?))
        .collect::<Option<_>>()?;
    match parts.as_slice() {
        [x, y, width, height] if *width > 0.0 && width == height => {
            Some(format!("{x} {y} {width} {height}"))
        }
        _ => None,
    }
}

/// Writes each of `list`'s shapes, `[tag, props]` or a `g`'s `[tag, props, shapes]`, into `markup`.
fn shapes(list: &[Value], groups: usize, count: &mut usize, markup: &mut String) -> Option<()> {
    for shape in list {
        one(shape, groups, count, markup, false)?;
    }
    Some(())
}

/// Writes one shape into `markup`, and says the `tone` it had: only a top-level shape (`top`) may have one, and it is left
/// out of the markup.
fn one(shape: &Value, groups: usize, count: &mut usize, markup: &mut String, top: bool) -> Option<Option<Tone>> {
    *count += 1;
    if *count > MAX_SHAPES {
        return None;
    }
    let (tag, props, inner) = match shape.as_array()?.as_slice() {
        [tag, props] => (tag.as_str()?, props.as_object()?, None),
        [tag, props, inner] => (tag.as_str()?, props.as_object()?, Some(inner.as_array()?)),
        _ => return None,
    };
    let geometry: &[&str] = match tag {
        "g" => &[],
        "path" => &["d"],
        "rect" => &["x", "y", "width", "height", "rx", "ry"],
        "circle" => &["cx", "cy", "r"],
        "ellipse" => &["cx", "cy", "rx", "ry"],
        "line" => &["x1", "y1", "x2", "y2"],
        "polyline" | "polygon" => &["points"],
        _ => return None,
    };
    let mut tone = None;
    markup.push('<');
    markup.push_str(tag);
    for (prop, value) in props {
        if top && prop == "tone" {
            tone = Some(Tone::choose(value.as_str()?)?);
            continue;
        }
        let name = match geometry.iter().copied().find(|name| *name == prop.as_str()) {
            Some(name) => name,
            None => PAINT.iter().find(|(jsx, _)| *jsx == prop.as_str())?.1,
        };
        attribute(markup, name, value)?;
    }
    match inner {
        None => markup.push_str("/>"),
        Some(inner) if tag == "g" && groups < MAX_GROUPS => {
            markup.push('>');
            shapes(inner, groups + 1, count, markup)?;
            markup.push_str("</g>");
        }
        Some(_) => return None,
    }
    (markup.len() <= MAX_MARKUP_BYTES).then_some(tone)
}

/// Writes ` name="value"` into `markup`, the value as SVG reads it: `None` for one it doesn't take here.
fn attribute(markup: &mut String, name: &str, value: &Value) -> Option<()> {
    let one_of = |choices: &[&'static str]| {
        let text = value.as_str()?;
        choices
            .iter()
            .find(|choice| **choice == text)
            .map(|choice| choice.to_string())
    };
    let text = match name {
        // Path data and points are numbers, separators and a path's commands: nothing that can end the attribute.
        "d" => data(value, "MmLlHhVvCcSsQqTtAaZz")?,
        "points" => data(value, "")?,
        "fill" | "stroke" => one_of(&["none", "currentColor"])?,
        "stroke-linecap" => one_of(&["butt", "round", "square"])?,
        "stroke-linejoin" => one_of(&["miter", "round", "bevel"])?,
        "fill-rule" => one_of(&["nonzero", "evenodd"])?,
        "opacity" => Some(number_of(value)?)
            .filter(|opacity| (0.0..=1.0).contains(opacity))?
            .to_string(),
        "x" | "y" | "cx" | "cy" | "x1" | "y1" | "x2" | "y2" => number_of(value)?.to_string(),
        // Widths, heights, radii and the stroke's width.
        _ => Some(number_of(value)?)
            .filter(|length| *length >= 0.0)?
            .to_string(),
    };
    write!(markup, r#" {name}="{text}""#).ok()
}

/// A number, from JSON or from a string of one without units, as SVG reads it.
fn number_of(value: &Value) -> Option<f64> {
    coordinate(match value {
        Value::Number(number) => number.as_f64()?,
        Value::String(text) => text.trim().parse().ok()?,
        _ => return None,
    })
}

fn coordinate(value: f64) -> Option<f64> {
    (value.is_finite() && value.abs() <= MAX_NUMBER).then_some(value)
}

/// Path data or points: digits, separators and the letters in `commands`.
fn data(value: &Value, commands: &str) -> Option<String> {
    let text = value.as_str()?;
    text.chars()
        .all(|c| {
            c.is_ascii_digit()
                || matches!(
                    c,
                    '.' | ',' | '+' | '-' | 'e' | 'E' | ' ' | '\t' | '\n' | '\r'
                )
                || commands.contains(c)
        })
        .then(|| text.to_owned())
}

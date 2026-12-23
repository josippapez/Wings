//! The `PromptRail` a chat draws beside its conversation: a column of short ticks, one for each prompt, with the one in
//! view long and its neighbours stepping down. The page sends the words of each prompt and which one is current; this
//! reads them and lays out the window of ticks around the current one. Pointing at them opens a list of every prompt,
//! which the app draws by itself.

use std::sync::Arc;

use serde_json::{Map, Value};

use super::{number, str_prop, valid_handler};

/// The most marks a page may send; the rest are dropped.
pub const MAX_MARKS: usize = 2_000;
/// The longest title and preview kept, in characters.
pub const TITLE_CHARS: usize = 200;
pub const PREVIEW_CHARS: usize = 400;
pub const TIME_CHARS: usize = 40;
pub const DAY_CHARS: usize = 40;

/// How far apart ticks are when there is room, and when there are more prompts than that shows.
pub const PITCH_MAX: f32 = 20.0;
pub const PITCH_MIN: f32 = 12.0;
/// The most ticks drawn: a window of them around the prompt in view.
pub const TICKS: usize = 21;
/// Room above the first tick and below the last.
pub const PAD_Y: f32 = 8.0;
/// Room left of the ticks.
pub const PAD_X: f32 = 8.0;
pub const TICK_HEIGHT: f32 = 2.0;
/// A tick's length by its distance from the one in view: 0, 1, 2 and the rest.
pub const LENGTHS: [f32; 4] = [50.0, 40.0, 24.0, 12.0];
/// How faint the ticks at an end of the window are while more prompts lie beyond it, the outermost first.
const FADE: [f32; 4] = [0.08, 0.18, 0.30, 0.40];

#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    /// The prompt's first line.
    pub title: String,
    /// The start of Claude's reply to it.
    pub preview: String,
    /// When it was answered, as the page words it ("16:42").
    pub time: String,
    /// The day it was answered ("Today"), which heads its group in the list; empty for no heading.
    pub day: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PromptRail {
    pub id: u64,
    pub marks: Arc<Vec<Mark>>,
    /// The mark of the prompt in view.
    pub current: usize,
    /// Gets `{ index }` when a prompt is picked in the list.
    pub on_select: Option<String>,
    /// `beside`: the width of the centred column the rail sits against, at its left, over the page beside it rather than
    /// in a pane of its own. Left out where the page has no room for it there.
    pub beside: Option<f32>,
}

fn clip(text: &str, chars: usize) -> String {
    text.chars().take(chars).collect()
}

pub(super) fn parse(id: u64, props: &Map<String, Value>) -> PromptRail {
    let marks: Vec<Mark> = props
        .get("marks")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .take(MAX_MARKS)
                .map(|mark| {
                    let words = |name, chars| {
                        mark.as_object()
                            .and_then(|mark| str_prop(mark, name))
                            .map(|text| clip(text, chars))
                            .unwrap_or_default()
                    };
                    Mark {
                        title: words("title", TITLE_CHARS),
                        preview: words("preview", PREVIEW_CHARS),
                        time: words("time", TIME_CHARS),
                        day: words("day", DAY_CHARS),
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    let current = number(props, "current")
        .filter(|at| *at >= 0.0)
        .map_or(0, |at| at as usize)
        .min(marks.len().saturating_sub(1));
    PromptRail {
        id,
        marks: Arc::new(marks),
        current,
        on_select: str_prop(props, "onSelect")
            .filter(|handler| valid_handler(handler))
            .map(str::to_owned),
        beside: number(props, "beside").filter(|width| width.is_finite() && *width > 0.0).map(|width| width.min(4000.0) as f32),
    }
}

/// How many ticks a rail `height` tall holding `count` prompts draws: all of them, up to `TICKS` and to what fits.
pub fn shown(count: usize, height: f32) -> usize {
    let fit = ((height - 2.0 * PAD_Y) / PITCH_MIN).floor().max(1.0) as usize;
    count.min(TICKS).min(fit)
}

/// How far apart the ticks are: 20 points when every prompt has one and they fit, closer down to 12 when they don't,
/// and 12 in a window of more.
pub fn pitch(count: usize, height: f32) -> f32 {
    if count == 0 {
        PITCH_MAX
    } else if shown(count, height) == count {
        ((height - 2.0 * PAD_Y) / count as f32).clamp(PITCH_MIN, PITCH_MAX)
    } else {
        PITCH_MIN
    }
}

/// The first mark of the window, with `focus` (the mark the long tick is at) in its middle where the ends allow. Between
/// marks while the long tick eases, so the ticks slide with it.
pub fn first(focus: f32, count: usize, height: f32) -> f32 {
    let shown = shown(count, height);
    (focus - (shown.saturating_sub(1) / 2) as f32).clamp(0.0, count.saturating_sub(shown) as f32)
}

/// The top and foot of the group of ticks, from the rail's top: it is centred in the rail.
pub fn span(count: usize, height: f32) -> (f32, f32) {
    let tall = shown(count, height) as f32 * pitch(count, height);
    ((height - tall) / 2.0, (height + tall) / 2.0)
}

/// The middle of tick `index`, from the rail's top, in the window that starts at `first`.
pub fn centre(index: usize, count: usize, height: f32, first: f32) -> f32 {
    span(count, height).0 + (index as f32 - first + 0.5) * pitch(count, height)
}

/// How faint tick `index` is at rest for being near an end of the window with more prompts beyond it. None where it
/// looks as any other.
pub fn fade(index: usize, count: usize, height: f32, first: f32) -> Option<f32> {
    let shown = shown(count, height);
    let above = (first > 0.0).then(|| index as f32 - first);
    let below = (first + (shown as f32) < count as f32).then(|| first + shown as f32 - 1.0 - index as f32);
    let from_end = above.into_iter().chain(below).fold(f32::INFINITY, f32::min).max(0.0);
    FADE.get(from_end as usize).copied()
}

/// A tick's length with the long one at `focus`, which is between marks while it eases from one to the next: the
/// lengths blend by the fractional distance, so a tick lengthens and shortens smoothly as the long one passes.
pub fn length(index: usize, focus: f32) -> f32 {
    let distance = (index as f32 - focus).abs().min((LENGTHS.len() - 1) as f32);
    let low = distance.floor() as usize;
    let high = (low + 1).min(LENGTHS.len() - 1);
    LENGTHS[low] + (LENGTHS[high] - LENGTHS[low]) * (distance - low as f32)
}

/// How much tick `index` is the current one while `focus` passes: 1 on it, 0 a mark or more away.
pub fn weight(index: usize, focus: f32) -> f32 {
    (1.0 - (index as f32 - focus).abs()).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn props(value: Value) -> Map<String, Value> {
        value.as_object().unwrap().clone()
    }

    #[test]
    fn marks_are_parsed_cut_and_capped() {
        let many: Vec<Value> = (0..MAX_MARKS + 50).map(|n| json!({ "title": format!("P{n}"), "preview": "r" })).collect();
        let rail = parse(3, &props(json!({ "marks": many, "current": 5, "onSelect": "3:onSelect" })));
        assert_eq!((rail.marks.len(), rail.current), (MAX_MARKS, 5));
        assert_eq!(rail.on_select.as_deref(), Some("3:onSelect"));
        let long = parse(3, &props(json!({ "marks": [{ "title": "t".repeat(900), "preview": "p".repeat(900), "time": "9".repeat(900) }, 7], "current": 99 })));
        let first = &long.marks[0];
        assert_eq!((first.title.len(), first.preview.len(), first.time.len()), (TITLE_CHARS, PREVIEW_CHARS, TIME_CHARS));
        assert_eq!(long.marks[1], Mark { title: String::new(), preview: String::new(), time: String::new(), day: String::new() });
        assert_eq!(long.current, 1, "a current past the last is the last");
        assert_eq!(parse(3, &props(json!({ "onSelect": "bad handler" }))).on_select, None);
        assert_eq!(parse(3, &props(json!({ "beside": 760 }))).beside, Some(760.0));
        assert_eq!(parse(3, &props(json!({ "beside": -1 }))).beside, None);
        assert_eq!(parse(3, &props(json!({}))).beside, None);
        assert!(parse(3, &props(json!({}))).marks.is_empty());
    }

    #[test]
    fn the_current_tick_is_long_and_its_neighbours_step_down_and_blend_between_marks() {
        assert_eq!((0..6).map(|at| length(at, 1.0)).collect::<Vec<_>>(), [40.0, 50.0, 40.0, 24.0, 12.0, 12.0]);
        // Half way from mark 1 to 2: both are between long and step-down, so neither jumps.
        assert_eq!((length(1, 1.5), length(2, 1.5)), (45.0, 45.0));
        assert_eq!((weight(1, 1.0), weight(1, 1.5), weight(1, 2.5)), (1.0, 0.5, 0.0));
    }

    #[test]
    fn a_long_rail_draws_a_window_of_21_ticks_around_the_current_one_and_a_short_one_every_tick() {
        assert_eq!((shown(10, 600.0), pitch(10, 600.0)), (10, 20.0));
        assert_eq!((shown(500, 600.0), pitch(500, 600.0)), (TICKS, 12.0));
        assert_eq!(shown(500, 100.0), 7, "what fits in a short rail");
        assert_eq!([first(0.0, 214, 600.0), first(127.0, 214, 600.0), first(213.0, 214, 600.0)], [0.0, 117.0, 193.0]);
        // The group is centred in the rail.
        assert_eq!(span(214, 600.0), (174.0, 426.0));
        assert_eq!(centre(127, 214, 600.0, 117.0), 300.0);
    }

    #[test]
    fn the_outer_ticks_fade_only_at_an_end_with_more_prompts_beyond() {
        let faded = |first: f32| (0..TICKS).filter_map(|at| fade(first as usize + at, 214, 600.0, first).map(|alpha| (at, alpha))).collect::<Vec<_>>();
        let (top, foot) = ([(0, 0.08), (1, 0.18), (2, 0.30), (3, 0.40)], [(17, 0.40), (18, 0.30), (19, 0.18), (20, 0.08)]);
        assert_eq!(faded(0.0), foot);
        assert_eq!(faded(117.0), [top, foot].concat());
        assert_eq!(faded(193.0), top);
        assert_eq!(fade(0, 10, 600.0, 0.0), None);
    }
}

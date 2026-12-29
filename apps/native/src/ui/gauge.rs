//! What moves in a page's gauge, drawn in the window's progress layer (`live::Kind::Progress`), never in the page: the
//! light that sweeps an empty bar while its number loads, the bar growing to a number that arrived or changed, and the
//! number fading in when it first arrives. The growing and the fading are `motion::Transition`s.

use std::{cell::RefCell, collections::HashMap, time::{Duration, Instant}};

use gpui::{AnyElement, App, Hsla, SharedString, TextStyle, Window, div, linear_color_stop, linear_gradient, prelude::*, px, relative, rgb, rgba};

use super::{live, motion::{self, Transition}};

/// How long the bar takes to grow to a new number, and an arriving number to fade in.
const GROW: Duration = Duration::from_millis(600);
const FADE: Duration = Duration::from_millis(300);
/// One sweep of the light across an empty bar.
const SWEEP: Duration = Duration::from_millis(1400);
/// The spinners' pace: what the sweep and the growing bar step at.
const STEP: Duration = Duration::from_millis(33);

/// How a gauge moves: its bar's fill (0 to 1) and how much of its number shows, or that its number is still to come.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Motion {
    pub loading: bool,
    fill: Transition,
    number: Transition,
}

impl Motion {
    fn moving(&self, now: Instant) -> bool {
        self.loading || !self.fill.done(now) || !self.number.done(now)
    }
}

thread_local! {
    /// Each gauge's motion, by its page and label.
    static SEEN: RefCell<HashMap<SharedString, Motion>> = RefCell::default();
}

/// How the gauge `key` moves, drawn `now` with `percent`, None while it loads. A gauge first seen with a number shows
/// it at once; one that waited for it grows from empty and fades its number in; a changed number grows the bar from
/// where it is.
pub(crate) fn track(key: &SharedString, percent: Option<f64>, now: Instant) -> Motion {
    let to = percent.map(|percent| (percent / 100.0).clamp(0.0, 1.0) as f32);
    let grow = |from: Transition, to: f32| from.retarget(to, GROW, motion::EASE_OUT_SOFT, now);
    SEEN.with_borrow_mut(|seen| {
        let motion = match (seen.get(key), to) {
            (_, None) => Motion { loading: true, fill: Transition::at(0.0, now), number: Transition::at(0.0, now) },
            (None, Some(to)) => Motion { loading: false, fill: Transition::at(to, now), number: Transition::at(1.0, now) },
            (Some(was), Some(to)) if !was.loading && was.fill.target() == to => *was,
            (Some(was), Some(to)) if was.loading => {
                Motion { loading: false, fill: grow(was.fill, to), number: was.number.retarget(1.0, FADE, motion::EASE, now) }
            }
            (Some(was), Some(to)) => Motion { fill: grow(was.fill, to), ..*was },
        };
        seen.insert(key.clone(), motion);
        motion
    })
}

/// The bar, filling what holds it, in `parts` equal lines that fill one after the other: in the window's layer when
/// `in_layer`, else as it ends.
pub(crate) fn bar(key: &SharedString, motion: Motion, color: u32, track: u32, parts: u32, in_layer: bool) -> AnyElement {
    let bar = Bar { motion, color, track, parts };
    if in_layer {
        live::slot(live::Kind::Progress, format!("gauge-bar-{key}"), bar).into_any_element()
    } else {
        bar.at(None, false)
    }
}

/// The number, filling what holds it, fading in as it arrives: in the window's layer when `in_layer`.
pub(crate) fn number(key: &SharedString, motion: Motion, text: SharedString, in_layer: bool) -> AnyElement {
    if in_layer {
        live::slot(live::Kind::Progress, format!("gauge-number-{key}"), Number { motion, text }).into_any_element()
    } else {
        div().size_full().flex().justify_end().child(text).into_any_element()
    }
}

/// Steps while it moves, under Reduce motion not at all.
fn pace(motion: &Motion, cx: &App) -> Option<Duration> {
    (!cx.reduce_motion() && motion.moving(live::instant(live::clock(cx)))).then_some(STEP)
}

struct Bar {
    motion: Motion,
    color: u32,
    track: u32,
    parts: u32,
}

/// How full the line `at` of `parts` is, in a bar `filled` (0 to 1) as a whole.
fn part_filled(filled: f32, parts: u32, at: u32) -> f32 {
    (filled * parts as f32 - at as f32).clamp(0.0, 1.0)
}

impl Bar {
    /// The bar `now` into the clock, or as it ends with no `now`; `swept` lights the empty bar of a loading one.
    fn at(&self, now: Option<Duration>, swept: bool) -> AnyElement {
        let track = || div().h_full().rounded(px(2.0)).overflow_hidden().relative().bg(rgba(self.track));
        if self.motion.loading {
            let track = track().w_full();
            let Some(now) = now.filter(|_| swept) else { return track.into_any_element() };
            // A soft light, a third of the bar wide, crossing it from just outside one end to just outside the other.
            let t = (now.as_secs_f32() % SWEEP.as_secs_f32()) / SWEEP.as_secs_f32();
            let clear = Hsla { a: 0.0, ..rgb(0xffffff).into() };
            let light = Hsla { a: 0.22, ..rgb(0xffffff).into() };
            let band = div()
                .absolute()
                .top_0()
                .h_full()
                .w(relative(0.34))
                .left(relative(-0.34 + 1.34 * t))
                .bg(linear_gradient(90.0, linear_color_stop(clear, 0.0), linear_color_stop(light, 1.0)));
            return track.child(band).into_any_element();
        }
        let filled = now.map_or(self.motion.fill.target(), |now| self.motion.fill.value(live::instant(now)));
        let line = |at| track().flex_1().child(div().h_full().w(relative(part_filled(filled, self.parts, at))).rounded(px(2.0)).bg(rgb(self.color)));
        div().size_full().flex().gap(px(4.0)).children((0..self.parts).map(line)).into_any_element()
    }
}

impl live::Draw for Bar {
    fn pace(&self, _: &Window, cx: &App) -> Option<Duration> {
        pace(&self.motion, cx)
    }

    fn draw(&self, now: Duration, _: &TextStyle, _: &Window, cx: &App) -> AnyElement {
        if cx.reduce_motion() { self.at(None, false) } else { self.at(Some(now), true) }
    }
}

struct Number {
    motion: Motion,
    text: SharedString,
}

impl live::Draw for Number {
    fn pace(&self, _: &Window, cx: &App) -> Option<Duration> {
        pace(&self.motion, cx)
    }

    fn draw(&self, now: Duration, style: &TextStyle, _: &Window, cx: &App) -> AnyElement {
        let shown = if cx.reduce_motion() { 1.0 } else { self.motion.number.value(live::instant(now)) };
        div()
            .size_full()
            .flex()
            .justify_end()
            .text_color(Hsla { a: style.color.a * shown, ..style.color })
            .child(self.text.clone())
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(ms: u64) -> Instant {
        live::instant(Duration::from_millis(ms))
    }

    /// A number that came after a wait grows the bar from empty and fades in; one that was there shows at once.
    #[test]
    fn a_number_that_was_waited_for_grows_in_and_one_already_there_does_not() {
        let waited: SharedString = "a:5-hour".into();
        track(&waited, None, at(0));
        let came = track(&waited, Some(72.0), at(1000));
        assert_eq!((came.fill.value(at(1000)), came.number.value(at(1000))), (0.0, 0.0));
        assert!(came.fill.value(at(1300)) > 0.0 && came.fill.value(at(1300)) < 0.72);
        assert!((came.fill.value(at(1600)) - 0.72).abs() < 1e-4);
        assert_eq!(came.number.value(at(1400)), 1.0);
        // The same number drawn again keeps its motion, not starting it over.
        assert_eq!(track(&waited, Some(72.0), at(1200)), came);

        let shown = track(&"b:5-hour".into(), Some(40.0), at(0));
        assert_eq!((shown.fill.value(at(0)), shown.number.value(at(0)), shown.moving(at(0))), (0.4, 1.0, false));
    }

    /// A bar in two lines fills the first by half of the whole, and only then starts the second.
    #[test]
    fn a_bar_in_parts_fills_one_line_after_the_other() {
        let two = |filled| [part_filled(filled, 2, 0), part_filled(filled, 2, 1)];
        assert_eq!([two(0.0), two(0.25), two(0.5), two(0.75), two(1.0)], [[0.0, 0.0], [0.5, 0.0], [1.0, 0.0], [1.0, 0.5], [1.0, 1.0]]);
        assert_eq!(part_filled(0.42, 1, 0), 0.42);
    }

    /// A changed number grows the bar from where it was to the new one.
    #[test]
    fn a_changed_number_grows_from_where_the_bar_was() {
        let key: SharedString = "c:Week".into();
        track(&key, Some(40.0), at(0));
        let changed = track(&key, Some(60.0), at(500));
        assert!((changed.fill.value(at(500)) - 0.4).abs() < 1e-4);
        assert!((changed.fill.value(at(1100)) - 0.6).abs() < 1e-4);
        assert!(!changed.moving(at(1100)));
    }
}

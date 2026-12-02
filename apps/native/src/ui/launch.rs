//! The window opening as Wings launches: the logo's gold cursor comes in over the window's ground, its wings draw out
//! from it, then it rises a little, shrinking, and fades while the ground lifts off the window drawn under it.
//! A view of its own over the workspace, so its frames draw it and the window's root and none of the pieces under it,
//! for the 1.3 seconds it plays. It plays once, for the first window of a launch, and not at all under Reduce motion.

use std::time::Duration;

use gpui::{
    App, Bounds, Context, Global, Hsla, IntoElement, PathBuilder, Pixels, Point, Render, Window, canvas, div,
    linear_color_stop, linear_gradient, point, prelude::*, px, rgb,
};

use super::{live, motion};
use crate::theme;

/// How long it plays, start to the window shown.
pub const LENGTH: Duration = Duration::from_millis(1300);
/// A frame of it.
const FRAME: Duration = Duration::from_millis(16);

/// Set before the launch's first window opens (`play_in_next_window`); the window's `Launch` takes it.
struct Plays;
impl Global for Plays {}

/// The next window made plays the opening: the first window of a launch, not one opened later or a test's.
pub fn play_in_next_window(cx: &mut App) {
    cx.set_global(Plays);
}

pub struct Launch {
    /// When it started on the clock (`live::clock`): its first draw.
    start: Option<Duration>,
    done: bool,
}

impl Launch {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let plays = cx.has_global::<Plays>();
        if plays {
            cx.remove_global::<Plays>();
        }
        Self { start: None, done: !plays || motion::reduced(cx) }
    }
}

impl Render for Launch {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.done {
            return div().into_any_element();
        }
        let now = live::clock(cx);
        let at = now.saturating_sub(*self.start.get_or_insert(now));
        if at >= LENGTH {
            self.done = true;
            return div().into_any_element();
        }
        live::ticking_every(FRAME, window, cx);
        let ground = theme::palette().background;
        // Over the native spinners too, and taking the clicks until the window shows.
        super::cover(
            div().absolute().top_0().left_0().size_full().occlude().child(
                canvas(|_, _, _| (), move |bounds, _, window, _| paint(bounds, at, ground, window)).size_full(),
            ),
        )
        .into_any_element()
    }
}

/// How far `t` milliseconds are through the stage from `from` to `to` milliseconds, 0 to 1.
fn span(t: f32, from: f32, to: f32) -> f32 {
    let ms = |ms: f32| Duration::from_secs_f32(ms / 1000.0);
    motion::stage(ms(t), ms(from), ms(to))
}

/// The left wing's three strokes in the logo's own units, the cursor at 0,0: start, two control points, end. The right
/// wing mirrors them.
const STROKES: [[(f32, f32); 4]; 3] = [
    [(-16.0, -14.0), (-40.0, -18.0), (-62.0, -30.0), (-78.0, -52.0)],
    [(-16.0, 6.0), (-40.0, 4.0), (-64.0, -4.0), (-84.0, -20.0)],
    [(-16.0, 26.0), (-36.0, 26.0), (-52.0, 22.0), (-66.0, 14.0)],
];

/// The logo's size at the start, in points per unit: the wings 200 points across.
const BIG: f32 = 1.2;
/// Its size as it leaves. It doesn't glide into the title bar: there is no logo there, and it landed on the sidebar's
/// buttons.
const SMALL: f32 = 0.8;
/// How far it rises as it leaves, in points.
const RISE: f32 = 48.0;

/// One frame, `at` into the opening, over `bounds`, the whole window.
pub(crate) fn paint(bounds: Bounds<Pixels>, at: Duration, ground: u32, window: &mut Window) {
    let t = at.as_secs_f32() * 1000.0;
    let out = motion::cubic_bezier(motion::EASE_IN_OUT);
    let draw = motion::cubic_bezier((0.2, 0.8, 0.2, 1.0));
    let glide = motion::cubic_bezier((0.65, 0.0, 0.35, 1.0));

    // The ground lifts off the window as the logo leaves.
    let lifted = out(span(t, 960.0, 1300.0));
    window.paint_quad(gpui::fill(bounds, with_alpha(rgb(ground).into(), 1.0 - lifted)));

    let moved = glide(span(t, 760.0, 1100.0));
    // It fades by taking the ground's colour, done before the ground lifts: a gradient with alpha draws darker than
    // the ground, not fainter.
    let shown = span(t, 0.0, 140.0) * (1.0 - out(span(t, 800.0, 1000.0)));
    if shown <= 0.0 {
        return;
    }
    let centre = bounds.center();
    let x = f32::from(centre.x - bounds.origin.x);
    let y = f32::from(centre.y - bounds.origin.y) - RISE * moved;
    let scale = BIG + (SMALL - BIG) * moved;
    let at_point = |(ux, uy): (f32, f32)| point(bounds.origin.x + px(x + ux * scale), bounds.origin.y + px(y + uy * scale));

    for (n, stroke) in STROKES.iter().enumerate() {
        let delay = 200.0 + 80.0 * n as f32;
        let drawn = draw(span(t, delay, delay + 340.0));
        if drawn <= 0.0 {
            continue;
        }
        for side in [1.0f32, -1.0] {
            let mirrored = stroke.map(|(ux, uy)| (ux * side, uy));
            let Some(path) = wing_stroke(&mirrored, drawn, 11.0 * scale, &at_point) else { continue };
            // Blue at the wing's tip to pink by the cursor, as the icon's.
            let angle = if side > 0.0 { 90.0 } else { 270.0 };
            let tip = toward(0x8fb4ff, ground, shown);
            let root = toward(0xf0a8d8, ground, shown);
            window.paint_path(path, linear_gradient(angle, linear_color_stop(tip, 0.0), linear_color_stop(root, 1.0)));
        }
    }

    // The gold cursor, over the wings' roots.
    let (w, h) = (12.0 * scale, 50.0 * scale);
    let top_left = at_point((-6.0, -24.0));
    let cursor = Bounds::new(top_left, gpui::size(px(w), px(h)));
    let gold = linear_gradient(
        180.0,
        linear_color_stop(toward(0xffd890, ground, shown), 0.0),
        linear_color_stop(toward(0xf2a55a, ground, shown), 1.0),
    );
    window.paint_quad(gpui::fill(cursor, gold).corner_radii(px(6.0 * scale)));
}

/// The first `drawn` share of a cubic stroke, `width` wide with round ends, sampled as short lines.
fn wing_stroke(
    points: &[(f32, f32); 4],
    drawn: f32,
    width: f32,
    at_point: &impl Fn((f32, f32)) -> Point<Pixels>,
) -> Option<gpui::Path> {
    const STEPS: usize = 24;
    let [p0, p1, p2, p3] = *points;
    let along = |s: f32| {
        let r = 1.0 - s;
        let (a, b, c, d) = (r * r * r, 3.0 * r * r * s, 3.0 * r * s * s, s * s * s);
        (a * p0.0 + b * p1.0 + c * p2.0 + d * p3.0, a * p0.1 + b * p1.1 + c * p2.1 + d * p3.1)
    };
    let mut path = PathBuilder::stroke(px(width)).with_style(gpui::PathStyle::Stroke(gpui::StrokeOptions {
        line_width: width,
        line_cap: gpui::LineCap::Round,
        line_join: gpui::LineJoin::Round,
        ..Default::default()
    }));
    path.move_to(at_point(p0));
    let steps = ((STEPS as f32 * drawn).ceil() as usize).max(1);
    for step in 1..=steps {
        path.line_to(at_point(along(drawn * step as f32 / steps as f32)));
    }
    path.build().ok()
}

/// `color` `shown` of the way from the `ground`'s.
fn toward(color: u32, ground: u32, shown: f32) -> Hsla {
    let channel = |at: u32| {
        let (c, g) = ((color >> at & 0xff) as f32, (ground >> at & 0xff) as f32);
        (g + (c - g) * shown).round() as u32
    };
    rgb(channel(16) << 16 | channel(8) << 8 | channel(0)).into()
}

fn with_alpha(color: Hsla, alpha: f32) -> Hsla {
    Hsla { a: color.a * alpha, ..color }
}

#[cfg(all(test, feature = "test-support"))]
mod tests {
    use std::{cell::Cell, rc::Rc};

    use gpui::{Entity, TestApp, TestAppWindow};

    use super::*;

    /// A stand-in for a piece of the workspace, cached as they are: counts its draws.
    struct Piece(Rc<Cell<usize>>);

    impl Render for Piece {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.0.set(self.0.get() + 1);
            div().size_full()
        }
    }

    /// A stand-in for the workspace: its piece, with the opening drawn over it as the workspace draws it.
    struct Under {
        piece: Entity<Piece>,
        launch: Entity<Launch>,
    }

    impl Render for Under {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.piece.clone().cached(gpui::StyleRefinement::default().size_full())).child(self.launch.clone())
        }
    }

    fn open(app: &mut TestApp, plays: bool, drawn: Rc<Cell<usize>>) -> TestAppWindow<Under> {
        if plays {
            app.update(play_in_next_window);
        }
        let mut window = app.open_window(move |_, cx| Under { piece: cx.new(|_| Piece(drawn)), launch: cx.new(Launch::new) });
        window.update(|_, window, _| window.activate_window());
        window.draw();
        window
    }

    fn done(window: &TestAppWindow<Under>) -> bool {
        window.read(|under, cx| under.launch.read(cx).done)
    }

    fn wait(app: &TestApp, ms: u64) {
        for _ in 0..ms / 10 {
            app.advance_clock(Duration::from_millis(10));
            app.run_until_parked();
        }
    }

    /// The opening steps its own view: the workspace's pieces under it don't draw again for its frames, and it ends.
    #[test]
    fn the_opening_plays_without_drawing_the_window_under_it() {
        let mut app = TestApp::new();
        let drawn = Rc::new(Cell::new(0));
        let window = open(&mut app, true, drawn.clone());
        let before = drawn.get();
        wait(&app, 500);
        assert!(!done(&window), "still playing half a second in");
        wait(&app, LENGTH.as_millis() as u64);
        assert!(done(&window), "done after its length");
        assert_eq!(drawn.get(), before, "a piece under it drew again for a frame of the opening");
    }

    /// Only the window the launch asked for plays it: a window opened later, or a test's, shows at once.
    #[test]
    fn only_the_launch_window_plays_the_opening() {
        let mut app = TestApp::new();
        let first = open(&mut app, true, Rc::default());
        let second = open(&mut app, false, Rc::default());
        assert!(!done(&first) && done(&second));
    }
}

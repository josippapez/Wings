//! What moves when a tab's panes change: a pane that splits off, the panes a closed pane's room goes to, and the panes
//! a zoom or its undoing resizes come in with the rise of a page's new item (`motion::rise_frame`) instead of jumping.
//! Each fades in and rises a few points: its card in the main column's piece, which draws for the steps as the tab
//! switch's fade does, and its terminal in a view of its own (`Rise`), since the terminal draws in the window's layer
//! over the card, where the card's fade doesn't reach, and a step of it then draws that view alone. Sizes aren't
//! animated, so a shell is resized once, when the layout changes. Reduce motion keeps the fade alone.

use std::{collections::HashMap, time::{Duration, Instant}};

use gpui::{
    AnyElement, App, Context, ElementId, Entity, IntoElement, Render, StyleRefinement, Window, div, prelude::*, px,
};

use crate::{
    terminal_view::TerminalView,
    ui::motion::{self, RISE},
};

use super::{Active, Workspace};

/// Where a pane that was on screen before starts: it only resizes, so it dips rather than fades in from nothing.
pub(super) const RESIZED: f32 = 0.6;
/// Kept a little past the tween, which starts when the pane is first drawn.
const SLACK: Duration = Duration::from_millis(50);

#[derive(Default)]
pub(super) struct PaneMotion {
    count: u64,
    entering: HashMap<usize, Entering>,
}

struct Entering {
    number: u64,
    /// The opacity it starts at.
    floor: f32,
    at: Instant,
    /// The terminal's view, when the pane has one.
    terminal: Option<Entity<Rise>>,
}

/// A pane's terminal fading in, in a view of its own so a step draws it alone.
pub(super) struct Rise {
    terminal: Entity<TerminalView>,
    pane: usize,
    number: u64,
    floor: f32,
}

impl Render for Rise {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (pane, floor) = (self.pane, self.floor);
        motion::tween(
            div()
                .size_full()
                .child(self.terminal.clone().cached(StyleRefinement::default().size_full())),
            ElementId::NamedInteger("pane-terminal-in".into(), self.number),
            RISE,
            move |terminal, t, _| {
                let opacity = floor + (1.0 - floor) * motion::rise_frame(t, false).0;
                motion::note(|| format!("pane-terminal:{pane}"), opacity, 0.0);
                terminal.opacity(opacity)
            },
        )
    }
}

impl Workspace {
    /// `panes` of the tab on screen are about to be drawn in a new place or size: each comes in from the opacity it is
    /// given.
    pub(super) fn begin_pane_enter(&mut self, panes: &[(usize, f32)], cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        self.pane_motion
            .entering
            .retain(|_, entering| now.saturating_duration_since(entering.at) < RISE + SLACK);
        for &(pane, floor) in panes {
            self.pane_motion.count += 1;
            let number = self.pane_motion.count;
            let terminal = self
                .panes
                .get(&pane)
                .and_then(|pane| pane.view.as_ref().ok())
                .cloned()
                .map(|terminal| cx.new(|_| Rise { terminal, pane, number, floor }));
            self.pane_motion.entering.insert(pane, Entering { number, floor, at: now, terminal });
        }
    }

    /// The panes of the tab on screen but `except`, which resize.
    pub(super) fn others_resized(&self, except: usize) -> Vec<(usize, f32)> {
        let Active::Terminal(id) = self.shown.active else {
            return Vec::new();
        };
        self.panes(id)
            .map(|(panes, _)| panes.into_iter().filter(|pane| *pane != except).map(|pane| (pane, RESIZED)).collect())
            .unwrap_or_default()
    }

    /// A zoom ended: the pane that filled the tab resizes, and the panes it covered come in from nothing.
    pub(super) fn begin_unzoom_enter(&mut self, zoomed: usize, cx: &mut Context<Self>) {
        let mut panes = self.others_resized(zoomed);
        panes.iter_mut().for_each(|(_, floor)| *floor = 0.0);
        panes.push((zoomed, RESIZED));
        self.begin_pane_enter(&panes, cx);
    }

    /// What `pane` is drawn in while it comes in: its entry, unless it is over.
    fn entering(&self, pane: usize, cx: &App) -> Option<&Entering> {
        let now = cx.background_executor().now();
        self.pane_motion
            .entering
            .get(&pane)
            .filter(|entering| now.saturating_duration_since(entering.at) < RISE + SLACK)
    }

    /// `card`, the pane's, rising in while the pane comes in.
    pub(super) fn rise_in(&self, pane: usize, card: AnyElement, cx: &App) -> AnyElement {
        let Some(&Entering { number, floor, .. }) = self.entering(pane, cx) else {
            return card;
        };
        motion::tween(
            div().relative().flex().size_full().min_w_0().min_h_0().child(card),
            ElementId::NamedInteger(format!("pane-card-in-{pane}").into(), number),
            RISE,
            move |card, t, reduced| {
                let (eased, offset) = motion::rise_frame(t, reduced);
                let opacity = floor + (1.0 - floor) * eased;
                motion::note(|| format!("pane-card:{pane}"), opacity, offset);
                card.opacity(opacity).top(px(offset))
            },
        )
        .into_any_element()
    }

    /// The view that draws `pane`'s terminal while it comes in.
    pub(super) fn rising_terminal(&self, pane: usize, cx: &App) -> Option<Entity<Rise>> {
        self.entering(pane, cx)?.terminal.clone()
    }

    /// The pane is gone: nothing of it comes in.
    pub(super) fn end_pane_enter(&mut self, pane: usize) {
        self.pane_motion.entering.remove(&pane);
    }
}

#[cfg(all(test, feature = "test-support"))]
mod tests {
    use gpui::{TestApp, TestAppWindow};

    use super::*;
    use crate::{layout::Dir, workspace::tests::open_config};

    /// A window with one pane, after the opening's motion is over.
    fn one_pane() -> (TestApp, TestAppWindow<Workspace>) {
        let (app, mut window) = open_config(|_| {});
        pass(&app, &mut window, 500);
        (app, window)
    }

    /// Lets `ms` pass, with the frame that comes after it.
    fn pass(app: &TestApp, window: &mut TestAppWindow<Workspace>, ms: u64) {
        app.advance_clock(Duration::from_millis(ms));
        app.run_until_parked();
        window.update(|_, window, cx| {
            window.simulate_next_frame(cx);
        });
        app.run_until_parked();
        window.draw();
    }

    fn split(window: &mut TestAppWindow<Workspace>) -> (usize, usize) {
        let first = window.read(|w, _| w.focused_pane().unwrap());
        window.update(|w, window, cx| w.split(Dir::Row, window, cx));
        window.draw();
        (first, window.read(|w, _| w.focused_pane().unwrap()))
    }

    fn piece_draws(window: &TestAppWindow<Workspace>) -> (usize, usize, usize) {
        window.read(|w, cx| {
            let parts = w.parts.as_ref().expect("the pieces");
            (parts.sidebar.read(cx).drawn, parts.title_bar.read(cx).drawn, parts.main.read(cx).drawn)
        })
    }

    /// The card's opacity and rise, and the terminal's opacity, as last drawn.
    fn drawn(pane: usize) -> (Option<(f32, f32)>, Option<f32>) {
        (
            motion::noted(&format!("pane-card:{pane}")),
            motion::noted(&format!("pane-terminal:{pane}")).map(|(opacity, _)| opacity),
        )
    }

    #[test]
    fn a_new_split_fades_and_rises_in_and_the_pane_beside_it_stays_as_it_is() {
        let (app, mut window) = one_pane();
        motion::forget_noted();
        let (first, new) = split(&mut window);
        let (card, terminal) = drawn(new);
        let (opacity, offset) = card.expect("the new pane comes in");
        assert!(opacity < 0.05 && offset > 7.0, "it starts clear and below its place: {opacity} {offset}");
        assert!(terminal.expect("its terminal comes in") < 0.05);
        assert_eq!(drawn(first), (None, None), "the pane it split off is untouched");
        pass(&app, &mut window, 80);
        let (card, terminal) = drawn(new);
        let (opacity, offset) = card.unwrap();
        assert!(opacity > 0.2 && opacity < 0.98 && offset > 0.0 && offset < 7.0, "partway: {opacity} {offset}");
        assert!((terminal.unwrap() - opacity).abs() < 0.1, "the terminal goes with its card");
        // A frame at a time, as the screen delivers them, so the last one is drawn with the tween over.
        for _ in 0..8 {
            pass(&app, &mut window, 40);
        }
        assert_eq!(drawn(new), (Some((1.0, 0.0)), Some(1.0)), "in its place");
        let done = piece_draws(&window);
        for _ in 0..5 {
            pass(&app, &mut window, 50);
        }
        assert_eq!(piece_draws(&window), done, "no more frames once it is in");
    }

    #[test]
    fn closing_a_pane_dips_the_pane_that_takes_its_room_and_zooming_dips_the_zoomed_one() {
        let (app, mut window) = one_pane();
        let (first, new) = split(&mut window);
        pass(&app, &mut window, 400);
        motion::forget_noted();
        window.update(|w, window, cx| w.close_pane(new, window, cx));
        window.draw();
        let (opacity, _) = drawn(first).0.expect("the pane left comes back into the room");
        assert!((opacity - RESIZED).abs() < 0.05, "from a dip, not from nothing: {opacity}");
        assert_eq!(drawn(new), (None, None), "the closed pane doesn't come in");
        pass(&app, &mut window, 400);

        let (first, new) = split(&mut window);
        pass(&app, &mut window, 400);
        motion::forget_noted();
        window.update(|w, window, cx| w.toggle_zoom(new, window, cx));
        window.draw();
        let (opacity, _) = drawn(new).0.expect("the zoomed pane fills the tab");
        assert!((opacity - RESIZED).abs() < 0.05, "{opacity}");
        assert_eq!(drawn(first), (None, None), "the pane it covers isn't drawn");
        pass(&app, &mut window, 400);

        motion::forget_noted();
        window.update(|w, window, cx| w.toggle_zoom(new, window, cx));
        window.draw();
        assert!((drawn(new).0.unwrap().0 - RESIZED).abs() < 0.05, "it gives the room back");
        let (opacity, offset) = drawn(first).0.expect("the covered pane comes back");
        assert!(opacity < 0.05 && offset > 7.0, "from nothing: {opacity} {offset}");
    }

    #[test]
    fn under_reduce_motion_a_pane_only_fades_in() {
        let (mut app, mut window) = one_pane();
        app.update(|cx| cx.set_reduce_motion(true));
        motion::forget_noted();
        let (_, new) = split(&mut window);
        assert_eq!(drawn(new).0.map(|(_, offset)| offset), Some(0.0), "no rise");
        pass(&app, &mut window, 80);
        let (card, terminal) = drawn(new);
        let (opacity, offset) = card.unwrap();
        assert!(opacity > 0.2 && opacity < 0.98 && offset == 0.0, "{opacity} {offset}");
        assert!(terminal.unwrap() > 0.2 && terminal.unwrap() < 0.98);
    }
}

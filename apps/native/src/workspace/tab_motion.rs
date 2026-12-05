//! What moves when a tab or a project is switched: the highlight of the tab shown slides from the tab that was shown to
//! the one that is, and the main column fades in. Neither draws the workspace: the slide draws the title bar's piece and
//! the fade the main column's, each asking for frames only while it runs (`window.request_animation_frame`), and the
//! sidebar's piece is never drawn for a step. Reduce motion drops both, as the desktop does.
//!
//! A tab opened comes into the strip, fading in and rising a little, and a tab closed leaves it, fading and closing the
//! room it took, while the highlight slides to the tab that is shown after it. Both are told by comparing the strip with
//! the one drawn before it. Reduce motion keeps the fades and drops the rise and the closing room.

use std::{collections::HashMap, time::{Duration, Instant}};

use gpui::{
    AnyElement, Context, Div, ElementId, FontWeight, IntoElement, SharedString, Stateful, Styled, Window, div,
    prelude::*, px, rgb,
};

use crate::{
    icons::{Icon, icon},
    theme,
    ui::{
        self,
        motion::{self, Transition},
    },
};

use super::{Active, Workspace, tabs::raised, title_bar::TITLE_BAR_HEIGHT};

/// The highlight's slide from one tab to the next.
const SLIDE: Duration = Duration::from_millis(180);
/// The main column coming in.
const FADE: Duration = Duration::from_millis(120);
/// A tab's height, which the highlight has too.
const TAB_HEIGHT: f32 = 28.0;
/// A tab coming into the strip, and how far below its place it starts.
const TAB_IN: Duration = Duration::from_millis(180);
const TAB_RISE: f32 = 4.0;
/// A tab leaving it, and the gap between tabs that the room it leaves takes with it.
const TAB_OUT: Duration = Duration::from_millis(150);
const TAB_GAP: f32 = 4.0;
/// Kept a little past the tween, which starts when the strip is first drawn with the change.
const SLACK: Duration = Duration::from_millis(50);

/// The highlight on its way from where it was.
struct Slide {
    /// Where the highlight started, as the left edge and width in the strip's content, which a scroll doesn't change.
    from: (f32, f32),
    /// 0 to 1 over `SLIDE`, eased.
    progress: Transition,
    started: Instant,
}

#[derive(Default)]
pub(super) struct TabMotion {
    slide: Option<Slide>,
    /// How many times the main column was told to fade in, so each one starts over.
    fade: u64,
    /// The highlight is drawn this frame, so the tab shown leaves the raised look to it.
    pub(super) highlighted: bool,
    /// The strip as last drawn, with each tab's name; none while the tabs are another project's.
    known: Option<Vec<(Active, SharedString)>>,
    count: u64,
    /// The tabs that came in, by when the strip with them was drawn, and the ones that left.
    entering: HashMap<Active, (u64, Instant)>,
    leaving: Vec<Leaving>,
}

/// A closed tab on its way out of the strip, as it was last drawn.
struct Leaving {
    tab: Active,
    number: u64,
    /// Where it was among the tabs that stayed.
    index: usize,
    width: f32,
    label: SharedString,
    glyph: Option<Icon>,
    at: Instant,
}

impl Workspace {
    /// The left edge and width of `tab` in the strip's content, from where it was last drawn, if it is in the strip.
    fn tab_span(&self, tab: super::Active) -> Option<(f32, f32)> {
        self.tabs().contains(&tab).then(|| self.laid_span(tab)).flatten()
    }

    /// The same, wherever it was last drawn: a tab just closed is still where it left the strip.
    fn laid_span(&self, tab: super::Active) -> Option<(f32, f32)> {
        let laid = self.tab_drags.laid_at(tab)?;
        let strip = self.tab_scroll.bounds();
        let offset = self.tab_scroll.offset();
        Some((
            f32::from(laid.left() - strip.left() - offset.x),
            f32::from(laid.size.width),
        ))
    }

    /// A tab is about to be shown: the highlight starts from where it is now, drawing the tab shown now when it isn't
    /// moving, and the main column fades in.
    pub(super) fn begin_tab_motion(&mut self, cx: &mut Context<Self>) {
        self.begin_fade(cx);
        let now = cx.background_executor().now();
        if motion::reduced(cx) || self.loose_page().is_some() {
            self.tab_motion.slide = None;
            return;
        }
        let Some(span) = self.laid_span(self.shown.active) else {
            self.tab_motion.slide = None;
            return;
        };
        // A slide that hasn't ended: from where the highlight is, not from the tab it was heading for.
        let from = self.tab_motion.slide_at(now, span).unwrap_or(span);
        self.tab_motion.slide = Some(Slide {
            from,
            progress: Transition::at(0.0, now).retarget(1.0, SLIDE, motion::EASE_OUT_SOFT, now),
            started: now,
        });
    }

    /// The highlight stays where the tab shown draws it, with no slide to it.
    pub(super) fn clear_tab_slide(&mut self) {
        self.tab_motion.slide = None;
        // Another project's tabs are no tabs coming or going.
        self.tab_motion.known = None;
        self.tab_motion.entering.clear();
        self.tab_motion.leaving.clear();
    }

    /// The strip is about to be drawn with `tabs`: the ones it didn't have before come in, and the ones it no longer has
    /// leave.
    pub(super) fn track_tabs(&mut self, tabs: Vec<(Active, SharedString)>, cx: &gpui::App) {
        let now = cx.background_executor().now();
        let span = TAB_IN.max(TAB_OUT) + SLACK;
        let motion = &mut self.tab_motion;
        motion.entering.retain(|_, (_, at)| now.saturating_duration_since(*at) < span);
        motion.leaving.retain(|leaving| now.saturating_duration_since(leaving.at) < span);
        if let Some(known) = motion.known.take() {
            for (tab, _) in tabs.iter().filter(|(tab, _)| !known.iter().any(|(old, _)| old == tab)) {
                motion.count += 1;
                motion.entering.insert(*tab, (motion.count, now));
            }
            for (at, (tab, label)) in known.iter().enumerate() {
                if tabs.iter().any(|(now, _)| now == tab) {
                    continue;
                }
                let Some(laid) = self.tab_drags.laid_at(*tab) else {
                    continue;
                };
                motion.count += 1;
                motion.leaving.push(Leaving {
                    tab: *tab,
                    number: motion.count,
                    index: known[..at].iter().filter(|(before, _)| tabs.iter().any(|(now, _)| now == before)).count(),
                    width: f32::from(laid.size.width),
                    label: label.clone(),
                    glyph: match tab {
                        Active::Terminal(_) => Some(Icon::Terminal),
                        Active::Project => Some(Icon::FileText),
                        Active::Issues => Some(Icon::List),
                        Active::Plugin(_) => None,
                    },
                    at: now,
                });
            }
        }
        motion.known = Some(tabs);
    }

    /// `tab`, rising into the strip while it is new.
    pub(super) fn tab_in(&self, active: Active, tab: Stateful<Div>, cx: &gpui::App) -> AnyElement {
        let now = cx.background_executor().now();
        let Some(&(number, _)) = self
            .tab_motion
            .entering
            .get(&active)
            .filter(|(_, at)| now.saturating_duration_since(*at) < TAB_IN + SLACK)
        else {
            return tab.into_any_element();
        };
        motion::tween(tab, ElementId::NamedInteger("tab-in".into(), number), TAB_IN, move |tab, t, reduced| {
            let (opacity, offset) = motion::rise_frame(t, reduced);
            let offset = offset * TAB_RISE / motion::SLIDE_IN;
            motion::note(|| format!("tab-in:{active:?}"), opacity, offset);
            tab.opacity(opacity).top(px(offset))
        })
        .into_any_element()
    }

    /// The tabs that closed, each with the place in the strip it leaves from: fading as it was, with the room it took
    /// closing around it.
    pub(super) fn tab_ghosts(&self, cx: &gpui::App) -> Vec<(usize, AnyElement)> {
        let now = cx.background_executor().now();
        self.tab_motion
            .leaving
            .iter()
            .filter(|leaving| now.saturating_duration_since(leaving.at) < TAB_OUT + SLACK)
            .map(|leaving| {
                let Leaving { tab, number, width, glyph, .. } = *leaving;
                let muted = theme::muted_foreground();
                let pill = div()
                    .w(px(width))
                    .h_full()
                    .flex()
                    .items_center()
                    .gap(px(7.0))
                    .pl(px(12.0))
                    .pr(px(28.0))
                    .text_size(px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(muted))
                    .children(glyph.map(|glyph| icon(glyph, 14.0, muted)))
                    .child(div().min_w_0().truncate().child(leaving.label.clone()));
                let ghost = motion::tween(
                    div()
                        .flex_none()
                        .h(px(TAB_HEIGHT))
                        .overflow_hidden()
                        .rounded(px(super::tabs::TAB_RADIUS))
                        .child(pill),
                    ElementId::NamedInteger("tab-out".into(), number),
                    TAB_OUT,
                    move |ghost, t, reduced| {
                        let opacity = motion::exit_frame(t, reduced).opacity;
                        // Reduce motion keeps the room until the tab is gone.
                        let share = if reduced { 1.0 } else { opacity };
                        motion::note(|| format!("tab-out:{tab:?}"), opacity, share);
                        ghost.w(px(width * share)).mr(px(-TAB_GAP * (1.0 - share))).opacity(opacity)
                    },
                );
                (leaving.index, ghost.into_any_element())
            })
            .collect()
    }

    /// The main column is about to show something else: it fades in.
    pub(super) fn begin_fade(&mut self, cx: &mut Context<Self>) {
        if !motion::reduced(cx) {
            self.tab_motion.fade += 1;
        }
    }

    /// The highlight, over the tab shown, while it slides there from the tab shown before. Nothing once it is there, and
    /// nothing when the tab it comes from or goes to isn't in the strip, where the tab shown draws its own look.
    pub(super) fn tab_highlight(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.tab_motion.highlighted = false;
        let now = cx.background_executor().now();
        let slide = self.tab_motion.slide.as_ref()?;
        if now.saturating_duration_since(slide.started) >= SLIDE || self.loose_page().is_some() {
            return None;
        }
        let to = self.tab_span(self.shown.active)?;
        let (left, width) = slide.at(now, to);
        window.request_animation_frame();
        self.tab_motion.highlighted = true;
        let highlight = raised(div().absolute())
            .top(px((TITLE_BAR_HEIGHT - TAB_HEIGHT) / 2.0))
            .left(px(left))
            .w(px(width))
            .h(px(TAB_HEIGHT))
            .rounded(px(super::tabs::TAB_RADIUS))
            .border_1()
            .children(ui::spot(|| "tab-highlight".into()));
        Some(highlight.into_any_element())
    }

    /// `column` fading in over `FADE` from the last switch, as the tab or project changed under it. Just `column` before
    /// the first one, and under Reduce motion.
    pub(super) fn fade_in(&self, column: gpui::Div, cx: &gpui::App) -> AnyElement {
        if self.tab_motion.fade == 0 || motion::reduced(cx) {
            return column.into_any_element();
        }
        motion::tween(
            column,
            ElementId::NamedInteger("main-fade".into(), self.tab_motion.fade),
            FADE,
            |column, t, _| column.opacity(motion::cubic_bezier(motion::EASE_OUT_SOFT)(t)),
        )
        .into_any_element()
    }
}

impl Slide {
    /// Where the highlight is at `now`, heading for `to`.
    fn at(&self, now: Instant, to: (f32, f32)) -> (f32, f32) {
        let p = self.progress.value(now);
        (
            self.from.0 + (to.0 - self.from.0) * p,
            self.from.1 + (to.1 - self.from.1) * p,
        )
    }
}

impl TabMotion {
    /// Where the highlight is now if it is still sliding to `to`.
    fn slide_at(&self, now: Instant, to: (f32, f32)) -> Option<(f32, f32)> {
        let slide = self.slide.as_ref()?;
        (now.saturating_duration_since(slide.started) < SLIDE).then(|| slide.at(now, to))
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use gpui::{TestApp, TestAppWindow};

    use super::*;
    use crate::workspace::{Active, tests::{open_config, press}};

    fn three_tabs() -> (TestApp, TestAppWindow<Workspace>) {
        let (app, mut window) = open_config(|_| {});
        press(&mut window, "t");
        press(&mut window, "t");
        // The slides of opening them are over.
        pass(&app, &mut window, 500);
        (app, window)
    }

    /// Lets `ms` pass, with the frame that comes after it.
    fn pass(app: &TestApp, window: &mut TestAppWindow<Workspace>, ms: u64) {
        app.advance_clock(Duration::from_millis(ms));
        app.run_until_parked();
        // The frame the screen would deliver: what asked for one draws again.
        window.update(|_, window, cx| {
            window.simulate_next_frame(cx);
        });
        app.run_until_parked();
        window.draw();
    }

    fn piece_draws(window: &TestAppWindow<Workspace>) -> (usize, usize, usize) {
        window.read(|w, cx| {
            let parts = w.parts.as_ref().expect("the pieces");
            (parts.sidebar.read(cx).drawn, parts.title_bar.read(cx).drawn, parts.main.read(cx).drawn)
        })
    }

    /// Where the tab was last drawn, from the left edge of the window.
    fn tab_left(window: &TestAppWindow<Workspace>, tab: Active) -> f32 {
        window.read(|w, _| f32::from(w.tab_drags.laid_at(tab).expect("the tab was drawn").left()))
    }

    fn highlight_left() -> Option<f32> {
        ui::spot_at("tab-highlight").map(|bounds| f32::from(bounds.left()))
    }

    #[test]
    fn the_highlight_slides_from_the_tab_that_was_shown_to_the_one_that_is() {
        let (app, mut window) = three_tabs();
        let tabs = window.read(|w, _| w.tabs());
        let (first, last) = (tabs[0], tabs[2]);
        assert_eq!(window.read(|w, _| w.active()), last);
        let (from, to) = (tab_left(&window, last), tab_left(&window, first));
        assert!(to < from, "the first tab is left of the last");
        ui::forget_spots();
        window.update(|w, window, cx| w.show(first, window, cx));
        window.draw();
        let start = highlight_left().expect("the highlight is drawn as the tab is switched");
        // The border: what is spotted is inside it.
        assert!((start - 1.0 - from).abs() < 1.0, "it starts on the tab that was shown: {start} for {from}");
        pass(&app, &mut window, 90);
        let part = highlight_left().expect("still sliding");
        assert!(part < from - 1.0 && part > to + 1.0, "partway between {from} and {to}: {part}");
        pass(&app, &mut window, 200);
        ui::forget_spots();
        pass(&app, &mut window, 20);
        assert_eq!(highlight_left(), None, "gone once it is there");
        let raised = window.read(|w, _| !w.tab_motion.highlighted);
        assert!(raised, "the tab shown draws its own look again");
    }

    #[test]
    fn the_highlight_ends_on_the_tab_it_slid_to() {
        let (app, mut window) = three_tabs();
        let first = window.read(|w, _| w.tabs()[0]);
        window.update(|w, window, cx| w.show(first, window, cx));
        window.draw();
        // The last frame of the slide, drawn just before its time is up.
        pass(&app, &mut window, 175);
        let end = highlight_left().expect("still drawn");
        let to = tab_left(&window, first);
        assert!((end - 1.0 - to).abs() < 3.0, "{end} against {to}");
    }

    #[test]
    fn a_slide_asks_for_frames_only_while_it_runs_and_draws_only_the_title_bar_and_the_main_column() {
        let (app, mut window) = three_tabs();
        let first = window.read(|w, _| w.tabs()[0]);
        pass(&app, &mut window, 500);
        window.update(|w, window, cx| w.show(first, window, cx));
        window.draw();
        let before = piece_draws(&window);
        for _ in 0..6 {
            pass(&app, &mut window, 30);
        }
        let during = piece_draws(&window);
        assert!(during.1 > before.1, "the title bar draws the slide: {before:?} {during:?}");
        assert!(during.2 > before.2, "the main column draws the fade: {before:?} {during:?}");
        assert_eq!(during.0, before.0, "the sidebar draws nothing for a step: {before:?} {during:?}");
        pass(&app, &mut window, 100);
        let done = piece_draws(&window);
        for _ in 0..5 {
            pass(&app, &mut window, 50);
        }
        assert_eq!(piece_draws(&window), done, "no more frames once the slide and the fade are over");
    }

    #[test]
    fn a_switch_back_before_the_slide_ends_starts_from_where_the_highlight_is() {
        let (app, mut window) = three_tabs();
        let tabs = window.read(|w, _| w.tabs());
        window.update(|w, window, cx| w.show(tabs[0], window, cx));
        window.draw();
        pass(&app, &mut window, 60);
        let midway = highlight_left().expect("sliding");
        window.update(|w, window, cx| w.show(tabs[2], window, cx));
        window.draw();
        let again = highlight_left().expect("sliding again");
        assert!((again - midway).abs() < 8.0, "no jump to an edge: {midway} then {again}");
    }

    #[test]
    fn a_project_switch_fades_the_main_column_in_without_sliding_the_highlight() {
        let (_app, mut window) = open_config(|_| {});
        window.draw();
        let other = std::env::temp_dir().join(format!("wings-fade-{}", std::process::id()));
        std::fs::create_dir_all(&other).unwrap();
        let before = window.read(|w, _| w.tab_motion.fade);
        window.update(|w, window, cx| w.switch_project(other.clone(), window, cx));
        window.draw();
        assert!(window.read(|w, _| w.tab_motion.fade) > before, "the column fades in");
        assert!(window.read(|w, _| w.tab_motion.slide.is_none()), "no tab of the other project to slide from");
        std::fs::remove_dir_all(other).unwrap();
    }

    #[test]
    fn under_reduce_motion_a_switch_neither_slides_nor_fades() {
        let (mut app, mut window) = three_tabs();
        app.update(|cx| cx.set_reduce_motion(true));
        let first = window.read(|w, _| w.tabs()[0]);
        let before = window.read(|w, _| w.tab_motion.fade);
        ui::forget_spots();
        window.update(|w, window, cx| w.show(first, window, cx));
        window.draw();
        assert_eq!(highlight_left(), None, "no highlight");
        window.read(|w, _| {
            assert!(w.tab_motion.slide.is_none());
            assert_eq!(w.tab_motion.fade, before);
        });
        let done = piece_draws(&window);
        pass(&app, &mut window, 60);
        assert_eq!(piece_draws(&window), done, "nothing asks for a frame");
    }

    /// The opacity the tween `name` last drew.
    fn drawn(name: &str) -> Option<f32> {
        motion::noted(name).map(|(opacity, _)| opacity)
    }

    #[test]
    fn a_new_tab_fades_and_rises_into_the_strip_and_the_frames_stop_once_it_is_there() {
        let (app, mut window) = three_tabs();
        motion::forget_noted();
        press(&mut window, "t");
        window.draw();
        let new = window.read(|w, _| w.active());
        let name = format!("tab-in:{new:?}");
        let (opacity, offset) = motion::noted(&name).expect("the new tab comes in");
        assert!(opacity < 0.05 && offset > 3.0, "it starts clear and below its place: {opacity} {offset}");
        for old in &window.read(|w, _| w.tabs())[..3] {
            assert_eq!(motion::noted(&format!("tab-in:{old:?}")), None, "the others stay as they are");
        }
        pass(&app, &mut window, 80);
        let (opacity, offset) = motion::noted(&name).unwrap();
        assert!(opacity > 0.2 && opacity < 0.98 && offset > 0.0 && offset < 3.9, "partway: {opacity} {offset}");
        for _ in 0..8 {
            pass(&app, &mut window, 40);
        }
        assert_eq!(motion::noted(&name).unwrap(), (1.0, 0.0), "in its place");
        let done = piece_draws(&window);
        for _ in 0..5 {
            pass(&app, &mut window, 50);
        }
        assert_eq!(piece_draws(&window), done, "no more frames once it is in");
    }

    #[test]
    fn a_closed_tab_fades_and_closes_its_room_while_the_highlight_slides_to_the_tab_shown_next() {
        let (app, mut window) = three_tabs();
        let tabs = window.read(|w, _| w.tabs());
        let (closed, next) = (tabs[2], tabs[1]);
        let (from, to) = (tab_left(&window, closed), tab_left(&window, next));
        motion::forget_noted();
        ui::forget_spots();
        window.update(|w, window, cx| w.close_tab_of(closed, window, cx));
        window.draw();
        assert_eq!(window.read(|w, _| w.active()), next);
        let name = format!("tab-out:{closed:?}");
        let (opacity, room) = motion::noted(&name).expect("the closed tab leaves");
        assert!(opacity > 0.95 && room > 0.95, "it starts as it was: {opacity} {room}");
        let start = highlight_left().expect("the highlight starts on the closed tab");
        assert!((start - 1.0 - from).abs() < 1.0, "{start} for {from}");
        pass(&app, &mut window, 60);
        let (opacity, room) = motion::noted(&name).unwrap();
        assert!(opacity < 0.9 && opacity > 0.0 && room < 0.9, "partway out: {opacity} {room}");
        let part = highlight_left().expect("sliding");
        assert!(part < from - 1.0 && part > to + 1.0, "between {from} and {to}: {part}");
        pass(&app, &mut window, 300);
        ui::forget_spots();
        pass(&app, &mut window, 20);
        assert_eq!(highlight_left(), None, "the highlight is on the tab shown");
        let done = piece_draws(&window);
        for _ in 0..5 {
            pass(&app, &mut window, 50);
        }
        assert_eq!(piece_draws(&window), done, "no more frames once it is gone");
    }

    #[test]
    fn under_reduce_motion_tabs_only_fade_in_and_out() {
        let (mut app, mut window) = three_tabs();
        app.update(|cx| cx.set_reduce_motion(true));
        let tabs = window.read(|w, _| w.tabs());
        motion::forget_noted();
        press(&mut window, "t");
        window.draw();
        let new = window.read(|w, _| w.active());
        pass(&app, &mut window, 80);
        let (opacity, offset) = motion::noted(&format!("tab-in:{new:?}")).expect("it fades in");
        assert!(opacity > 0.2 && opacity < 0.98 && offset == 0.0, "{opacity} {offset}");
        pass(&app, &mut window, 300);
        window.update(|w, window, cx| w.close_tab_of(tabs[0], window, cx));
        window.draw();
        pass(&app, &mut window, 60);
        let (opacity, room) = motion::noted(&format!("tab-out:{:?}", tabs[0])).expect("it fades out");
        assert!(opacity < 0.9 && room == 1.0, "it keeps its room: {opacity} {room}");
    }

    #[test]
    fn a_project_switch_brings_no_tabs_in_or_out() {
        let (_app, mut window) = three_tabs();
        let other = std::env::temp_dir().join(format!("wings-strip-{}", std::process::id()));
        std::fs::create_dir_all(&other).unwrap();
        motion::forget_noted();
        window.update(|w, window, cx| w.switch_project(other.clone(), window, cx));
        window.draw();
        window.read(|w, _| {
            assert!(w.tab_motion.entering.is_empty() && w.tab_motion.leaving.is_empty());
        });
        std::fs::remove_dir_all(other).unwrap();
    }
}

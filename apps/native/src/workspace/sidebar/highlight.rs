//! The raised card of the current project (`project_sections::sidebar_rows`) sliding from the project that was current
//! to the one that is, as the tab strip's highlight does (`tab_motion`). While it slides, the card is drawn by a view of
//! its own, under the sidebar's piece, which asks for frames only while it runs: the sidebar's piece is drawn when the
//! slide starts and once when it ends, never for a step. The piece leaves the raised look to the view meanwhile. Reduce
//! motion drops the slide, as the tabs' does.

use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{
    AnyElement, App, Bounds, Context, IntoElement, Pixels, Render, Styled, WeakEntity, Window, canvas, div, prelude::*, px,
};

use crate::{
    theme,
    ui::{
        self,
        motion::{self, Transition},
    },
    workspace::{Workspace, parts::Piece},
};

/// The slide from one project's card to the next's: the tabs' length.
const SLIDE: Duration = Duration::from_millis(180);

/// Where a card is: its top in the project list's content, which a scroll doesn't change, and its left edge, width and
/// height in the window.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(in crate::workspace) struct Span {
    pub(in crate::workspace) top: f32,
    pub(in crate::workspace) height: f32,
    left: f32,
    width: f32,
}

struct Slide {
    from: Span,
    /// 0 to 1 over `SLIDE`, eased.
    progress: Transition,
    started: Instant,
    /// The slide's last step is drawn and the sidebar's piece was told to draw the raised look again: the next draw of
    /// the view drops the card, so the two never show a frame apart.
    finishing: bool,
}

/// What the card's slide knows, shared by the sidebar's piece (which says where the card is) and the view that draws it.
#[derive(Default)]
pub(in crate::workspace) struct Highlight {
    /// Where the card of the current project was last drawn.
    laid: Option<Span>,
    slide: Option<Slide>,
}

impl Highlight {
    /// The card was drawn in `bounds`, with the project list scrolled `offset` down (negative).
    fn lay(&mut self, bounds: Bounds<Pixels>, offset: f32) {
        self.laid = Some(Span {
            top: f32::from(bounds.top()) - offset,
            height: f32::from(bounds.size.height),
            left: f32::from(bounds.left()),
            width: f32::from(bounds.size.width),
        });
    }

    /// Where the card is at `now`: sliding to where it was drawn last, from where it was.
    pub(in crate::workspace) fn span(&self, now: Instant) -> Option<Span> {
        let to = self.laid?;
        let Some(slide) = &self.slide else {
            return Some(to);
        };
        let p = slide.progress.value(now);
        let at = |from: f32, to: f32| from + (to - from) * p;
        Some(Span {
            top: at(slide.from.top, to.top),
            height: at(slide.from.height, to.height),
            left: at(slide.from.left, to.left),
            width: at(slide.from.width, to.width),
        })
    }

    /// The card is on its way, so the sidebar's piece leaves it to the view.
    pub(in crate::workspace) fn hides(&self, now: Instant) -> bool {
        self.slide.as_ref().is_some_and(|slide| now.saturating_duration_since(slide.started) < SLIDE)
    }

    /// A project is about to be shown: the card starts from where it is now, which is where a slide that hasn't ended is.
    fn begin(&mut self, now: Instant) {
        let from = self.span(now);
        self.slide = from.map(|from| Slide {
            from,
            progress: Transition::at(0.0, now).retarget(1.0, SLIDE, motion::EASE_OUT_SOFT, now),
            started: now,
            finishing: false,
        });
    }
}

impl Workspace {
    /// The top-level project of the group `path` is in, as `current_project_group` has it.
    fn project_root(&self, path: &std::path::Path) -> Option<usize> {
        let at = self.projects.iter().position(|entry| entry.path == path)?;
        Some((0..=at).rev().find(|&at| !self.projects[at].child).unwrap_or(at))
    }

    /// `path` is about to become the current project: the card slides from where it is to where it will be, unless the
    /// card stays where it is (a worktree of the same project) or the sidebar isn't there to show it.
    pub(in crate::workspace) fn begin_card_slide(&mut self, path: &std::path::Path, cx: &mut Context<Self>) {
        let moving = self.project_root(&self.config.project) != self.project_root(path);
        if !moving || motion::reduced(cx) || !self.docked() || self.side.slide.running {
            self.side.highlight.borrow_mut().slide = None;
            return;
        }
        let now = cx.background_executor().now();
        self.side.highlight.borrow_mut().begin(now);
    }

    /// What tells where the current project's card is drawn, for the sidebar's piece to put in the card.
    pub(in crate::workspace) fn card_recorder(&self) -> Option<AnyElement> {
        if !self.docked() {
            return None;
        }
        let (highlight, scroll) = (self.side.highlight.clone(), self.side.scroll.clone());
        Some(
            canvas(
                move |bounds, _, _| highlight.borrow_mut().lay(bounds, f32::from(scroll.offset().y)),
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .into_any_element(),
        )
    }

    /// The card, while it slides from the project shown before to the one shown now: in the window, clipped to the
    /// project list, under the sidebar. Nothing once it is there.
    fn sidebar_highlight(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let now = cx.background_executor().now();
        let shown = self.docked() && !self.side.slide.running;
        let highlight = self.side.highlight.clone();
        let mut state = highlight.borrow_mut();
        let slide = state.slide.as_mut()?;
        if !shown {
            state.slide = None;
            return None;
        }
        let ended = now.saturating_duration_since(slide.started) >= SLIDE;
        if ended && slide.finishing {
            state.slide = None;
            return None;
        }
        if ended {
            // This frame still shows the card where it lands; the sidebar draws the raised look before the next one.
            slide.finishing = true;
            let this = cx.weak_entity();
            cx.defer(move |cx| {
                this.update(cx, |this, cx| this.notify_pieces(&[Piece::Sidebar], cx)).ok();
            });
        }
        window.request_animation_frame();
        let span = state.span(now)?;
        drop(state);
        let clip = self.side.scroll.bounds();
        let top = span.top + f32::from(self.side.scroll.offset().y);
        let card = crate::ui::material::project_card(div().absolute(), self.project_color(&self.config.project))
            .left(px(span.left) - clip.left())
            .top(px(top) - clip.top())
            .w(px(span.width))
            .h(px(span.height))
            .rounded(px(theme::RADIUS))
            .border_1()
            .children(ui::spot(|| "sidebar-highlight".into()));
        Some(
            div()
                .absolute()
                .left(clip.left())
                .top(clip.top())
                .w(clip.size.width)
                .h(clip.size.height)
                .overflow_hidden()
                .child(card)
                .into_any_element(),
        )
    }
}

/// The view that draws the sliding card (`Workspace::sidebar_highlight`), under the sidebar's piece. A view of its own so
/// a step draws it and the window's root, and none of the pieces.
pub(in crate::workspace) struct HighlightLayer {
    workspace: WeakEntity<Workspace>,
    /// How many times it drew a card, for tests of what draws again.
    #[cfg(test)]
    pub(in crate::workspace) drawn: usize,
}

impl HighlightLayer {
    pub(in crate::workspace) fn new(workspace: &gpui::Entity<Workspace>, _cx: &mut App) -> Self {
        Self {
            workspace: workspace.downgrade(),
            #[cfg(test)]
            drawn: 0,
        }
    }
}

impl Render for HighlightLayer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::ui::readout::render("sidebar-highlight");
        let card = self.workspace.update(cx, |workspace, cx| workspace.sidebar_highlight(window, cx)).ok().flatten();
        #[cfg(test)]
        {
            self.drawn += usize::from(card.is_some());
        }
        card.unwrap_or_else(|| div().absolute().into_any_element())
    }
}

pub(in crate::workspace) type Shared = Rc<RefCell<Highlight>>;

//! A `Split`'s fixed pane opening and closing: the docked column slides in from the right edge and fades as the
//! sidebars do (`SidebarSlide`), and a floating pane fades in a few points from its edge. What the pane held is kept
//! while it closes, so it goes the way it came instead of vanishing, and what is beside it follows the same share, so it
//! eases to its new width rather than jumping. Reduce motion keeps the fade alone.
use super::*;
use crate::ui::motion::SidebarSlide;

/// How far a floating pane is from its edge as it starts coming in, and ends going out.
const FLOAT_SLIDE: f32 = 24.0;

/// A split's pane as it moves: what it held, and how far along it is.
pub(super) struct SplitSlide {
    slide: SidebarSlide,
    at: Instant,
    open: bool,
    /// What the pane held in the last tree that had it open, and that tree.
    held: Rc<Vec<Node>>,
    held_tree: u64,
}

/// The pane in this render.
pub(super) struct Slid {
    /// The share of its width it takes, and the opacity it has.
    pub share: f32,
    pub fade: f32,
    /// What it held while it moves, which is what a closing pane draws.
    pub held: Rc<Vec<Node>>,
    /// Closed, and still on its way out.
    pub leaving: bool,
    /// When the move began, and how long it takes, while it does.
    pub started: Option<Instant>,
    pub duration: Duration,
}

impl Slid {
    /// `column`, which asks for the frames of the move and says it is moving, so a field's text in the window's layer keeps up.
    pub(super) fn frames(&self, column: gpui::Stateful<gpui::Div>, id: u64) -> AnyElement {
        let moving = crate::ui::motion::tween_from(
            column,
            ElementId::NamedInteger("page-split-slide".into(), id),
            self.started,
            self.duration,
            |column, _, _| column,
        );
        match self.leaving {
            true => crate::ui::motion::inert_out(crate::ui::motion::Phase::Out(id), moving),
            false => moving.into_any_element(),
        }
    }

    /// `frames` for the floating pane, which is as tall as what it holds rather than a column.
    pub(super) fn frames_of(&self, pane: gpui::Stateful<gpui::Div>) -> AnyElement {
        let moving = crate::ui::motion::tween_from(pane, ElementId::Name("page-split-float-slide".into()), self.started, self.duration, |pane, _, _| pane);
        match self.leaving {
            true => crate::ui::motion::inert_out(crate::ui::motion::Phase::Out(0), moving),
            false => moving.into_any_element(),
        }
    }

    /// How far a floating pane is from its edge.
    pub(super) fn offset(&self) -> f32 {
        FLOAT_SLIDE * (1.0 - self.share)
    }
}

impl PageView {
    /// Whether a floating pane of `nodes` has closed and is still on its way out, drawn from what it held: it is as much a
    /// floating pane as an open one (`floating`), so what moves in it stays in place and goes with it. A pane not yet drawn
    /// closed (its slide still says open) is on its way out too.
    pub(super) fn float_leaving(&self, nodes: &[Node], cx: &Context<Self>) -> bool {
        let now = cx.background_executor().now();
        let slides = self.split_slides.borrow();
        let leaving = |node: &Node| match node {
            Node::Split(split) if split.float && split.fixed_end && split.end.is_empty() => slides
                .get(&split.id)
                .is_some_and(|state| state.open || now.saturating_duration_since(state.at) < state.slide.duration()),
            _ => false,
        };
        fn any(nodes: &[Node], leaving: &dyn Fn(&Node) -> bool) -> bool {
            nodes.iter().any(|node| leaving(node) || node.parts().into_iter().any(|parts| any(parts, leaving)))
        }
        any(nodes, &leaving)
    }

    /// The fixed pane of split `id`, `open` or not now, holding `end`: where its move has got to. A pane seen for the
    /// first time doesn't move: a page that opens with its pane open shows it.
    pub(super) fn slide_split(&self, id: u64, open: bool, end: &[Node], cx: &mut Context<Self>) -> Slid {
        let now = cx.background_executor().now();
        let reduced = crate::ui::motion::reduced(cx);
        let mut all = self.split_slides.borrow_mut();
        let state = all.entry(id).or_insert_with(|| SplitSlide {
            slide: SidebarSlide::at(open, now),
            at: now,
            open,
            held: Rc::new(Vec::new()),
            held_tree: u64::MAX,
        });
        if state.open != open {
            state.slide = state.slide.toggle(open, reduced, now);
            state.at = now;
            state.open = open;
        }
        if open && !end.is_empty() && state.held_tree != self.trees {
            state.held = Rc::new(end.to_vec());
            state.held_tree = self.trees;
        }
        let duration = state.slide.duration();
        let moving = now.saturating_duration_since(state.at) < duration;
        let (share, fade) = state.slide.now(now);
        Slid {
            share,
            fade,
            held: state.held.clone(),
            leaving: !open && moving,
            started: moving.then_some(state.at),
            duration,
        }
    }
}

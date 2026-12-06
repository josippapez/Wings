//! A `Stack` with `exit: "fade"`: a child that leaves stays a moment as a ghost that fades out while its height eases to
//! nothing, one that arrives grows into its room, and one whose height changes eases to the new one, so the children
//! after it glide instead of jumping. Heights are measured in the frame (`measured`) and move by one-shot transitions,
//! which ask for frames only while they run. Reduce motion keeps none of it: heights change at once and a child goes.
use super::*;
use crate::ui::motion::{self, Transition};

/// How far a child's box reaches round it while it is clipped to move, so a shadow or a focus ring isn't cut off at rest.
const REACH: f32 = 12.0;
/// How long a child that left takes to go.
pub(crate) const EXIT: Duration = Duration::from_millis(180);

#[derive(Default)]
pub(super) struct StackMotion {
    /// The tree the children below were taken from.
    tree: u64,
    primed: bool,
    last: Vec<(u64, Node)>,
    ghosts: Vec<Ghost>,
    heights: HashMap<u64, Eased>,
}

struct Ghost {
    id: u64,
    node: Node,
    /// How tall it was when it left, when, and the child it followed, which it stays after.
    from: f32,
    at: Instant,
    after: Option<u64>,
}

/// A child's height as measured, and the height it is drawn at on its way there.
struct Eased {
    natural: f32,
    shown: Transition,
}

/// What a stack draws, in order.
enum Part {
    Child(usize, Option<Transition>),
    Ghost { id: u64, from: f32, at: Instant },
}

impl StackMotion {
    /// The children now, `reduced` or not, as the parts to draw: the children, each with the height it is drawn at, and the
    /// ghosts of those that left among them.
    fn plan(&mut self, children: &[Node], tree: u64, reduced: bool, now: Instant) -> Vec<Part> {
        let ids: Vec<Option<u64>> = children.iter().map(Node::id).collect();
        if self.tree != tree || !self.primed {
            let present: HashSet<u64> = ids.iter().flatten().copied().collect();
            if self.primed && !reduced {
                for (at, (id, node)) in self.last.iter().enumerate() {
                    if present.contains(id) || self.ghosts.iter().any(|ghost| ghost.id == *id) {
                        continue;
                    }
                    let Some(eased) = self.heights.get(id) else { continue };
                    let from = eased.shown.value(now);
                    if from < 1.0 {
                        continue;
                    }
                    let after = self.last[..at].iter().rev().map(|(id, _)| *id).find(|id| present.contains(id));
                    self.ghosts.push(Ghost { id: *id, node: node.clone(), from, at: now, after });
                }
                // One that came to be where a child is: the child, not its ghost.
                self.ghosts.retain(|ghost| !present.contains(&ghost.id));
                // Those that arrive grow into their room from nothing.
                let before: HashSet<u64> = self.last.iter().map(|(id, _)| *id).collect();
                for id in present.difference(&before) {
                    self.heights.insert(*id, Eased { natural: -1.0, shown: Transition::at(0.0, now) });
                }
            }
            self.last = children.iter().filter_map(|node| node.id().map(|id| (id, node.clone()))).collect();
            self.primed = true;
            self.tree = tree;
        }
        self.ghosts.retain(|ghost| now.saturating_duration_since(ghost.at) < EXIT);
        let ghosts: HashSet<u64> = self.ghosts.iter().map(|ghost| ghost.id).collect();
        self.heights.retain(|id, _| self.last.iter().any(|(last, _)| last == id) || ghosts.contains(id));
        let present: HashSet<u64> = ids.iter().flatten().copied().collect();
        let ghost = |ghost: &Ghost| Part::Ghost { id: ghost.id, from: ghost.from, at: ghost.at };
        let mut parts: Vec<Part> = self.ghosts.iter().filter(|g| g.after.is_none_or(|after| !present.contains(&after))).map(ghost).collect();
        for (at, id) in ids.iter().enumerate() {
            let height = id.and_then(|id| self.heights.get(&id)).map(|eased| eased.shown);
            parts.push(Part::Child(at, height));
            if let Some(id) = id {
                parts.extend(self.ghosts.iter().filter(|g| g.after == Some(*id)).map(ghost));
            }
        }
        parts
    }

    /// The child `id`'s natural height in this frame is `height`. True when its box has to move to it, so the page draws again.
    fn measured(&mut self, id: u64, height: f32, reduced: bool, now: Instant) -> bool {
        let Some(eased) = self.heights.get_mut(&id) else {
            self.heights.insert(id, Eased { natural: height, shown: Transition::at(height, now) });
            return false;
        };
        if (eased.natural - height).abs() < 0.5 {
            return false;
        }
        eased.natural = height;
        eased.shown = match reduced {
            true => Transition::at(height, now),
            false => eased.shown.retarget(height, motion::RISE, motion::EASE_OUT_SOFT, now),
        };
        true
    }
}

impl PageView {
    /// The children of `stack`, which has `exit: "fade"`, with those that left among them.
    pub(super) fn easing_children(&self, stack: &tree::Stack, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let now = cx.background_executor().now();
        let reduced = motion::reduced(cx);
        let parts = self.stack_motion.borrow_mut().entry(stack.id).or_default().plan(&stack.children, self.trees, reduced, now);
        parts
            .into_iter()
            .map(|part| match part {
                Part::Child(at, height) => self.eased_child(stack, &stack.children[at], height, cx),
                Part::Ghost { id, from, at } => self.gone_child(stack, id, from, at, cx),
            })
            .collect()
    }

    /// A child that stays: where it is, as it came in (`rising`) when the stack's children rise, held to the height it eases to.
    fn eased_child(&self, stack: &tree::Stack, node: &Node, height: Option<Transition>, cx: &mut Context<Self>) -> AnyElement {
        let Some(id) = node.id() else {
            return self.rising_or_plain(stack, node, self.node(node, cx), cx);
        };
        let (entity, stack_id) = (cx.entity(), stack.id);
        let measure = canvas(
            move |bounds, _, cx| {
                let height = bounds.size.height.as_f32();
                let (now, reduced) = (cx.background_executor().now(), motion::reduced(cx));
                entity.update(cx, |view, cx| {
                    let moved = view.stack_motion.borrow_mut().get_mut(&stack_id).is_some_and(|stack| stack.measured(id, height, reduced, now));
                    if moved {
                        cx.notify();
                    }
                })
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        let inner = div().relative().flex_none().min_w_0().flex().flex_col().child(self.node(node, cx)).child(measure);
        let (started, duration, value) = match height {
            Some(shown) => (
                (!shown.done(cx.background_executor().now())).then(|| shown.started()),
                shown.duration(),
                Some(move |elapsed| shown.value_after(elapsed)),
            ),
            None => (None, Duration::ZERO, None),
        };
        let boxed = div().min_w_0().flex().flex_col().overflow_hidden().py(px(REACH)).my(px(-REACH)).child(inner);
        let eased = motion::tween_from(boxed, ElementId::NamedInteger("page-ease".into(), id), started, duration, move |boxed, t, _| match value {
            Some(value) => boxed.h(px(value(duration.mul_f32(t)) + 2.0 * REACH)),
            None => boxed,
        });
        self.rising_or_plain(stack, node, div().min_w_0().flex().flex_col().child(eased), cx)
    }

    /// `element`, `node`'s, rising in when the stack's children do.
    fn rising_or_plain(&self, stack: &tree::Stack, node: &Node, element: impl IntoElement, _cx: &mut Context<Self>) -> AnyElement {
        match (stack.enter, node.id()) {
            (true, Some(id)) => self.rise_element(id, div().min_w_0().flex().flex_col().child(element)),
            _ => element.into_any_element(),
        }
    }

    /// A child that left, drawn from what it was: it fades and its height eases to nothing, out of the pointer's reach.
    fn gone_child(&self, stack: &tree::Stack, id: u64, from: f32, at: Instant, cx: &mut Context<Self>) -> AnyElement {
        let node = self.stack_motion.borrow().get(&stack.id).and_then(|state| state.ghosts.iter().find(|ghost| ghost.id == id).map(|ghost| ghost.node.clone()));
        let Some(node) = node else {
            return div().into_any_element();
        };
        let boxed = div().min_w_0().flex().flex_col().overflow_hidden().py(px(REACH)).my(px(-REACH)).child(div().flex_none().min_w_0().flex().flex_col().child(self.node(&node, cx)));
        let ease = motion::cubic_bezier(motion::EASE_OUT_SOFT);
        let gone = motion::tween_from(boxed, ElementId::NamedInteger("page-gone".into(), id), Some(at), EXIT, move |boxed, t, _| {
            let eased = ease(t);
            boxed.h(px(from * (1.0 - eased) + 2.0 * REACH)).opacity(1.0 - eased)
        });
        motion::inert_out(motion::Phase::Out(id), gone)
    }
}

/// What the tests read back.
#[cfg(feature = "test-support")]
impl PageView {
    /// The children of stack `id` that left and are still on their way out.
    pub(in crate::page) fn stack_ghosts(&self, id: u64) -> usize {
        self.stack_motion.borrow().get(&id).map_or(0, |state| state.ghosts.len())
    }

    /// The height each child of stack `id` is drawn at `now`, by child id.
    pub(in crate::page) fn stack_heights(&self, id: u64, now: Instant) -> Vec<(u64, f32)> {
        let ease = motion::cubic_bezier(motion::EASE_OUT_SOFT);
        let mut heights: Vec<(u64, f32)> = self.stack_motion.borrow().get(&id).map_or_else(Vec::new, |state| {
            let gone = |id: &u64| state.ghosts.iter().find(|ghost| ghost.id == *id);
            let shown = |id: &u64, eased: &Eased| match gone(id) {
                Some(ghost) => ghost.from * (1.0 - ease(now.saturating_duration_since(ghost.at).as_secs_f32() / EXIT.as_secs_f32())),
                None => eased.shown.value(now),
            };
            state.heights.iter().map(|(id, eased)| (*id, shown(id, eased))).collect()
        });
        heights.sort_by_key(|(id, _)| *id);
        heights
    }

    /// Tells the page's plugin that the handler fired, as a press would.
    pub(in crate::page) fn tell(&self, handler: &str) {
        self.send(handler, None);
    }
}

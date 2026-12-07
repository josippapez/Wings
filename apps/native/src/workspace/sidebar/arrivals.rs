//! What moves in the sidebar's lists when something comes into them or goes out of them: a session card, an agent's row
//! or a project's row that is new rises in as a page's new item does, and one that is gone fades out where it was, drawn
//! from what it was when last drawn and out of the pointer's reach (`motion::row`). A disclosure's body rises in when it
//! opens and fades when it closes (`motion::disclosure`). Both are told by comparing a list with the one drawn before
//! it, so the first draw, a re-sort, a state change or a project switch moves nothing. Each runs once, drawing the
//! sidebar's piece only while it does; sizes don't animate, so what is below a row jumps when it goes, as before.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    hash::Hash,
    path::PathBuf,
    time::{Duration, Instant},
};

use gpui::{AnyElement, Context, div, prelude::*, px, rgb};

use crate::{
    agents::{Agent, AgentState},
    page::plugin::TabAgent,
    theme,
    ui::motion::{self, Phase},
    workspace::{Workspace, agent_list::{At, Shape}},
};

use super::{AgentKey, text::Scale};

/// Kept a little past the tween, which starts when the list is first drawn with the change.
const SLACK: Duration = Duration::from_millis(50);

/// A list's rows by key, as the draw before this one had them, with what a row that went needs to be drawn again.
pub(in crate::workspace) struct Arrivals<K, G> {
    inner: RefCell<Inner<K, G>>,
}

struct Inner<K, G> {
    known: Option<Vec<(K, G)>>,
    count: u64,
    /// The rows that came in, by when the list with them was drawn.
    entering: HashMap<K, (u64, Instant)>,
    leaving: Vec<Leaving<G>>,
}

struct Leaving<G> {
    label: String,
    number: u64,
    /// Where it was among the rows that stayed.
    index: usize,
    ghost: G,
    at: Instant,
}

impl<K, G> Default for Arrivals<K, G> {
    fn default() -> Self {
        Self {
            inner: RefCell::new(Inner { known: None, count: 0, entering: HashMap::new(), leaving: Vec::new() }),
        }
    }
}

/// What a list draws on top of its rows: the rows that are coming in, and the rows that went, each with its place.
pub(in crate::workspace) struct Plan<K, G> {
    entering: HashMap<K, u64>,
    ghosts: Vec<(usize, u64, String, G)>,
    /// A row has just gone: the list is drawn again once its exit is over.
    pub(in crate::workspace) fresh: bool,
}

impl<K: Hash + Eq + Clone + std::fmt::Debug, G: Clone> Arrivals<K, G> {
    /// The list is about to be drawn with `rows`, in the order it shows them.
    pub(in crate::workspace) fn track(&self, rows: Vec<(K, G)>, now: Instant) -> Plan<K, G> {
        let mut inner = self.inner.borrow_mut();
        let span = motion::RISE.max(motion::ROW_OUT) + SLACK;
        inner.entering.retain(|_, (_, at)| now.saturating_duration_since(*at) < span);
        inner.leaving.retain(|leaving| now.saturating_duration_since(leaving.at) < span);
        let mut fresh = false;
        if let Some(known) = inner.known.take() {
            let before: HashSet<&K> = known.iter().map(|(key, _)| key).collect();
            let after: HashSet<&K> = rows.iter().map(|(key, _)| key).collect();
            for (key, _) in rows.iter().filter(|(key, _)| !before.contains(key)) {
                inner.count += 1;
                let number = inner.count;
                inner.entering.insert(key.clone(), (number, now));
            }
            for (at, (key, ghost)) in known.iter().enumerate().filter(|(_, (key, _))| !after.contains(key)) {
                inner.count += 1;
                let number = inner.count;
                let index = known[..at].iter().filter(|(before, _)| after.contains(before)).count();
                inner.leaving.push(Leaving { label: format!("{key:?}"), number, index, ghost: ghost.clone(), at: now });
                fresh = true;
            }
        }
        let entering: HashMap<K, u64> = inner
            .entering
            .iter()
            .filter(|(_, (_, at))| now.saturating_duration_since(*at) < motion::RISE + SLACK)
            .map(|(key, (number, _))| (key.clone(), *number))
            .collect();
        let ghosts: Vec<_> = inner
            .leaving
            .iter()
            .filter(|leaving| now.saturating_duration_since(leaving.at) < motion::ROW_OUT + SLACK)
            .map(|leaving| (leaving.index, leaving.number, leaving.label.clone(), leaving.ghost.clone()))
            .collect();
        inner.known = Some(rows);
        Plan { entering, ghosts, fresh }
    }
}

impl<K: Hash + Eq, G> Arrivals<K, G> {
    /// The arrival of the row `key` that is still coming in at `now`.
    pub(in crate::workspace) fn entering_now(&self, key: &K, now: Instant) -> Option<u64> {
        let inner = self.inner.borrow();
        let (number, at) = inner.entering.get(key)?;
        (now.saturating_duration_since(*at) < motion::RISE + SLACK).then_some(*number)
    }
}

impl<K, G> Arrivals<K, G> {
    /// The list isn't drawn now, so what it shows next isn't a change.
    pub(in crate::workspace) fn forget(&self) {
        let mut inner = self.inner.borrow_mut();
        inner.known = None;
        inner.entering.clear();
        inner.leaving.clear();
    }
}

impl<K: Hash + Eq, G> Plan<K, G> {
    /// `row` of `key`, rising in while it is new.
    pub(in crate::workspace) fn row(&self, list: &'static str, key: &K, label: &str, row: AnyElement) -> AnyElement {
        match self.entering.get(key) {
            Some(&number) => motion::row(list, label, number, Phase::In, row),
            None => row,
        }
    }

    /// The rows that went whose place is `index` among the rows now, drawn by `draw`, fading.
    pub(in crate::workspace) fn ghosts_at(
        &self,
        list: &'static str,
        index: usize,
        mut draw: impl FnMut(&G) -> AnyElement,
    ) -> Vec<AnyElement> {
        self.ghosts
            .iter()
            .filter(|(at, ..)| *at == index)
            .map(|(_, number, label, ghost)| motion::row(list, label, *number, Phase::Out(*number), draw(ghost)))
            .collect()
    }

    /// Every row now, `rows` in order, with the rows that went among them.
    pub(in crate::workspace) fn arrange(
        &self,
        list: &'static str,
        rows: Vec<(K, String, AnyElement)>,
        mut draw: impl FnMut(&G) -> AnyElement,
    ) -> Vec<AnyElement> {
        let total = rows.len();
        let mut out = Vec::with_capacity(total);
        for (at, (key, label, row)) in rows.into_iter().enumerate() {
            out.extend(self.ghosts_at(list, at, &mut draw));
            out.push(self.row(list, &key, &label, row));
        }
        out.extend(self.ghosts_at(list, total, &mut draw));
        out
    }
}

/// An agent as a card or a row was last drawn from it.
#[derive(Clone)]
pub(in crate::workspace) enum Snap {
    Pane(usize, Agent),
    Loose(usize, Agent),
    Tab(PathBuf, usize, TabAgent, AgentState),
}

/// A project's row as last drawn: what a row that went shows while it fades.
#[derive(Clone)]
pub(in crate::workspace) struct ProjectSnap {
    name: String,
    branch: Option<String>,
    child: bool,
    /// Its tile's color (`project_color`).
    color: u32,
}

impl ProjectSnap {
    pub(in crate::workspace) fn new(name: &str, branch: Option<String>, child: bool, color: u32) -> Self {
        Self { name: name.to_owned(), branch, child, color }
    }
}

/// The lists that rise and fade their rows.
#[derive(Default)]
pub(in crate::workspace) struct Lists {
    pub(in crate::workspace) sessions: Arrivals<AgentKey, Snap>,
    pub(in crate::workspace) agents: Arrivals<AgentKey, Snap>,
    pub(in crate::workspace) projects: Arrivals<PathBuf, ProjectSnap>,
    flips: RefCell<Flips>,
}

/// The last time each disclosure opened or closed.
#[derive(Default)]
struct Flips {
    count: u64,
    last: HashMap<&'static str, Flip>,
}

struct Flip {
    number: u64,
    open: bool,
    at: Instant,
}

pub(in crate::workspace) fn key_label(key: AgentKey) -> String {
    format!("{key:?}")
}

impl Workspace {
    /// The Sessions list's `Earlier`, its Projects part or the project list's Older was opened or closed.
    pub(in crate::workspace) fn flip_disclosure(&self, name: &'static str, open: bool, cx: &mut Context<Self>) {
        let now = cx.background_executor().now();
        let mut flips = self.side.arrivals.flips.borrow_mut();
        flips.count += 1;
        let number = flips.count;
        flips.last.insert(name, Flip { number, open, at: now });
        drop(flips);
        if !open {
            self.after_exit(motion::POPUP_IN, cx);
        }
    }

    /// The sidebar's piece is drawn again when an exit is over, so what faded is no longer drawn.
    pub(in crate::workspace) fn after_exit(&self, exit: Duration, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(exit + SLACK).await;
            let _ = this.update(cx, |this, cx| this.redraw_sidebar(cx));
        })
        .detach();
    }

    /// The body of the disclosure `name`, `build`t only while it is open or fading shut: rising in over `RISE` after it
    /// opens. Laid out as its parent lays out its children (`gap` apart) while it moves.
    pub(in crate::workspace) fn disclosure_body(
        &self,
        name: &'static str,
        open: bool,
        gap: f32,
        shrink: bool,
        now: Instant,
        build: impl FnOnce() -> Vec<AnyElement>,
    ) -> Vec<AnyElement> {
        let flips = self.side.arrivals.flips.borrow();
        let flip = flips.last.get(name).filter(|flip| flip.open == open);
        let age = flip.map(|flip| now.saturating_duration_since(flip.at));
        let phase = match (open, flip.zip(age)) {
            (true, Some((flip, age))) if age < motion::RISE + SLACK => Some((flip.number, Phase::In)),
            (false, Some((flip, age))) if age < motion::POPUP_IN + SLACK => Some((flip.number, Phase::Out(flip.number))),
            _ => None,
        };
        if !open && phase.is_none() {
            return Vec::new();
        }
        let Some((number, phase)) = phase else {
            return build();
        };
        let body = div()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(gap))
            .when(shrink, |body| body.min_h_0())
            .when(!shrink, |body| body.flex_none())
            .children(build());
        vec![motion::disclosure(name, number, phase, body)]
    }

    /// An agent that went, as a card or a row, drawn from what it was.
    pub(in crate::workspace) fn agent_ghost(&self, snap: &Snap, shape: Shape, cx: &mut Context<Self>) -> AnyElement {
        match snap {
            Snap::Pane(pane, agent) => self.agent_entry(At::Pane(*pane), agent, false, shape, cx),
            Snap::Loose(key, agent) => self.agent_entry(At::Loose(*key), agent, false, shape, cx),
            Snap::Tab(path, tab, agent, state) => {
                self.tab_agent_entry(path.clone(), *tab, agent.clone(), *state, shape, cx)
            }
        }
    }

    /// A project that went: its tile or icon, name and branch, as its row has them.
    pub(in crate::workspace) fn project_ghost(&self, snap: &ProjectSnap, cx: &mut Context<Self>) -> AnyElement {
        let scale = Scale::of(cx);
        div()
            .min_h(scale.px(if snap.child { 40.0 } else { 44.0 }))
            .flex()
            .items_center()
            .gap(px(10.0))
            .py(px(3.0))
            .pl(px(if snap.child { 24.0 } else { 8.0 }))
            .pr(px(32.0))
            .child(if snap.child {
                super::view::project_icon(true)
            } else {
                super::project_color::tile(&snap.name, snap.color, 18.0).into_any_element()
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .truncate()
                            .text_size(scale.px(13.0))
                            .line_height(scale.px(18.0))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rgb(super::super::project::sidebar_foreground()))
                            .child(snap.name.clone()),
                    )
                    .children(snap.branch.clone().map(|branch| {
                        div()
                            .truncate()
                            .text_size(scale.px(11.0))
                            .line_height(scale.px(16.0))
                            .text_color(rgb(theme::muted_foreground()))
                            .child(branch)
                    })),
            )
            .into_any_element()
    }
}

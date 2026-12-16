//! The sidebar's Sessions view: the other way to read the sidebar, beside Repos. Every session in every project as the
//! Agents section gathers them, the ones that need a look (working, asking, or with a reply you haven't seen) as cards
//! under "Live", and the rest folded under "Settled" at the foot.

use std::path::PathBuf;

use gpui::{
    AnyElement, Context, Div, FontWeight, MouseButton, MouseDownEvent, Role, SharedString, Window, div, prelude::*, px,
    rgb, rgba,
};

use crate::{
    agents::{self, AgentState},
    icons::Icon,
    theme, ui,
};

use super::{
    At, HAIRLINE, MenuTarget, Scale, Workspace, account_badge, agent_metadata, blocked_row, blocked_row_hover, glyph,
    glyph_box, in_place, line_frame, row_name, tab_glyph, tab_state,
};
use crate::workspace::{NotifyWorkspace, sidebar::AgentKey};

/// A sidebar narrower than this (points) gives the toggle tighter segments.
const NARROW: f32 = 240.0;
/// How many Settled rows show before "Show N more".
const SETTLED_SHOWN: usize = 8;
/// The most room the open Settled rows take; past it they scroll.
const SETTLED_ROOM: f32 = 270.0;
/// The room the cards keep, however many Settled rows are open: about two of them.
const LIVE_ROOM: f32 = 170.0;

/// Where a click on a session goes, as the Agents section's row of the same kind does.
#[derive(Clone)]
enum Open {
    Pane(PathBuf, usize),
    Loose(usize),
    Tab(PathBuf, usize),
}

/// One session, whatever kind of row the Agents section draws it in.
struct Session {
    /// Names its elements and its live slots.
    id: String,
    open: Open,
    /// The pane whose right-click menu it has, which only a live terminal agent does.
    menu: Option<usize>,
    project: String,
    tint: Option<u32>,
    name: SharedString,
    mark: (Icon, u32),
    account: Option<SharedString>,
    state: AgentState,
    unread: bool,
    /// The project's color (or the info blue) while it is the open one.
    here: Option<u32>,
    since: Option<u64>,
    /// For a session with no live agent, what it waits for in a word.
    pending: Option<&'static str>,
    label: String,
}

impl Session {
    /// Working, asking you something, or with a reply you haven't seen.
    fn live(&self) -> bool {
        self.pending.is_none() && (matches!(self.state, AgentState::Working | AgentState::Blocked) || self.unread)
    }

    fn word(&self) -> &'static str {
        match (self.state, self.unread) {
            (AgentState::Blocked, _) => "Needs you",
            (AgentState::Working, _) => "Working",
            _ => "New reply",
        }
    }
}

impl Workspace {
    /// The sidebar is showing sessions: chosen, and in a view that has a repo list to swap it for.
    pub(in crate::workspace) fn sessions_view(&self) -> bool {
        self.side.sessions && self.view() != crate::workspace::views::View::Projects
    }

    fn set_sessions(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.side.sessions != on {
            self.side.sessions = on;
            self.save(cx);
            cx.notify_workspace();
        }
    }

    fn toggle_settled(&mut self, cx: &mut Context<Self>) {
        self.side.settled_open = !self.side.settled_open;
        self.flip_disclosure("settled", self.side.settled_open, cx);
        cx.notify_workspace();
    }

    fn open_session(&mut self, open: Open, window: &mut Window, cx: &mut Context<Self>) {
        match open {
            Open::Pane(project, pane) => self.go_to_pane(project, pane, window, cx),
            Open::Loose(key) => self.place_quick(key, crate::workspace::quick::Place::Full, false, window, cx),
            Open::Tab(project, tab) => self.open_tab_agent(project, tab, window, cx),
        }
    }

    /// "Repos | Sessions", which the header of either view starts with.
    pub(in crate::workspace) fn sidebar_mode(&self, cx: &mut Context<Self>) -> AnyElement {
        let on = self.side.sessions;
        // Beside the filter, sort and add buttons, the labels need tighter padding in a sidebar this narrow to fit.
        let pad = if self.side.width < NARROW { 5.0 } else { 8.0 };
        ui::segmented([("repos", "Repos", false), ("sessions", "Sessions", true)].map(|(key, name, sessions)| {
            ui::segment(format!("sidebar-mode-{key}"), name, on == sessions)
                .px(px(pad))
                .children(ui::spot(move || format!("sidebar-mode:{key}")))
                .on_click(cx.listener(move |this, _, _, cx| this.set_sessions(sessions, cx)))
        }))
        .flex_none()
        .into_any_element()
    }

    /// The Sessions view's header: the switch to Repos and nothing else, as it has no filter, sort or add.
    pub(in crate::workspace) fn sessions_header(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .h(px(32.0))
            .flex_none()
            .flex()
            .items_center()
            .pl(px(8.0))
            .pr(px(8.0))
            .child(self.sidebar_mode(cx))
            .into_any_element()
    }

    /// Every session, in the order the Agents section lists them: terminals' agents, one-off terminals', tabs', then
    /// the ones coming back.
    fn sessions(&self, cx: &mut Context<Self>) -> Vec<Session> {
        let focused = self.focused_pane();
        let shown_loose = self.loose_page();
        let mut out = Vec::new();
        for (pane, agent) in in_place(&self.agents) {
            let at = At::Pane(pane);
            let path = PathBuf::from(&agent.space_id);
            let project = self.agent_project(at, agent, cx);
            let tint = self.project_color(&path);
            let name: SharedString = agent.name.clone().unwrap_or_else(|| agents::label(agent.kind).into()).into();
            let account = self.agent_account(at, agent);
            out.push(Session {
                id: format!("pane-{pane}"),
                label: label(&name, &account, &project, agents::state_label(agent.state)),
                open: Open::Pane(path, pane),
                menu: Some(pane),
                project,
                tint: Some(tint),
                name,
                mark: glyph(agent.kind),
                account,
                state: agent.state,
                unread: self.agent_unread(AgentKey::Pane(pane), agent.state),
                here: (focused == Some(pane)).then_some(tint),
                since: agent.state_since.or((agent.started_at > 0).then_some(agent.started_at)),
                pending: None,
            });
        }
        for (key, agent) in in_place(&self.loose_agents) {
            let at = At::Loose(key);
            let project = self.agent_project(at, agent, cx);
            let name: SharedString = agent.name.clone().unwrap_or_else(|| agents::label(agent.kind).into()).into();
            let account = self.agent_account(at, agent);
            out.push(Session {
                id: format!("loose-{key}"),
                label: label(&name, &account, &project, agents::state_label(agent.state)),
                open: Open::Loose(key),
                menu: None,
                project,
                tint: None,
                name,
                mark: glyph(agent.kind),
                account,
                state: agent.state,
                unread: self.agent_unread(AgentKey::Loose(key), agent.state),
                here: (shown_loose == Some(key)).then(theme::info),
                since: agent.state_since.or((agent.started_at > 0).then_some(agent.started_at)),
                pending: None,
            });
        }
        for (path, tab, agent) in self.tab_agents() {
            let state = tab_state(&agent.state);
            let project = self.tab_agent_project(&path);
            let tint = self.project_color(&path);
            let name: SharedString = agent.name.clone().into();
            let account = agent.account.clone().flatten().map(SharedString::from);
            out.push(Session {
                id: format!("tab-{tab}"),
                label: label(&name, &account, &project, agents::state_label(state)),
                unread: self.agent_unread(AgentKey::Tab(tab), state),
                here: (self.shown.active == crate::workspace::Active::Plugin(tab) && self.config.project == path)
                    .then_some(tint),
                since: self.tab_agent_since(tab),
                open: Open::Tab(path, tab),
                menu: None,
                project,
                tint: Some(tint),
                name,
                mark: tab_glyph(agent.mark.as_deref()),
                account,
                state,
                pending: None,
            });
        }
        for row in self.pending_agents(std::time::Instant::now()) {
            let project = self.tab_agent_project(&row.project);
            let tint = self.project_color(&row.project);
            out.push(Session {
                id: format!("pending-{}", row.pane),
                label: label(&row.name, &None, &project, &row.phase.label()),
                here: (focused == Some(row.pane)).then_some(tint),
                open: Open::Pane(row.project, row.pane),
                menu: None,
                project,
                tint: Some(tint),
                name: row.name,
                mark: row.phase.glyph(),
                account: None,
                state: AgentState::Idle,
                unread: false,
                since: None,
                pending: Some(row.phase.short()),
            });
        }
        out
    }

    /// The Sessions view in place of the repo list and the Agents section: "Live" with a card for each session that
    /// needs a look, and "Settled" for the rest at the foot.
    pub(in crate::workspace) fn sessions_column(&self, cx: &mut Context<Self>) -> AnyElement {
        let scale = Scale::of(cx);
        let (live, settled): (Vec<Session>, Vec<Session>) = self.sessions(cx).into_iter().partition(Session::live);
        let count = live.len();
        let settled_count = settled.len();
        let empty = (count == 0).then(|| {
            let words = if settled_count == 0 { "No sessions yet" } else { "Nothing live right now" };
            quiet(scale, words).children(ui::spot(|| "sessions-empty".into()))
        });
        let cards: Vec<AnyElement> = live.into_iter().map(|session| self.session_card(scale, session, cx)).collect();
        div()
            .id("sessions")
            .role(Role::Navigation)
            .aria_label("Sessions")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .px(px(8.0))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(8.0))
                    .pt(px(4.0))
                    .pb(px(5.0))
                    .line_height(scale.px(18.0))
                    .text_size(scale.px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme::muted_foreground()))
                    .children(ui::spot(|| "sessions-live".into()))
                    .child("Live")
                    .child(count.to_string()),
            )
            .child({
                let list = div()
                    .id("session-cards")
                    .size_full()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .pb(px(8.0))
                    .overflow_y_scroll()
                    .track_scroll(&self.side.cards_scroll)
                    .children(empty)
                    .children(cards);
                // Shaded where cards run on past an edge, so a card the room cuts off shows there are more.
                ui::scroll_fade(list, &self.side.cards_scroll, theme::glass(), "session-cards")
                    .flex_1()
                    .min_h(scale.px(LIVE_ROOM))
            })
            .children((settled_count > 0).then(|| self.settled(scale, settled, cx)))
            .into_any_element()
    }

    /// A live session as a card: its project and age, its name, then its provider, account and what it is doing.
    fn session_card(&self, scale: Scale, session: Session, cx: &mut Context<Self>) -> AnyElement {
        let blocked = session.state == AgentState::Blocked;
        let id = session.id.clone();
        let spot = id.clone();
        let open = session.open.clone();
        let menu = session.menu;
        let muted = theme::muted_foreground();
        let word = session.word();
        let card = div()
            .id(SharedString::from(format!("session-card-{id}")))
            .role(Role::Button)
            .aria_label(session.label.clone())
            .tooltip(ui::tooltip(session.label.clone(), None))
            .relative()
            .flex_none()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(3.0))
            .px(px(10.0))
            .py(px(8.0))
            .border_1()
            .border_color(rgba(0))
            .rounded(px(8.0))
            .cursor_pointer()
            .map(ui::material::chip)
            .when_some(session.here, ui::material::row_current)
            .when(session.here.is_none() && !blocked, |card| card.hover(|style| ui::material::hovered(style)))
            .when(blocked, |card| card.bg(rgba(blocked_row())).hover(|style| style.bg(rgba(blocked_row_hover()))))
            .children(ui::spot(move || format!("session-card:{spot}")))
            .on_click(cx.listener(move |this, _, window, cx| this.open_session(open.clone(), window, cx)))
            .when_some(menu, |card, pane| {
                card.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        this.open_menu(MenuTarget::Agent(pane), event.position, cx)
                    }),
                )
            });
        card.child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .text_size(scale.px(11.0))
                .line_height(scale.px(16.0))
                .text_color(rgb(muted))
                .child(tag(session.tint))
                .child(div().min_w_0().flex_1().truncate().font_weight(FontWeight::MEDIUM).child(session.project.clone()))
                .child(agent_metadata(scale, format!("session-age-{id}"), None, session.since)),
        )
        .child(
            div()
                .flex()
                .min_w_0()
                .child(row_name(scale, session.name.clone(), session.unread, format!("session-unread:{id}"))),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .text_size(scale.px(11.0))
                .line_height(scale.px(16.0))
                .text_color(rgb(muted))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(glyph_box(session.mark.0, session.mark.1))
                        .children(session.account.clone().map(account_badge)),
                )
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(ui::status_dot_slot(session.state, format!("session-dot-{id}")))
                        .child(word),
                ),
        )
        .into_any_element()
    }

    /// The foot of the list: "Settled N" and, once opened, the sessions that need nothing, one line each.
    fn settled(&self, scale: Scale, settled: Vec<Session>, cx: &mut Context<Self>) -> AnyElement {
        let total = settled.len();
        let open = self.side.settled_open;
        let all = self.side.settled_all;
        let now = cx.background_executor().now();
        let body = self.disclosure_body("settled", open, 1.0, false, now, || {
            settled
                .into_iter()
                .take(if all { total } else { SETTLED_SHOWN })
                .map(|session| self.settled_row(scale, session, cx))
                .collect::<Vec<_>>()
        });
        let hidden = if all { 0 } else { total.saturating_sub(SETTLED_SHOWN) };
        // Under the rows, which scroll, so it stays in reach.
        let more = (open && hidden > 0).then(|| {
            div()
                .id("settled-more")
                .role(Role::Button)
                .aria_label(format!("Show {hidden} more"))
                .h(scale.px(26.0))
                .flex_none()
                .flex()
                .items_center()
                .px(px(8.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .text_size(scale.px(11.0))
                .text_color(rgb(theme::muted_foreground()))
                .hover(|style| ui::material::hovered(style))
                .children(ui::spot(|| "settled-more".into()))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.side.settled_all = true;
                    cx.notify_workspace();
                }))
                .child(format!("Show {hidden} more"))
        });
        div()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(1.0))
            .pt(px(4.0))
            .pb(px(8.0))
            .border_t_1()
            .border_color(rgba(HAIRLINE))
            .child(
                div()
                    .id("settled")
                    .role(Role::Button)
                    .aria_label(format!("Settled, {total}"))
                    .aria_expanded(open)
                    .h(scale.px(26.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .px(px(8.0))
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .text_size(scale.px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme::muted_foreground()))
                    .hover(|style| ui::material::hovered(style))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_settled(cx)))
                    .children(ui::spot(|| "settled".into()))
                    .child("Settled")
                    .child(total.to_string())
                    .child(crate::icons::disclosure("settled", open, 12.0, theme::muted_foreground())),
            )
            .children((!body.is_empty()).then(|| {
                div()
                    .id("settled-rows")
                    .min_h_0()
                    .max_h(scale.px(SETTLED_ROOM))
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .overflow_y_scroll()
                    .children(body)
            }))
            .children(more)
            .into_any_element()
    }

    /// A settled session on one line: its project's tag, its name and its age (or what it waits for).
    fn settled_row(&self, scale: Scale, session: Session, cx: &mut Context<Self>) -> AnyElement {
        let id = session.id.clone();
        let spot = id.clone();
        let open = session.open.clone();
        let menu = session.menu;
        let pending = session.pending;
        let row = line_frame(
            SharedString::from(format!("session-row-{id}")),
            session.label.clone(),
            scale.px(28.0),
            session.here,
            false,
        )
        .children(ui::spot(move || format!("session-row:{spot}")))
        .on_click(cx.listener(move |this, _, window, cx| this.open_session(open.clone(), window, cx)))
        .when_some(menu, |row, pane| {
            row.on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.open_menu(MenuTarget::Agent(pane), event.position, cx)
                }),
            )
        })
        .child(tag(session.tint))
        .child(row_name(scale, session.name, session.unread, format!("session-unread:{id}")));
        match pending {
            Some(word) => row.child(
                div().flex_none().text_size(scale.px(11.0)).text_color(rgb(theme::muted_foreground())).child(word),
            ),
            None => row.child(agent_metadata(scale, format!("session-age-{id}"), None, session.since)),
        }
        .into_any_element()
    }
}

/// A project's color as a small tile, the muted color for a session in no project.
fn tag(tint: Option<u32>) -> Div {
    div().size(px(8.0)).flex_none().rounded(px(2.0)).bg(rgb(tint.unwrap_or_else(theme::muted_foreground)))
}

/// A line of quiet words where a list has nothing.
fn quiet(scale: Scale, words: &'static str) -> Div {
    div().px(px(8.0)).py(px(4.0)).text_size(scale.px(12.0)).text_color(rgb(theme::muted_foreground())).child(words)
}

/// What a screen reader says of a session.
fn label(name: &str, account: &Option<SharedString>, project: &str, state: impl std::fmt::Display) -> String {
    let state = state.to_string().to_lowercase();
    match account {
        Some(account) => format!("{name}, {account} account, {project}, {state}"),
        None => format!("{name}, {project}, {state}"),
    }
}

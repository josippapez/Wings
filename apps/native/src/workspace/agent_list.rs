//! The sidebar's Agents section, like the desktop's: every agent in every project, with what it's
//! doing, and a click goes to its pane.

use crate::workspace::NotifyWorkspace;
use std::{
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use gpui::{
    AnyElement, Context, Div, FontWeight, MouseButton, MouseDownEvent, Role, SharedString, Window,
    div, prelude::*, px, relative, rgb, rgba,
};

use crate::{
    agents::{self, Agent, AgentKind, AgentState},
    page::plugin::TabAgent,
    icons::{Icon, icon},
    saved::SessionKind,
    theme,
};

use super::{Active, HAIRLINE, Workspace, context_menu::MenuTarget, sidebar::{AgentKey, Scale, Snap}};

/// The desktop's `bg-blocked/10` behind an agent that needs you, and `/15` on hover.
fn blocked_row() -> u32 {
    theme::blocked() << 8 | 0x1a
}
fn blocked_row_hover() -> u32 {
    theme::blocked() << 8 | 0x26
}

impl Workspace {
    /// The agents in the order they were made (terminals', then tabs', then those coming back), or nothing
    /// while there are none.
    pub(super) fn agent_list(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let scale = Scale::of(cx);
        let pending = self.pending_agents(cx.background_executor().now());
        let tabs = self.tab_agents();
        if self.agents.is_empty() && self.loose_agents.is_empty() && pending.is_empty() && tabs.is_empty() {
            self.side.arrivals.agents.forget();
            return None;
        }
        let count = self.agents.len() + self.loose_agents.len() + pending.len() + tabs.len();
        let focused = self.focused_pane();
        // Rows keep their place: a click, a state change or a project switch never moves one. A blocked agent shows
        // in its row's colour instead.
        let mut tracked: Vec<(AgentKey, Snap, AnyElement)> = in_place(&self.agents)
            .into_iter()
            .map(|(pane, agent)| {
                (AgentKey::Pane(pane), Snap::Pane(pane, agent.clone()), self.agent_row(At::Pane(pane), agent, focused == Some(pane), cx))
            })
            .collect();
        let shown_loose = self.loose_page();
        tracked.extend(in_place(&self.loose_agents).into_iter().map(|(key, agent)| {
            (AgentKey::Loose(key), Snap::Loose(key, agent.clone()), self.agent_row(At::Loose(key), agent, shown_loose == Some(key), cx))
        }));
        tracked.extend(tabs.into_iter().map(|(project, tab, agent)| {
            let state = tab_state(&agent.state);
            let snap = Snap::Tab(project.clone(), tab, agent.clone(), state);
            (AgentKey::Tab(tab), snap, self.tab_agent_row(project, tab, agent, state, cx))
        }));
        let plan = self.side.arrivals.agents.track(
            tracked.iter().map(|(key, snap, _)| (*key, snap.clone())).collect(),
            cx.background_executor().now(),
        );
        if plan.fresh {
            self.after_exit(crate::ui::motion::ROW_OUT, cx);
        }
        let mut rows = plan.arrange(
            "agents",
            tracked.into_iter().map(|(key, _, row)| (key, format!("{key:?}"), row)).collect(),
            |snap| self.agent_ghost(snap, Shape::Row, cx),
        );
        rows.extend(
            pending
                .into_iter()
                .map(|row| self.pending_row(row, focused, cx)),
        );
        Some(
            div()
                .id("agents")
                .role(Role::List)
                .aria_label("Agents")
                // As tall as its rows while they fit. Over that it gives way before the projects do (`project_list`),
                // down to its heading, and its rows scroll.
                .min_h(scale.px(18.0) + px(14.0))
                .map(|mut section| {
                    section.style().flex_shrink = Some(100.0);
                    section
                })
                .flex()
                .flex_col()
                // The desktop's `mx-2 border-t pt-2`: the line stops 8px short of each side.
                .mx(px(8.0))
                .pt(px(8.0))
                .border_t_1()
                .border_color(rgba(HAIRLINE))
                .children(crate::ui::spot(|| "agents-section".into()))
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_between()
                        .px(px(8.0))
                        .pb(px(5.0))
                        .line_height(scale.px(18.0))
                        .text_size(scale.px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme::muted_foreground()))
                        .child("Agents")
                        .child(count.to_string()),
                )
                .child(
                    div()
                        .id("agent-rows")
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .gap(px(1.0))
                        .overflow_y_scroll()
                        .children(rows),
                )
                .into_any_element(),
        )
    }

    fn agent_row(
        &self,
        at: At,
        agent: &Agent,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.agent_entry(at, agent, focused, Shape::Row, cx)
    }

    /// The project an agent runs in, as its row names it. A one-off terminal's agent is in no project: it names the
    /// folder the terminal is in, as its sidebar row does.
    pub(super) fn agent_project(&self, at: At, agent: &Agent, cx: &mut Context<Self>) -> String {
        match at {
            At::Pane(_) => self
                .projects
                .iter()
                .find(|p| p.path.as_os_str() == agent.space_id.as_str())
                .map_or_else(|| agent.space_id.clone(), |p| p.name.clone()),
            At::Loose(key) => self.loose_terminal(key).map_or_else(|| "~".to_owned(), |quick| quick.title(cx)),
        }
    }

    /// An agent as a row of the Agents section, or as a card of the Sessions list: the same button, label, clicks and
    /// menu, with the lines inside it laid out as `shape` says.
    pub(super) fn agent_entry(
        &self,
        at: At,
        agent: &Agent,
        focused: bool,
        shape: Shape,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = Scale::of(cx);
        let card = shape == Shape::Card;
        let name = agent
            .name
            .clone()
            .unwrap_or_else(|| agents::label(agent.kind).into());
        let project = self.agent_project(at, agent, cx);
        let blocked = agent.state == AgentState::Blocked;
        let key = match at { At::Pane(pane) => AgentKey::Pane(pane), At::Loose(key) => AgentKey::Loose(key) };
        let unread = self.agent_unread(key, agent.state);
        let model = self.known_agent_model(agent.session_id.as_deref()).or_else(|| model_flag(&agent.args));
        let path = PathBuf::from(&agent.space_id);
        let tint = matches!(at, At::Pane(_)).then(|| self.project_color(&path));
        let account = match at {
            At::Pane(pane) => self.agent_accounts.get(&pane).cloned(),
            At::Loose(_) => agent
                .claude_dir
                .as_deref()
                .zip(self.config.agents.as_deref())
                .and_then(|(dir, default)| wings_spaces::claude_accounts::label(dir, default))
                .map(SharedString::new),
        };
        // A one-off terminal's row counts down from the top of the ids, clear of the panes' numbers.
        let (id, slot, summary_spot) = match at {
            At::Pane(pane) => (pane, format!("agent-{pane}"), format!("agent-summary:{pane}")),
            At::Loose(key) => (usize::MAX - key, format!("loose-agent-{key}"), format!("loose-agent-summary:{key}")),
        };
        let mut label = match &account {
            Some(account) => format!("{name}, {account} account, {project}, {}", status(agent)),
            None => format!("{name}, {project}, {}", status(agent)),
        };
        if let Some(summary) = &agent.summary {
            label.push_str(&format!(". {summary}"));
        }
        let since = agent.state_since.or((agent.started_at > 0).then_some(agent.started_at));
        let line2 = match at {
            At::Pane(_) => self.card_place(&project, Some(std::path::Path::new(&agent.space_id))),
            At::Loose(_) => project.clone(),
        };
        let line3 = match agent.state {
            AgentState::Blocked => agent.waiting_for.clone().or_else(|| agent.summary.clone()),
            AgentState::Working => agent.summary.clone(),
            _ => None,
        };
        let name_text = row_name(scale, name, unread, format!("agent-unread:{id}"));
        let row = row_frame(("agent", id), label, card, focused.then(|| tint.unwrap_or_else(theme::info)), blocked)
            .relative()
            .children(crate::ui::spot(move || format!("agent-row:{id}")))
            .on_click(cx.listener(move |this, _, window, cx| match at {
                At::Pane(pane) => this.go_to_pane(path.clone(), pane, window, cx),
                At::Loose(key) => this.place_quick(key, super::quick::Place::Full, false, window, cx),
            }))
            .when_some(at.pane(), |row, pane| {
                row.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        this.open_menu(MenuTarget::Agent(pane), event.position, cx)
                    }),
                )
            });
        let kind = glyph(agent.kind);
        if card {
            let age = agent_metadata(scale, format!("agent-age-{id}"), None, since);
            let spot = summary_spot.clone();
            return row.child(super::sidebar::card(scale, super::sidebar::CardParts {
                glyph: kind, name: name_text.into_any_element(), age: age.into_any_element(), state: agent.state, slot, line2,
                line3: line3.map(|text| (text, spot)),
            })).into_any_element();
        }
        row.child(glyph_box(kind.0, kind.1))
            .child(row_lines(RowLines {
                scale,
                name: name_text.into_any_element(),
                meta: agent_metadata(scale, format!("agent-age-{id}"), model, since),
                project: project.to_string(),
                tint,
                dot: crate::ui::status_dot_slot(agent.state, slot).into_any_element(),
                status: status(agent),
                // The account stays on the status line, so a long name keeps its own; a sidebar too narrow for it
                // beside the project and the state leaves it out (the row's label has it).
                account: account
                    .filter(|_| self.side.width >= ACCOUNT_BADGE_MIN_SIDEBAR)
                    .map(|account| account_badge(account).max_w(px(96.0)).ml_auto().into_any_element()),
                summary: agent.summary.clone().map(|summary| (summary, Some(summary_spot))),
            }))
            .into_any_element()
    }

    /// The tabs whose page runs an agent and says so, like Claude chat's, in every project: its project, tab and agent.
    pub(super) fn tab_agents(&self) -> Vec<(PathBuf, usize, TabAgent)> {
        let mut tabs: Vec<(PathBuf, usize, TabAgent)> = self
            .all_plugin_tabs()
            .filter_map(|(project, tab)| Some((project.to_path_buf(), tab.id, tab.state.agent()?)))
            .collect();
        // Shown project first, then the parked ones in a map's order, would move a row to the top when its project
        // is switched to. Tab ids are never reused, so they keep each row where it was.
        tabs.sort_by_key(|(_, tab, _)| *tab);
        tabs
    }

    /// Like `agent_row`, for a tab's agent: its name, project, state and what it does, and a click shows its tab.
    fn tab_agent_row(
        &self,
        path: PathBuf,
        tab: usize,
        agent: TabAgent,
        state: AgentState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.tab_agent_entry(path, tab, agent, state, Shape::Row, cx)
    }

    /// The name of the project at `path`, as the tab agents' rows say it.
    pub(super) fn tab_agent_project(&self, path: &std::path::Path) -> String {
        self.projects
            .iter()
            .find(|p| p.path == path)
            .map_or_else(|| path.to_string_lossy().into_owned(), |p| p.name.clone())
    }

    pub(super) fn tab_agent_entry(
        &self,
        path: PathBuf,
        tab: usize,
        agent: TabAgent,
        state: AgentState,
        shape: Shape,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = Scale::of(cx);
        let card = shape == Shape::Card;
        let project = self.tab_agent_project(&path);
        let tint = Some(self.project_color(&path));
        let shown = self.shown.active == Active::Plugin(tab) && self.config.project == path;
        let blocked = state == AgentState::Blocked;
        let unread = self.agent_unread(AgentKey::Tab(tab), state);
        let model = self.known_agent_model(agent.session_id.as_deref());
        let status = agents::state_label(state).to_lowercase();
        let label = match &agent.summary {
            Some(summary) => format!("{}, {project}, {status}. {summary}", agent.name),
            None => format!("{}, {project}, {status}", agent.name),
        };
        let (glyph, color) = tab_glyph(agent.mark.as_deref());
        let name_text = row_name(scale, agent.name, unread, format!("tab-agent-unread:{tab}"));
        let line2 = self.card_place(&project, Some(&path));
        let row = row_frame(("tab-agent", tab), label, card, shown.then_some(self.project_color(&path)), blocked)
            .relative()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.switch_project(path.clone(), window, cx);
                this.reveal_project(&path);
                this.leave_loose(cx);
                this.show(Active::Plugin(tab), window, cx);
                cx.notify_workspace();
            }));
        if card {
            let line3 = match state {
                AgentState::Working | AgentState::Blocked => agent.summary,
                _ => None,
            };
            let age = agent_metadata(scale, format!("tab-agent-age-{tab}"), None, self.tab_agent_since(tab));
            return row.child(super::sidebar::card(scale, super::sidebar::CardParts {
                glyph: (glyph, color), name: name_text.into_any_element(), age: age.into_any_element(), state, slot: format!("tab-agent-{tab}"), line2,
                line3: line3.map(|text| (text, format!("tab-agent-summary:{tab}"))),
            })).into_any_element();
        }
        row.child(glyph_box(glyph, color))
            .child(row_lines(RowLines {
                scale,
                name: name_text.into_any_element(),
                meta: agent_metadata(scale, format!("tab-agent-age-{tab}"), model, self.tab_agent_since(tab)),
                project: project.to_string(),
                tint,
                dot: crate::ui::status_dot_slot(state, format!("tab-agent-{tab}")).into_any_element(),
                status,
                account: None,
                summary: agent.summary.map(|summary| (summary, None)),
            }))
            .into_any_element()
    }

    /// Shows the agent's project and tab, and focuses its pane.
    pub(super) fn go_to_pane(
        &mut self,
        project: PathBuf,
        pane: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.see_agent(AgentKey::Pane(pane));
        self.switch_project(project.clone(), window, cx);
        self.reveal_project(&project);
        if let Some(tab) = self
            .shown
            .terminals
            .iter()
            .find(|tab| tab.layout.panes().contains(&pane))
        {
            let id = tab.id;
            // `show` puts the one-off terminal away only when the tab changes, and this one may be the tab behind it.
            self.leave_loose(cx);
            self.show(Active::Terminal(id), window, cx);
            self.focus_pane(pane, window, cx);
        }
        cx.notify_workspace();
    }

    fn known_agent_model(&self, session: Option<&str>) -> Option<String> {
        let session = session?;
        let status = self.plugin_env.statusline.lock().unwrap().view();
        status["sessions"][session]["model"].as_str().map(compact_model)
    }

    /// The panes with an agent session to come back to and no live agent, in every project, in tab order: restored
    /// ones whose project you haven't opened yet, ones being resumed or that couldn't be, and ones waiting for their
    /// drive. So the Agents list keeps a session from before a restart until it's back, as the desktop's did.
    pub(super) fn pending_agents(&self, now: std::time::Instant) -> Vec<PendingAgent> {
        let restored: std::collections::HashMap<usize, &super::persist::WaitingPane> = self
            .parked
            .values()
            .filter_map(|parked| parked.waiting.as_ref())
            .flat_map(|waiting| waiting.panes.iter().map(|pane| (pane.id, pane)))
            .collect();
        let mut rows = Vec::new();
        for (project, tab) in self.all_terminal_tabs() {
            for pane in tab.layout.panes() {
                if self.agents.contains_key(&pane) {
                    continue;
                }
                let (session, name, phase) = match (self.panes.get(&pane), restored.get(&pane)) {
                    (Some(open), _) => {
                        let phase = match (&open.mount, open.resuming) {
                            (Some(wait), _) => Phase::Mounting(
                                wait.volume
                                    .file_name()
                                    .map(|name| name.to_string_lossy().into_owned())
                                    .unwrap_or_default(),
                            ),
                            (None, Some(at)) if now - at >= super::panes::RESUME_TIMEOUT => {
                                Phase::Failed
                            }
                            (None, Some(_)) => Phase::Resuming,
                            (None, None) if open.asleep => Phase::Sleeping,
                            (None, None) => continue,
                        };
                        (&open.session, &open.name, phase)
                    }
                    (None, Some(waiting)) => (&waiting.session, &waiting.name, Phase::Restored),
                    (None, None) => continue,
                };
                let Some(session) = session else {
                    continue;
                };
                let kind = match session.kind {
                    SessionKind::Claude => AgentKind::Claude,
                    SessionKind::Opencode => AgentKind::Opencode,
                };
                rows.push(PendingAgent {
                    pane,
                    project: project.to_path_buf(),
                    name: name
                        .clone()
                        .or_else(|| session.name.clone().map(Into::into))
                        .unwrap_or_else(|| agents::label(kind).into()),
                    phase,
                    model: self.known_agent_model(Some(&session.id)).or_else(|| model_flag(&session.args)),
                });
            }
        }
        // The shown project's tabs come first and the parked ones in a map's order, so a project switch would move rows.
        rows.sort_by_key(|row| row.pane);
        rows
    }

    /// Like `agent_row`, quieter, saying what the session waits for. A click goes to its pane, which starts it.
    fn pending_row(
        &self,
        row: PendingAgent,
        focused: Option<usize>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.pending_entry(row, focused, Shape::Row, cx)
    }

    /// `pending_row`, or in the Sessions list a slim one-line row: its icon, name and project.
    pub(super) fn pending_entry(
        &self,
        row: PendingAgent,
        focused: Option<usize>,
        shape: Shape,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = Scale::of(cx);
        let PendingAgent {
            pane,
            project: path,
            name,
            phase,
            model,
        } = row;
        let project = self
            .projects
            .iter()
            .find(|p| p.path == path)
            .map_or_else(|| path.to_string_lossy().into_owned(), |p| p.name.clone());
        let status = phase.label();
        let (glyph, color) = match phase {
            Phase::Resuming => (Icon::RotateCcwClock, theme::working()),
            Phase::Failed => (Icon::CircleX, theme::blocked()),
            Phase::Restored | Phase::Sleeping | Phase::Mounting(_) => {
                (Icon::CircleDotDashed, theme::muted_foreground())
            }
        };
        let resuming = phase == Phase::Resuming;
        let slim = shape == Shape::Card;
        let here = (focused == Some(pane)).then(|| self.project_color(&path));
        let row = row_frame_with(("agent", pane), format!("{name}, {project}, {status}"), if slim { 4.0 } else { 6.0 }, 0, here, false)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.go_to_pane(path.clone(), pane, window, cx)
            }));
        if slim {
            return row
                .children(crate::ui::spot(move || format!("earlier-row:{pane}")))
                .child(glyph_box(glyph, color))
                .child(
                    crate::ui::behaviors::cut_text("name", name)
                        .min_w_0()
                        .flex_1()
                        .text_size(scale.px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .when(!resuming, |name| name.text_color(rgb(theme::muted_foreground()))),
                )
                .child(
                    div()
                        .min_w_0()
                        .max_w(relative(0.4))
                        .truncate()
                        .text_size(scale.px(11.0))
                        .text_color(rgb(theme::muted_foreground()))
                        .child(project),
                )
                .into_any_element();
        }
        row.child(glyph_box(glyph, color))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .child(
                        div().flex().items_center().gap(px(6.0))
                            .child(crate::ui::behaviors::cut_text("name", name)
                                .min_w_0().flex_1()
                                .text_size(scale.px(13.0))
                                .font_weight(FontWeight::MEDIUM)
                                .when(!resuming, |name| name.text_color(rgb(theme::muted_foreground()))))
                            .child(agent_metadata(scale, format!("pending-agent-{pane}"), model, None)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(scale.px(11.0))
                            .line_height(scale.px(16.0))
                            .text_color(rgb(theme::muted_foreground()))
                            .child(format!("{project}, {status}")),
                    ),
            )
            .into_any_element()
    }
}

/// An Agents row for a session with no live agent (`pending_agents`).
pub(super) struct PendingAgent {
    pub(super) pane: usize,
    pub(super) project: PathBuf,
    pub(super) name: SharedString,
    pub(super) phase: Phase,
    model: Option<String>,
}

/// What a session with no live agent waits for, as the desktop's rows said it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Phase {
    /// Its project hasn't been opened since launch.
    Restored,
    /// Wings ended its idle agent to free memory; showing the pane resumes it.
    Sleeping,
    Resuming,
    /// Its agent didn't show within `RESUME_TIMEOUT`.
    Failed,
    /// Its pane waits for the drive of this name.
    Mounting(String),
}

impl Phase {
    fn label(&self) -> String {
        match self {
            Phase::Restored => "starts when you open it".into(),
            Phase::Sleeping => "sleeping".into(),
            Phase::Resuming => "resuming…".into(),
            Phase::Failed => "couldn't resume".into(),
            Phase::Mounting(drive) => format!("waiting for the drive “{drive}”"),
        }
    }
}

/// The narrowest sidebar whose agent rows show the account's badge.
const ACCOUNT_BADGE_MIN_SIDEBAR: f32 = 230.0;

/// The Claude Code account a session runs under, after its name: a small quiet pill that never takes more than half the
/// line, so the name keeps the rest.
pub(super) fn account_badge(name: SharedString) -> Div {
    crate::ui::badge(
        crate::ui::Variant::Outline,
        None,
        true,
        div().min_w_0().truncate().child(name),
    )
    .max_w(relative(0.5))
    .text_color(rgb(theme::muted_foreground()))
}

/// The state stays still. Elapsed time has its own live slot at the row's right.
fn status(agent: &Agent) -> String {
    let label = agents::state_label(agent.state).to_lowercase();
    match (agent.state, agent.state_since) {
        (AgentState::Blocked, _) => match &agent.waiting_for {
            Some(what) => format!("{label}: {what}"),
            None => label,
        },
        _ => label,
    }
}

fn model_flag(args: &[String]) -> Option<String> {
    args.iter().enumerate().find_map(|(at, arg)| {
        arg.strip_prefix("--model=").or_else(|| (arg == "--model").then(|| args.get(at + 1).map(String::as_str)).flatten())
    }).filter(|model| !model.is_empty()).map(compact_model)
}

fn compact_model(model: &str) -> String {
    let lower = model.to_lowercase();
    ["opus", "sonnet", "haiku"].into_iter().find(|name| lower.contains(name))
        .map(str::to_owned).unwrap_or_else(|| model.to_owned())
}

pub(super) fn age(since: u64, now: u64) -> String {
    let seconds = now.saturating_sub(since) / 1000;
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3600 => format!("{}m", seconds / 60),
        3600..86400 => format!("{}h", seconds / 3600),
        _ => format!("{}d", seconds / 86400),
    }
}

fn agent_metadata(scale: Scale, name: String, model: Option<String>, since: Option<u64>) -> Div {
    div().flex_none().flex().items_center().gap(px(4.0))
        .text_size(scale.px(11.0)).line_height(scale.px(16.0))
        .font_family(crate::fonts::MONO).font_weight(FontWeight::NORMAL)
        .text_color(rgb(theme::muted_foreground()))
        .children(model.map(|model| crate::ui::behaviors::cut_text("model", model).max_w(scale.px(58.0))))
        .children(since.map(|since| {
            let said = move || -> SharedString { age(since, now_ms()).into() };
            div().relative().w(scale.px(28.0)).h(scale.px(16.0)).text_right()
                .child(div().text_color(gpui::transparent_black()).child(said()))
                .child(crate::ui::count_slot(name, said))
        }))
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_millis() as u64)
}

/// A tab agent's state, as `setAgent` checked it.
pub(super) fn tab_state(state: &str) -> AgentState {
    match state {
        "working" => AgentState::Working,
        "blocked" => AgentState::Blocked,
        "done" => AgentState::Done,
        _ => AgentState::Idle,
    }
}

/// An agent's icon and its color, as the desktop's `PaneIcon` draws it.
fn glyph(kind: AgentKind) -> (Icon, u32) {
    let id = match kind {
        AgentKind::Claude => "claude",
        AgentKind::Opencode => "opencode",
        _ => "",
    };
    crate::icons::provider_mark(id).unwrap_or((Icon::Terminal, theme::foreground()))
}

/// A tab agent's icon and color: the provider mark its page names, else Claude's.
fn tab_glyph(mark: Option<&str>) -> (Icon, u32) {
    mark.and_then(crate::icons::provider_mark).unwrap_or_else(|| glyph(AgentKind::Claude))
}

/// The button every sidebar row is: laid out, padded, in the open row's look or a hover, and in the blocked colour
/// when the agent needs you. `here` is the open row's project color. The caller adds what makes the row its own
/// (clicks, spots).
fn row_frame(
    id: impl Into<gpui::ElementId>,
    label: String,
    card: bool,
    here: Option<u32>,
    blocked: bool,
) -> gpui::Stateful<Div> {
    row_frame_with(id, label, if card { 8.0 } else { 6.0 }, if card { HAIRLINE } else { 0 }, here, blocked)
}

/// `row_frame` with its padding and border given, for the slim row, which is tighter and has no hairline.
fn row_frame_with(
    id: impl Into<gpui::ElementId>,
    label: String,
    py: f32,
    border: u32,
    here: Option<u32>,
    blocked: bool,
) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .flex()
        .items_center()
        .gap(px(10.0))
        .px(px(8.0))
        .py(px(py))
        .border_1()
        .border_color(rgba(border))
        .rounded(px(theme::RADIUS))
        .cursor_pointer()
        .when_some(here, crate::ui::material::row_current)
        .when(here.is_none() && !blocked, |row| row.hover(|style| crate::ui::material::hovered(style)))
        .when(blocked, |row| row.bg(rgba(blocked_row())).hover(|style| style.bg(rgba(blocked_row_hover()))))
}

/// The row's icon, in the same 16px box in every kind of row.
fn glyph_box(icon_kind: Icon, color: u32) -> Div {
    div().size(px(16.0)).flex_none().flex().items_center().justify_center().child(icon(icon_kind, 14.0, color))
}

/// An agent's name in a row, bold while it has something you haven't seen. `unread_spot` is that mark's spot name.
fn row_name(scale: Scale, name: impl Into<SharedString>, unread: bool, unread_spot: String) -> gpui::Stateful<Div> {
    crate::ui::behaviors::cut_text("name", name)
        .min_w_0()
        .flex_1()
        .text_size(scale.px(13.0))
        .font_weight(if unread { FontWeight::BOLD } else { FontWeight::MEDIUM })
        .when(unread, |name| name.children(crate::ui::spot(move || unread_spot)))
}

/// What differs between the lines of an agent's row and a tab agent's.
struct RowLines {
    scale: Scale,
    name: AnyElement,
    /// Model and age, at the end of the name line.
    meta: Div,
    project: String,
    /// The project's color (`project_color`), marked before its name; none for a one-off terminal's agent.
    tint: Option<u32>,
    dot: AnyElement,
    status: String,
    /// The badge at the end of the status line, when there is room for it.
    account: Option<AnyElement>,
    /// What the agent just did, with the spot name that marks it, if the row has one.
    summary: Option<(String, Option<String>)>,
}

/// The two or three lines beside the icon: name and metadata, project and state, and the summary.
fn row_lines(parts: RowLines) -> Div {
    let RowLines { scale, name, meta, project, tint, dot, status, account, summary } = parts;
    div()
        .min_w_0()
        .flex_1()
        .flex()
        .flex_col()
        .child(div().flex().items_center().gap(px(6.0)).child(name).child(meta))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .min_w_0()
                .text_size(scale.px(11.0))
                .line_height(scale.px(16.0))
                .text_color(rgb(theme::muted_foreground()))
                .children(tint.map(|color| div().size(px(8.0)).flex_none().rounded(px(2.0)).bg(rgb(color))))
                .child(div().min_w_0().truncate().child(project))
                .child(dot)
                .child(div().min_w_0().truncate().child(status))
                .children(account),
        )
        // What the agent just did, from Settings' model, in the full muted colour: at 70% it read 3.7:1 in Dark and 2.7:1
        // in Light, under the 4.5:1 small text needs.
        .children(summary.map(|(summary, spot)| {
            div()
                .min_w_0()
                .truncate()
                .text_size(scale.px(11.0))
                .line_height(scale.px(16.0))
                .text_color(rgb(theme::muted_foreground()))
                .children(spot.and_then(|spot| crate::ui::spot(move || spot)))
                .child(summary)
        }))
}

/// How an agent is drawn: a row of the Agents section, or a card of the Sessions list.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Shape {
    Row,
    Card,
}

/// Where an agent row's agent runs: a pane of a project's tab, or one of the sidebar's one-off terminals by its key.
#[derive(Clone, Copy)]
pub(super) enum At {
    Pane(usize),
    Loose(usize),
}

impl At {
    fn pane(self) -> Option<usize> {
        match self {
            At::Pane(pane) => Some(pane),
            At::Loose(_) => None,
        }
    }
}

/// The terminals' agents in the order their panes were made, whatever each is doing.
fn in_place(agents: &std::collections::HashMap<usize, Agent>) -> Vec<(usize, &Agent)> {
    let mut agents: Vec<(usize, &Agent)> = agents.iter().map(|(pane, agent)| (*pane, agent)).collect();
    agents.sort_by_key(|(pane, _)| *pane);
    agents
}

#[cfg(test)]
mod tests {
    use super::{AgentKind, Icon, age, model_flag, glyph, in_place, tab_glyph};
    use crate::agents::{Agent, AgentState};
    use std::collections::HashMap;

    fn agent(pane: usize, state: AgentState) -> Agent {
        Agent {
            pane_id: pane.to_string(),
            space_id: String::new(),
            pid: 1,
            kind: AgentKind::Claude,
            session_id: None,
            name: None,
            state,
            waiting_for: None,
            args: Vec::new(),
            launcher: None,
            started_at: 0,
            state_since: None,
            direct: true,
            summary: None,
            weak_name: false,
            claude_dir: None,
        }
    }

    #[test]
    fn clicking_an_agent_leaves_the_order_alone() {
        let order = |agents: &HashMap<usize, Agent>| in_place(agents).iter().map(|(pane, _)| *pane).collect::<Vec<_>>();
        let mut agents: HashMap<usize, Agent> = [
            (1, AgentState::Idle),
            (2, AgentState::Working),
            (3, AgentState::Done),
            (4, AgentState::Blocked),
        ]
        .into_iter()
        .map(|(pane, state)| (pane, agent(pane, state)))
        .collect();
        assert_eq!(order(&agents), [1, 2, 3, 4]);
        // Focusing the Done agent turns it Idle (a focused pane never turns Done); it stays third.
        agents.get_mut(&3).unwrap().state = AgentState::Idle;
        assert_eq!(order(&agents), [1, 2, 3, 4]);
    }

    #[test]
    fn opencode_shows_its_own_icon() {
        assert_eq!(glyph(AgentKind::Opencode).0, Icon::Opencode);
        assert_eq!(glyph(AgentKind::Claude).0, Icon::Claude);
        assert_eq!(tab_glyph(Some("antigravity")).0, Icon::Antigravity, "a chat running Antigravity wears its mark");
        assert_eq!(tab_glyph(None).0, Icon::Claude);
    }

    #[test]
    fn sidebar_age_is_compact_and_model_is_only_shown_when_known() {
        assert_eq!(age(0, 400), "0s");
        assert_eq!(age(0, 42_000), "42s");
        assert_eq!(age(0, 7 * 60_000 + 5_000), "7m");
        assert_eq!(age(0, 65 * 60_000), "1h");
        assert_eq!(age(10, 0), "0s");
        assert_eq!(model_flag(&[]), None);
        assert_eq!(model_flag(&["--model".into()]), None);
        assert_eq!(model_flag(&["--model".into(), "claude-opus-4-6".into()]), Some("opus".into()));
        assert_eq!(model_flag(&["--model=sonnet".into()]), Some("sonnet".into()));
        assert_eq!(model_flag(&["--model=gpt-x".into()]), Some("gpt-x".into()));
    }

    #[test]
    fn a_pane_waiting_for_a_drive_names_it_as_one() {
        assert_eq!(super::Phase::Mounting("encrypted".into()).label(), "waiting for the drive “encrypted”");
    }

    /// The open agent's row was a sunk well, dark on the dark sidebar, and didn't read as chosen. It is lit in its
    /// project's color: a fill lighter than the sidebar's ground and an edge in that color, in Dark and in Light.
    #[test]
    fn the_open_row_is_lit_in_its_projects_color() {
        use crate::theme::{self, Theme};
        use gpui::{Hsla, Styled, rgb};
        let color = 0x8fb4ff;
        let lightness = |c: gpui::Rgba| 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
        for which in [Theme::Wings, Theme::Light] {
            theme::set(which, false);
            let mut row = super::row_frame("row", "row".into(), false, Some(color), false);
            let style = row.style();
            let fill = style.background.as_ref().and_then(|fill| fill.color()?.as_solid()).expect("a solid fill");
            let fill = gpui::Rgba::from(fill);
            let ground = gpui::rgb(theme::glass() >> 8);
            let laid = gpui::Rgba {
                r: fill.r * fill.a + ground.r * (1.0 - fill.a),
                g: fill.g * fill.a + ground.g * (1.0 - fill.a),
                b: fill.b * fill.a + ground.b * (1.0 - fill.a),
                a: 1.0,
            };
            assert!(lightness(laid) > lightness(ground), "{which:?}: the open row is darker than the sidebar: {laid:?} on {ground:?}");
            let edge = style.border_color.expect("an edge");
            assert!((edge.h - Hsla::from(rgb(color)).h).abs() < 0.01 && edge.a >= 0.5, "{which:?}: the edge isn't the project's color: {edge:?}");
        }
        theme::set(Theme::Wings, true);
    }
}

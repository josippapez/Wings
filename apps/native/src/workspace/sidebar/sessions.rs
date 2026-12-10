//! The Sessions style of the sidebar: one list of every agent in every project, as cards in the order they were made
//! (so a state change, a click or a project switch never moves one), the sessions that aren't running as slim rows under
//! "Earlier", and the projects under a disclosure. The cards are the Agents section's own rows (`agent_list`) laid
//! out another way, so a click, the menu, the labels and the tooltips are the same.

use std::{
    cmp::Reverse,
    collections::HashMap,
    path::{Path, PathBuf},
};

use gpui::{AnyElement, Context, Role, div, prelude::*, px, relative, rgb, rgba};

use crate::{
    agents::AgentState,
    icons::{Icon, icon},
    theme,
    ui::{self, ButtonSize, motion},
    workspace::{
        HAIRLINE, NotifyWorkspace, Workspace,
        agent_list::{At, Shape, age, tab_state},
    },
};

use super::{
    AgentKey, GroupBy,
    activity::creation,
    arrivals::{self, Snap},
    order::{Sort, natural},
    recent::Past,
    style::group_label,
    text::Scale,
};

/// What a card shows, from the row it stands in for.
pub(in crate::workspace) struct CardParts {
    pub(in crate::workspace) glyph: (Icon, u32),
    pub(in crate::workspace) name: AnyElement,
    pub(in crate::workspace) age: AnyElement,
    pub(in crate::workspace) state: AgentState,
    /// The name of the state's live slot (the spinner while it works).
    pub(in crate::workspace) slot: String,
    pub(in crate::workspace) line2: String,
    /// What it is doing or waits on, and where its spot is named.
    pub(in crate::workspace) line3: Option<(String, String)>,
}

/// The inside of a card: the agent's icon, its name, its state and its age; then its project and branch; then, while it
/// works or waits, what it does.
pub(in crate::workspace) fn card(scale: Scale, parts: CardParts) -> AnyElement {
    let CardParts { glyph, name, age, state, slot, line2, line3 } = parts;
    div()
        .min_w_0()
        .flex_1()
        .flex()
        .flex_col()
        .gap(px(1.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(div().size(px(16.0)).flex_none().flex().items_center().justify_center().child(icon(glyph.0, 14.0, glyph.1)))
                .child(name)
                .child(ui::status_dot_slot(state, slot))
                .child(age),
        )
        // Under the name: the icon's 16px and the 8px after it.
        .child(
            div()
                .pl(px(24.0))
                .min_w_0()
                .truncate()
                .text_size(scale.px(11.0))
                .line_height(scale.px(16.0))
                .text_color(rgb(theme::muted_foreground()))
                .child(line2),
        )
        .children(line3.map(|(text, spot)| {
            div()
                .pl(px(24.0))
                .min_w_0()
                .truncate()
                .text_size(scale.px(11.0))
                .line_height(scale.px(16.0))
                .text_color(rgba(theme::muted_foreground() << 8 | 0xb3))
                .children(ui::spot(|| spot))
                .child(text)
        }))
        .into_any_element()
}

/// A running agent in the list, with what the order and the groups go by.
struct Live {
    state: AgentState,
    project: String,
    /// Where its project stands in the sidebar's order.
    rank: usize,
    /// When it was made, for Group by date.
    at: u64,
    keys: SortKeys,
    key: AgentKey,
    snap: Snap,
    card: AnyElement,
}

/// What the sidebar's sort orders a session by, besides when it was made.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct SortKeys {
    newest: Reverse<(bool, u64, (u64, u8, usize))>,
    name: String,
    /// When its state last changed, else when it was made.
    active: u64,
    /// When its project was added to the sidebar.
    added: u64,
}

impl SortKeys {
    fn newest(seq: Option<u64>, created: (u64, u8, usize)) -> Reverse<(bool, u64, (u64, u8, usize))> {
        Reverse((seq.is_none(), seq.unwrap_or(0), created))
    }
}

/// Orders sessions as the sidebar's sort says. Manual keeps the newest first, and every other sort falls back to it on a tie.
fn sort_sessions<T>(items: &mut [T], sort: Sort, keys: impl Fn(&T) -> &SortKeys) {
    items.sort_by(|a, b| {
        let (a, b) = (keys(a), keys(b));
        match sort {
            Sort::Manual => std::cmp::Ordering::Equal,
            Sort::Added => b.added.cmp(&a.added),
            Sort::Worked => b.active.cmp(&a.active),
            Sort::Name => natural(&a.name, &b.name),
        }
        .then_with(|| a.newest.cmp(&b.newest))
    });
}

/// Which day group a session made `days` days ago is in.
fn date_group(days: i64) -> (usize, &'static str) {
    match days {
        ..=0 => (0, "Today"),
        1 => (1, "Yesterday"),
        2..=6 => (2, "Earlier this week"),
        _ => (3, "Older"),
    }
}

fn days_ago(at: u64, now: u64) -> i64 {
    use chrono::{DateTime, Local};
    let day = |ms: u64| DateTime::from_timestamp_millis(ms as i64).map(|time| time.with_timezone(&Local).date_naive());
    match (day(at), day(now)) {
        (Some(at), Some(now)) => (now - at).num_days(),
        _ => 0,
    }
}

fn status_group(state: AgentState) -> (usize, &'static str) {
    match state {
        AgentState::Blocked => (0, "Needs you"),
        AgentState::Working => (1, "Working"),
        AgentState::Done | AgentState::Idle => (2, "Ready"),
    }
}

impl Workspace {
    /// A card's second line: the project, and its branch or worktree when the sidebar already knows it.
    pub(in crate::workspace) fn card_place(&self, project: &str, path: Option<&Path>) -> String {
        let branch = path.and_then(|path| {
            self.side
                .git
                .status
                .get(path)
                .and_then(|status| status.branch.clone())
                .or_else(|| self.projects.iter().find(|entry| entry.path == path).and_then(|entry| entry.branch.clone()))
        });
        match branch {
            Some(branch) => format!("{project} · {branch}"),
            None => project.to_owned(),
        }
    }

    /// Where each project stands in the sidebar's order, as listed.
    fn project_ranks(&self) -> HashMap<PathBuf, usize> {
        let order = self.project_order();
        order
            .shown
            .into_iter()
            .chain(order.older)
            .enumerate()
            .map(|(rank, index)| (self.projects[index].path.clone(), rank))
            .collect()
    }

    /// Every agent that runs, as cards, in no order yet.
    fn live_sessions(&self, cx: &mut Context<Self>) -> Vec<Live> {
        let (focused, shown_loose) = (self.focused_pane(), self.loose_page());
        let ranks = self.project_ranks();
        let now = super::now_ms();
        let mut live = Vec::new();
        let mut add = |key: AgentKey,
                       started: u64,
                       state,
                       since: Option<u64>,
                       name: Option<String>,
                       project: String,
                       path: Option<&Path>,
                       snap: Snap,
                       card: AnyElement| {
            let placed = self.placed(key);
            let (seq, created) = (placed.map(|placed| placed.seq), creation(key, started));
            let at = placed.map(|placed| placed.at).unwrap_or(if started > 0 { started } else { now });
            let added = path
                .and_then(|path| self.projects.iter().find(|entry| entry.path == path))
                .and_then(|entry| entry.added)
                .unwrap_or(0);
            live.push(Live {
                state,
                rank: path.and_then(|path| ranks.get(path)).copied().unwrap_or(usize::MAX),
                keys: SortKeys {
                    newest: SortKeys::newest(seq, created),
                    name: name.unwrap_or_else(|| project.clone()),
                    active: since.unwrap_or(at),
                    added,
                },
                project,
                at,
                key,
                snap,
                card,
            });
        };
        for (pane, agent) in &self.agents {
            let at = At::Pane(*pane);
            let project = self.agent_project(at, agent, cx);
            let card = self.agent_entry(at, agent, focused == Some(*pane), Shape::Card, cx);
            add(
                AgentKey::Pane(*pane),
                agent.started_at,
                agent.state,
                agent.state_since,
                agent.name.clone(),
                project,
                Some(Path::new(&agent.space_id)),
                Snap::Pane(*pane, agent.clone()),
                card,
            );
        }
        for (key, agent) in &self.loose_agents {
            let at = At::Loose(*key);
            let project = self.agent_project(at, agent, cx);
            let card = self.agent_entry(at, agent, shown_loose == Some(*key), Shape::Card, cx);
            add(AgentKey::Loose(*key), agent.started_at, agent.state, agent.state_since, agent.name.clone(), project, None, Snap::Loose(*key, agent.clone()), card);
        }
        for (path, tab, agent) in self.tab_agents() {
            let state = tab_state(&agent.state);
            let project = self.tab_agent_project(&path);
            let name = Some(agent.name.clone()).filter(|name| !name.is_empty());
            let snap = Snap::Tab(path.clone(), tab, agent.clone(), state);
            let card = self.tab_agent_entry(path.clone(), tab, agent, state, Shape::Card, cx);
            add(AgentKey::Tab(tab), 0, state, None, name, project, Some(&path), snap, card);
        }
        live
    }

    /// The cards under their group's label, or in one run with none, a card that is new rising in and one that went
    /// fading where it was.
    fn grouped(&self, mut live: Vec<Live>, cx: &mut Context<Self>) -> Vec<(Option<(String, usize)>, Vec<AnyElement>)> {
        sort_sessions(&mut live, self.side.sort, |session| &session.keys);
        let by = self.side.group;
        type Row = (AgentKey, Snap, AnyElement);
        let mut groups: Vec<(Option<(String, usize)>, Vec<Row>)> = if by == GroupBy::Flat {
            vec![(None, live.into_iter().map(|session| (session.key, session.snap, session.card)).collect())]
        } else {
            let now = super::now_ms();
            // Each group's place among the groups, its label and its cards, which keep the sort's order.
            let mut groups: Vec<((usize, String), Vec<Row>)> = Vec::new();
            for session in live {
                let key = match by {
                    GroupBy::Status => {
                        let (at, label) = status_group(session.state);
                        (at, label.to_owned())
                    }
                    GroupBy::Date => {
                        let (at, label) = date_group(days_ago(session.at, now));
                        (at, label.to_owned())
                    }
                    _ => (session.rank, session.project.clone()),
                };
                let row = (session.key, session.snap, session.card);
                match groups.iter_mut().find(|(group, _)| *group == key) {
                    Some((_, cards)) => cards.push(row),
                    None => groups.push((key, vec![row])),
                }
            }
            groups.sort_by(|(a, _), (b, _)| a.cmp(b));
            groups.into_iter().map(|((_, label), cards)| (Some((label, cards.len())), cards)).collect()
        };
        let rows = groups.iter().flat_map(|(_, rows)| rows.iter().map(|(key, snap, _)| (*key, snap.clone()))).collect();
        let plan = self.side.arrivals.sessions.track(rows, cx.background_executor().now());
        if plan.fresh {
            self.after_exit(motion::ROW_OUT, cx);
        }
        if groups.is_empty() {
            groups.push((None, Vec::new()));
        }
        let (last, mut at) = (groups.len() - 1, 0);
        groups
            .into_iter()
            .enumerate()
            .map(|(group, (label, rows))| {
                let mut cards = Vec::new();
                for (key, _, card) in rows {
                    cards.extend(plan.ghosts_at("sessions", at, |snap| self.agent_ghost(snap, Shape::Card, cx)));
                    cards.push(plan.row("sessions", &key, &arrivals::key_label(key), card));
                    at += 1;
                }
                if group == last {
                    cards.extend(plan.ghosts_at("sessions", at, |snap| self.agent_ghost(snap, Shape::Card, cx)));
                }
                (label, cards)
            })
            .collect()
    }

    /// "Sessions" and its count, with the style button and the button for a new terminal.
    fn sessions_header(&self, count: usize, cx: &mut Context<Self>) -> AnyElement {
        div()
            .h(px(32.0))
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .pl(px(16.0))
            .pr(px(8.0))
            .text_size(Scale::of(cx).px(12.0))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(rgb(theme::muted_foreground()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child("Sessions")
                    .child(div().font_weight(gpui::FontWeight::NORMAL).child(count.to_string())),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(self.style_button(cx))
                    .when(!self.welcome, |buttons| {
                        buttons.child(
                            ui::icon_button("new-session", Icon::Plus, "New terminal", ButtonSize::Xs)
                                .on_click(cx.listener(|this, _, window, cx| this.new_terminal(window, cx))),
                        )
                    }),
            )
            .into_any_element()
    }

    /// The Sessions style's part of the sidebar: its heading, the list that scrolls, and the projects under a disclosure.
    pub(super) fn sessions_parts(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let scale = Scale::of(cx);
        let pending = self.pending_agents(cx.background_executor().now());
        let live = self.live_sessions(cx);
        let count = live.len() + pending.len();
        let focused = self.focused_pane();
        let mut list = div()
            .id("sessions")
            .role(Role::List)
            .aria_label("Sessions")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .px(px(8.0))
            .pb(px(8.0))
            .overflow_y_scroll();
        let running = self.running_session_ids();
        let past: Vec<_> = self.side.recent.rows.iter().filter(|past| !running.contains(&past.session.id)).collect();
        if count == 0 && past.is_empty() {
            list = list.child(
                div()
                    .px(px(8.0))
                    .text_size(scale.px(12.0))
                    .line_height(scale.px(18.0))
                    .text_color(rgb(theme::muted_foreground()))
                    .children(ui::spot(|| "sessions-empty".into()))
                    .child("No sessions yet. Start Claude in a terminal or a chat and it shows here."),
            );
        }
        for (label, cards) in self.grouped(live, cx) {
            if let Some((label, count)) = label {
                list = list.child(group_label(scale, &label, count));
            }
            list = list.children(cards);
        }
        if !pending.is_empty() {
            let open = self.side.earlier_open;
            let earlier = pending.len();
            list = list.child(
                div()
                    .id("earlier-sessions")
                    .role(Role::Button)
                    .aria_label(format!("Earlier, {earlier}"))
                    .aria_expanded(open)
                    .mt(px(4.0))
                    .h(px(24.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .px(px(8.0))
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .text_size(scale.px(11.0))
                    .text_color(rgb(theme::muted_foreground()))
                    .hover(|style| crate::ui::material::hovered(style))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.side.earlier_open = !this.side.earlier_open;
                        this.flip_disclosure("earlier", this.side.earlier_open, cx);
                        this.save(cx);
                        cx.notify_workspace();
                    }))
                    .children(ui::spot(|| "earlier-sessions".into()))
                    .child(crate::icons::disclosure("earlier-sessions", open, 12.0, theme::muted_foreground()))
                    .child("Earlier")
                    .child(earlier.to_string()),
            );
            let now = cx.background_executor().now();
            let body = self.disclosure_body("earlier", open, 4.0, false, now, || {
                pending.into_iter().map(|row| self.pending_entry(row, focused, Shape::Card, cx)).collect()
            });
            list = list.children(body);
        }
        if !past.is_empty() {
            let (shown, now) = (self.side.recent.shown(), super::now_ms());
            let more = past.len() > shown || self.side.recent.total > self.side.recent.rows.len();
            list = list.child(group_label(scale, "Recent", past.len().min(shown)));
            for (at, row) in past.into_iter().take(shown).enumerate() {
                list = list.child(recent_row(scale, at, row, now, cx));
            }
            if more {
                list = list.child(
                    div()
                        .id("recent-more")
                        .role(Role::Button)
                        .h(scale.px(28.0))
                        .flex_none()
                        .flex()
                        .items_center()
                        .px(px(8.0))
                        .rounded(px(6.0))
                        .cursor_pointer()
                        .text_size(scale.px(12.0))
                        .text_color(rgb(theme::muted_foreground()))
                        .hover(|style| crate::ui::material::hovered(style).text_color(rgb(theme::foreground())))
                        .on_click(cx.listener(|this, _, _, cx| this.show_more_recent(cx)))
                        .children(ui::spot(|| "recent-more".into()))
                        .child("Show more"),
                );
            }
        }
        vec![self.sessions_header(count, cx), list.into_any_element(), self.projects_part(cx)]
    }

    /// The "Projects" disclosure under the list: closed at first, and its rows are the project list's.
    fn projects_part(&self, cx: &mut Context<Self>) -> AnyElement {
        let scale = Scale::of(cx);
        let open = self.side.projects_open;
        if !open {
            self.side.arrivals.projects.forget();
        }
        let tops = self.projects.iter().filter(|project| !project.child).count();
        div()
            .flex_none()
            .flex()
            .flex_col()
            .min_h_0()
            .max_h(relative(0.5))
            // The Agents section's `mx-2 border-t pt-2`: the line stops 8px short of each side.
            .mx(px(8.0))
            .pt(px(4.0))
            .border_t_1()
            .border_color(rgba(HAIRLINE))
            .child(
                div()
                    .id("sessions-projects")
                    .role(Role::Button)
                    .aria_label(format!("Projects, {tops}"))
                    .aria_expanded(open)
                    .h(px(24.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .px(px(8.0))
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .text_size(scale.px(11.0))
                    .text_color(rgb(theme::muted_foreground()))
                    .hover(|style| crate::ui::material::hovered(style))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.side.projects_open = !this.side.projects_open;
                        this.flip_disclosure("projects", this.side.projects_open, cx);
                        this.save(cx);
                        cx.notify_workspace();
                    }))
                    .children(ui::spot(|| "sessions-projects".into()))
                    .child(crate::icons::disclosure("sessions-projects", open, 12.0, theme::muted_foreground()))
                    .child("Projects")
                    .child(tops.to_string()),
            )
            .children({
                let now = cx.background_executor().now();
                self.disclosure_body("projects", open, 0.0, true, now, || vec![
                    div()
                        .id("sidebar")
                        .role(Role::Navigation)
                        .aria_label("Projects")
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .gap(px(1.0))
                        .pb(px(4.0))
                        .overflow_y_scroll()
                        .track_scroll(&self.side.scroll)
                        .children(self.project_rows(self.project_order(), cx))
                        .into_any_element(),
                ])
            })
            .into_any_element()
    }
}

/// A past session: one line, its title, and its folder and age muted on the right. A click resumes it where it started.
fn recent_row(scale: Scale, at: usize, past: &Past, now: u64, cx: &mut Context<Workspace>) -> AnyElement {
    let session = past.session.clone();
    let id = past.session.id.clone();
    let (glyph, color) = crate::icons::provider_mark(match past.agent() {
        wings_agents::history::Agent::Claude => "claude",
        wings_agents::history::Agent::OpenCode => "opencode",
    })
    .expect("a provider mark");
    let mark = icon(glyph, 14.0, color);
    crate::ui::material::row_hover(
        div()
            .id(("recent-session", at))
            .role(Role::Button)
            .aria_label(format!("{}, {}", past.title, past.place))
            .h(scale.px(28.0))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.0))
            .px(px(9.0))
            .rounded(px(6.0))
            .cursor_pointer(),
    )
    .on_click(cx.listener(move |this, _, window, cx| this.resume_past(&session, window, cx)))
    .children(ui::spot(move || format!("recent-session:{id}")))
    .child(div().size(px(16.0)).flex_none().flex().items_center().justify_center().child(mark))
    .child(
        ui::behaviors::cut_text(("recent-title", at), past.title.clone())
            .flex_1()
            .text_size(scale.px(12.0))
            .line_height(scale.px(16.0)),
    )
    .child(
        div()
            .min_w_0()
            .max_w(relative(0.25))
            .truncate()
            .text_size(scale.px(11.0))
            .text_color(rgb(theme::muted_foreground()))
            .child(past.place.clone()),
    )
    .child(
        div()
            .flex_none()
            .text_size(scale.px(11.0))
            .text_color(rgb(theme::muted_foreground()))
            .child(age(past.at, now)),
    )
    .into_any_element()
}

/// Made-up sessions and choices for the offscreen scenes (`examples/shot.rs`), never the user's.
#[cfg(feature = "test-support")]
impl Workspace {
    /// Up to six agents of mixed kinds and states with long names over three projects and one sleeping session; or none.
    pub fn sample_sessions(&mut self, agents: usize, cx: &mut Context<Self>) {
        use crate::agents::{Agent, AgentKind};
        let path = |name: &str| self.projects.iter().find(|entry| entry.name == name).map(|entry| entry.path.clone());
        let (Some(web), Some(api), Some(login)) = (path("acme-web"), path("acme-api"), path("acme-web-login")) else { return };
        self.agents.clear();
        if agents > 0 {
            let (now, minute) = (super::now_ms(), 60_000u64);
            let sessions = [
                (900, &web, AgentKind::Claude, AgentState::Blocked, "Approve the migration to the new billing provider before we deploy", Some("Run pnpm db:migrate?"), None, 120 * minute),
                (901, &web, AgentKind::Claude, AgentState::Working, "Review API changes", None, Some("Reading src/routes/checkout.ts"), 10 * minute),
                (902, &api, AgentKind::Opencode, AgentState::Working, "Fix the flaky retry test in the payments worker queue", None, Some("Running cargo test payments::retry"), 300 * minute),
                (903, &api, AgentKind::Claude, AgentState::Done, "Update the OpenAPI schema", None, None, 26 * 60 * minute),
                (904, &login, AgentKind::Claude, AgentState::Idle, "Login redirect loop", None, None, 3 * 24 * 60 * minute),
                (905, &web, AgentKind::Claude, AgentState::Idle, "Tidy", None, None, 40 * minute),
            ];
            for (pane, project, kind, state, name, waiting_for, summary, ago) in sessions.into_iter().take(agents) {
                self.agents.insert(pane, Agent {
                    pane_id: pane.to_string(), space_id: project.to_string_lossy().into_owned(), pid: 1, kind,
                    session_id: None, name: Some(name.into()), state, waiting_for: waiting_for.map(Into::into),
                    args: Vec::new(), launcher: None, started_at: now - ago, state_since: Some(now - ago / 2),
                    direct: true, summary: summary.map(Into::into), weak_name: false, claude_dir: None,
                });
            }
            if let Some(open) = self.focused_pane().and_then(|pane| self.panes.get_mut(&pane)) {
                open.session = Some(crate::saved::SavedSession {
                    kind: crate::saved::SessionKind::Claude, id: "sample".into(), args: Vec::new(),
                    name: Some("Refactor the sidebar spacing".into()), launcher: None,
                });
                open.asleep = true;
            }
        }
        self.sync_sidebar_activity();
        let (now, minute) = (super::now_ms(), 60_000u64);
        let titles = [
            ("acme-web", "Add a dark mode toggle to the settings page", 12),
            ("acme-api", "Why does the retry queue stall after a deploy?", 95),
            ("acme-web-login", "Login redirect loop", 5 * 60),
            ("acme-web", "Tidy", 26 * 60),
            ("acme-api", "Write the migration for the billing provider switch and its rollback", 30 * 60),
        ];
        self.side.recent.rows = (0..18)
            .map(|n| {
                let (project, title, ago) = titles[n % titles.len()];
                super::recent::Past {
                    session: crate::workspace::history::SessionRef {
                        id: format!("sample-{n}"), cwd: format!("/work/{project}"),
                        agent: if n % 4 == 3 { wings_agents::history::Agent::OpenCode } else { wings_agents::history::Agent::Claude },
                        transcript: None,
                    },
                    title: title.into(), place: project.into(), at: now - ago * minute * (n as u64 / 5 + 1),
                }
            })
            .collect();
        self.side.recent.total = 40;
        cx.notify_workspace();
    }

    /// The style, grouping, width and disclosures the scenes show.
    pub fn sample_sidebar(&mut self, sessions: bool, group: &str, width: f32, projects_open: bool, cx: &mut Context<Self>) {
        self.side.style = if sessions { super::SidebarStyle::Sessions } else { super::SidebarStyle::Projects };
        self.side.group = GroupBy::parse(Some(group));
        self.side.width = width;
        self.side.projects_open = projects_open;
        cx.notify_workspace();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_fall_in_today_yesterday_this_week_and_older() {
        let named: Vec<_> = [0, 1, 2, 6, 7, 40].map(|days| date_group(days).1).into();
        assert_eq!(named, ["Today", "Yesterday", "Earlier this week", "Earlier this week", "Older", "Older"]);
    }

    #[test]
    fn the_unplaced_come_first_then_the_latest_placed() {
        let key = |seq: Option<u64>, started: u64, id: usize| SortKeys::newest(seq, creation(AgentKey::Pane(id), started));
        let mut order = [(Some(1), 5, 1), (Some(3), 1, 2), (None, 9, 3), (None, 2, 4), (Some(2), 7, 5)];
        order.sort_by_key(|&(seq, started, id)| key(seq, started, id));
        assert_eq!(order.map(|(_, _, id)| id), [3, 4, 2, 5, 1]);
    }
}

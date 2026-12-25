//! Agent status for the pane headers, tabs and sidebar: which agent each pane runs and what it's
//! doing, from the desktop app's detector.

use crate::workspace::NotifyWorkspace;
use std::{collections::HashMap, path::PathBuf};

use gpui::{App, Context, SharedString, Task};
use wings_spaces::claude_accounts;

use crate::{
    agents::{self, Agent, AgentKind, AgentState, PaneProbe, Scan, Watcher},
    saved::{SavedSession, SessionKind},
    transcripts,
};

use super::{Active, Workspace};

impl Workspace {
    /// Checks the panes every half second, like the desktop app, for as long as the window lives. With `transcripts`,
    /// the transcripts of the Claude sessions found are followed as well, for the plugins that read them.
    pub(super) fn detect(
        claude_dir: PathBuf,
        transcripts: bool,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let followed = transcripts.then(|| transcripts::Watcher::start(claude_dir.clone()));
        let watcher = Watcher::start(claude_dir);
        let activity = watcher.activity();
        let turns = watcher.turns();
        let told = cx.spawn(async move |this, cx| {
            while let Ok(turn) = turns.recv().await {
                if this.update(cx, |this, cx| this.publish_turn(&turn, cx)).is_err() {
                    break;
                }
            }
        });
        let announce = cx.spawn(async move |this, cx| {
            while let Ok(first) = activity.recv().await {
                cx.background_executor().timer(agents::ACTIVITY_BURST).await;
                let mut sessions = vec![first];
                while let Ok(next) = activity.try_recv() {
                    sessions.push(next);
                }
                sessions.sort();
                sessions.dedup();
                if this
                    .update(cx, |this, _| this.publish_agent_activity(&sessions))
                    .is_err()
                {
                    break;
                }
            }
        });
        cx.spawn(async move |this, cx| {
            // Stops with the detection.
            let _announce = announce;
            let _told = told;
            loop {
                let Ok(every) = this.update(cx, |this, _| this.detect_every()) else {
                    break;
                };
                cx.background_executor().timer(every).await;
                let Ok((panes, focused)) = this.update(cx, |this, cx| this.probes(cx)) else {
                    break;
                };
                let Some(scan) = watcher.scan(panes, focused).await else {
                    break;
                };
                if this.update(cx, |this, cx| this.apply(scan, cx)).is_err() {
                    break;
                }
                if let Some(followed) = &followed {
                    let Ok(sessions) = this.update(cx, |this, _| this.claude_sessions()) else {
                        break;
                    };
                    let Some(lines) = followed.poll(sessions).await else {
                        break;
                    };
                    if this
                        .update(cx, |this, _| this.publish_transcripts(lines))
                        .is_err()
                    {
                        break;
                    }
                }
            }
        })
    }

    /// Half a second while you can see Wings or an agent runs; `agents::IDLE_EVERY` while Wings is behind other apps and
    /// no pane runs an agent, so a newly started agent shows up at most that late, and the first check after Wings comes
    /// to the front is at most that late too.
    pub(super) fn detect_every(&self) -> std::time::Duration {
        detect_interval(self.window_active, !self.agents.is_empty() || !self.loose_agents.is_empty())
    }

    /// Every pane in every project, and the one you're looking at while the window has focus,
    /// which never turns Done.
    pub(super) fn probes(&self, cx: &App) -> (Vec<PaneProbe>, Option<String>) {
        let mut projects = HashMap::new();
        for (path, tab) in self.all_terminal_tabs() {
            for pane in tab.layout.panes() {
                projects.insert(pane, path.to_string_lossy().into_owned());
            }
        }
        let mut probes: Vec<PaneProbe> = self
            .panes
            .iter()
            .filter_map(|(id, pane)| {
                let view = pane.view.as_ref().ok()?.read(cx);
                Some(PaneProbe {
                    pane_id: id.to_string(),
                    space_id: projects.get(id)?.clone(),
                    shell_pid: view.process_id(),
                    foreground_pid: view.foreground_pid(),
                    title: view.title().unwrap_or_default(),
                    codex_status: None,
                })
            })
            .collect();
        // The sidebar's one-off terminals belong to no project, and the Agents list shows theirs all the same.
        #[cfg(unix)]
        probes.extend(self.loose.iter().map(|quick| {
            let view = quick.view().read(cx);
            PaneProbe {
                pane_id: loose_pane(quick.key),
                space_id: crate::terminal_server::LOOSE.to_owned(),
                shell_pid: view.process_id(),
                foreground_pid: view.foreground_pid(),
                title: view.title().unwrap_or_default(),
                codex_status: None,
            }
        }));
        let focused = match (self.loose_page(), self.shown.active) {
            (Some(key), _) if self.window_active => Some(loose_pane(key)),
            (None, Active::Terminal(id)) if self.window_active => self
                .shown
                .terminals
                .iter()
                .find(|tab| tab.id == id)
                .map(|tab| tab.focused.to_string()),
            _ => None,
        };
        (probes, focused)
    }

    pub(super) fn apply(&mut self, mut scan: Scan, cx: &mut Context<Self>) {
        // Generated names and summaries, from memory: the model runs on its own thread.
        if let Some(ai) = &self.ai {
            ai.observe(&mut scan.agents);
        }
        let by_pane = |id: &str| id.parse::<usize>().ok();
        let (loose, agents): (Vec<Agent>, Vec<Agent>) = scan
            .agents
            .into_iter()
            .partition(|agent| loose_key(&agent.pane_id).is_some());
        let agents: HashMap<usize, Agent> = agents
            .into_iter()
            .filter_map(|agent| Some((by_pane(&agent.pane_id)?, agent)))
            .collect();
        let loose: HashMap<usize, Agent> = loose
            .into_iter()
            .filter_map(|agent| Some((loose_key(&agent.pane_id)?, agent)))
            .collect();
        if loose != self.loose_agents {
            self.loose_agents = loose;
            self.sync_sidebar_activity();
            cx.notify_workspace();
        }
        let info = scan
            .panes
            .into_iter()
            .filter_map(|(id, info)| Some((by_pane(&id)?, info)))
            .collect();
        // PowerShell stays in the folder it started in as a process: where it is comes from what it reports.
        #[cfg(windows)]
        let info = self.with_reported_folders(info, cx);
        if agents != self.agents || info != self.pane_info {
            // An agent changing state counts as work in its project, for the sidebar's "Older" group.
            for (pane, agent) in &agents {
                if self.agents.get(pane).map(|old| old.state) != Some(agent.state) {
                    self.side.touch(std::path::Path::new(&agent.space_id));
                }
            }
            let default = self.config.agents.as_deref();
            self.agent_accounts = agents
                .iter()
                .filter_map(|(pane, agent)| {
                    let name = claude_accounts::label(agent.claude_dir.as_deref()?, default?)?;
                    Some((*pane, SharedString::new(name)))
                })
                .collect();
            let before = std::mem::replace(&mut self.agents, agents);
            self.sync_sidebar_activity();
            self.sync_sessions();
            self.inbox_agents(&before);
            self.pane_info = info;
            // A chat's page shows whether each terminal its agent opened still runs.
            self.sync_page_terminals(cx);
            // A program or agent that ended on an older server may let what runs there move to the current one.
            #[cfg(unix)]
            self.tidy_older_servers(cx);
            self.plan_sleep(cx);
            cx.notify_workspace();
        }
    }

    #[cfg(windows)]
    fn with_reported_folders(&self, panes: HashMap<usize, crate::agents::PaneInfo>, cx: &App) -> HashMap<usize, crate::agents::PaneInfo> {
        panes
            .into_iter()
            .map(|(pane, mut info)| {
                if let Some(folder) = self.terminal(pane).and_then(|view| view.read(cx).cwd()) {
                    info.cwd = Some(folder.to_string_lossy().into_owned());
                }
                (pane, info)
            })
            .collect()
    }

    /// Keeps each pane's agent session for the next restore, as the desktop's `syncPaneSession`: the session of the agent
    /// in it, the one before kept while a resumed agent has yet to report its id; none for an agent that can't resume;
    /// and none once an agent seen this launch has left, so a pane whose agent you quit doesn't resume it. A restored
    /// session stays until its agent shows.
    fn sync_sessions(&mut self) {
        for (id, pane) in &mut self.panes {
            let Some(agent) = self.agents.get(id) else {
                // An agent put to sleep keeps its session to resume.
                if std::mem::take(&mut pane.agent_seen) && !pane.asleep {
                    pane.session = None;
                }
                continue;
            };
            pane.agent_seen = true;
            pane.resuming = None;
            let kind = match agent.kind {
                AgentKind::Claude => SessionKind::Claude,
                AgentKind::Opencode => SessionKind::Opencode,
                AgentKind::Codex | AgentKind::Cursor | AgentKind::Grok | AgentKind::Antigravity => {
                    pane.session = None;
                    continue;
                }
            };
            let before = pane.session.as_ref().filter(|session| session.kind == kind);
            let id = agent
                .session_id
                .clone()
                .or_else(|| Some(before?.id.clone()));
            let name = agent.name.clone().or_else(|| before?.name.clone());
            pane.session = id.map(|id| SavedSession {
                kind,
                id,
                args: agent.args.clone(),
                name,
                launcher: agent.launcher.clone(),
            });
        }
    }

    /// What a tab shows: its focused pane's agent, else whichever of its agents needs you most.
    pub(super) fn tab_state(&self, tab: usize) -> Option<AgentState> {
        let tab = self.shown.terminals.iter().find(|t| t.id == tab)?;
        self.agents
            .get(&tab.focused)
            .map(|agent| agent.state)
            .or_else(|| {
                agents::roll_up(
                    tab.layout
                        .panes()
                        .iter()
                        .filter_map(|pane| self.agents.get(pane).map(|agent| agent.state)),
                )
            })
    }

    /// The programs a tab's panes run instead of sitting at their shell prompt, like `node`, leaving out agents, which
    /// show their own state: the desktop's `running`.
    pub(super) fn tab_running(&self, tab: usize) -> Vec<String> {
        let Some(tab) = self.shown.terminals.iter().find(|t| t.id == tab) else {
            return Vec::new();
        };
        let mut running: Vec<String> = tab
            .layout
            .panes()
            .iter()
            .filter(|pane| !self.agents.contains_key(pane))
            .filter_map(|pane| self.pane_info.get(pane))
            .filter(|info| info.busy && !info.command.is_empty())
            .map(|info| info.command.clone())
            .collect();
        running.dedup();
        running
    }

    /// A project's agents, for its sidebar row.
    pub(super) fn project_agents(&self, path: &std::path::Path) -> Vec<AgentState> {
        let key = path.to_string_lossy();
        self.agents
            .values()
            .filter(|agent| agent.space_id == key)
            .map(|agent| agent.state)
            .collect()
    }

    /// A project row's agents: `project_agents`, and for a worktree an agent made it from another folder, in a chat tab
    /// or a terminal, which works in it with `cd` (`ProjectEntry::agent_session`).
    pub(super) fn row_agents(&self, entry: &crate::projects::ProjectEntry) -> Vec<AgentState> {
        let mut states = self.project_agents(&entry.path);
        let Some(session) = entry.agent_session.as_deref().filter(|_| entry.child) else { return states };
        let key = entry.path.to_string_lossy();
        states.extend(
            self.agents
                .values()
                .filter(|agent| agent.space_id != key && agent.session_id.as_deref() == Some(session))
                .map(|agent| agent.state),
        );
        states.extend(self.all_plugin_tabs().filter_map(|(_, tab)| {
            let agent = tab.state.agent().filter(|agent| agent.session_id.as_deref() == Some(session))?;
            Some(super::agent_list::tab_state(&agent.state))
        }));
        states
    }

    /// Whether a worktree's row is lit: the worktree is the shown project, or the tab on screen is its maker's.
    pub(super) fn row_selected(&self, entry: &crate::projects::ProjectEntry) -> bool {
        if !entry.child {
            return false;
        }
        if entry.path == self.config.project {
            return true;
        }
        let Some(session) = entry.agent_session.as_deref() else { return false };
        let shown = match self.shown.active {
            super::Active::Plugin(tab) => {
                self.shown.plugin_tabs.iter().find(|candidate| candidate.id == tab).and_then(|tab| tab.state.agent()?.session_id)
            }
            super::Active::Terminal(tab) => {
                let tab = self.shown.terminals.iter().find(|candidate| candidate.id == tab);
                tab.and_then(|tab| self.agents.get(&tab.focused)?.session_id.clone())
            }
            _ => None,
        };
        shown.as_deref() == Some(session)
    }
}

/// How long to wait before the next detection.
fn detect_interval(window_active: bool, agent_running: bool) -> std::time::Duration {
    if window_active || agent_running {
        agents::EVERY
    } else {
        agents::IDLE_EVERY
    }
}


/// The id a one-off terminal's probe goes by: `loose-<key>`, apart from the panes' numbers.
pub(super) fn loose_pane(key: usize) -> String {
    format!("loose-{key}")
}

/// The one-off terminal a probe id names.
pub(super) fn loose_key(pane: &str) -> Option<usize> {
    pane.strip_prefix("loose-")?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detection_slows_down_only_when_nobody_looks_and_no_agent_runs() {
        assert_eq!(detect_interval(true, false), agents::EVERY);
        assert_eq!(detect_interval(true, true), agents::EVERY);
        assert_eq!(detect_interval(false, true), agents::EVERY);
        assert_eq!(detect_interval(false, false), agents::IDLE_EVERY);
    }
}

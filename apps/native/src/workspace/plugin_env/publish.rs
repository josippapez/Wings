use std::collections::HashSet;

use gpui::Context;
use wings_plugins::transcript::{Line, transcript_event};

use super::UiEvent;
use crate::{
    agents::AgentKind,
    page::plugin::{AgentEntry, Env, PaneEntry, Project, ProjectHome, SessionEntry},
    projects::HomeEntry,
    workspace::{Active, Workspace},
};

impl Workspace {
    /// Tells the plugins what changed in the panes and projects since they were last told, which is nothing most of
    /// the time, and drops the badges and strips of panes that closed. Called as the window draws, so every way a pane
    /// opens, closes, moves or gets an agent is covered without each saying so. A quiet frame only hashes what the
    /// plugins would be told, which allocates once.
    pub(in crate::workspace) fn sync_plugins(&mut self, cx: &mut Context<Self>) {
        self.sync_plugin_visibility(cx);
        if self.plugins.is_empty() {
            return;
        }
        self.sync_project_tabs(cx);
        self.sync_plugin_agents();
        let (signature, entries) = {
            let panes = self.pane_projects();
            let signature = self.plugin_signature(&panes);
            if signature == self.plugin_ui.signature {
                return;
            }
            (signature, self.plugin_panes_of(&panes))
        };
        self.plugin_ui.signature = signature;
        let live: HashSet<usize> = self.panes.keys().copied().collect();
        self.plugin_ui.badges.retain(|pane, _| live.contains(pane));
        self.plugin_ui
            .statuses
            .retain(|pane, _| live.contains(pane));
        if self
            .badge_card
            .as_ref()
            .is_some_and(|card| !live.contains(&card.pane))
        {
            self.badge_card = None;
        }
        {
            let mut known = self.plugin_env.known.lock().unwrap();
            known.current = Some(self.config.project.clone());
            known.shells = self.pane_shells(cx);
        }
        for installed in &self.plugins {
            installed.host.publish_panes(entries.clone());
            // Only Wings' own chat sees the homes: any other plugin would treat one as a repo.
            let homes: &[HomeEntry] = if wings_plugins::permissions::is_session_chat(&installed.plugin, installed.builtin) { &self.homes } else { &[] };
            installed
                .host
                .publish_projects(published_projects(&self.projects, homes, &self.side));
            installed
                .host
                .publish_project_in(Some(self.config.project.as_path()), self.page_tab_folder());
            installed.host.publish_focus(self.window_active);
        }
        let paths = self.plugin_env.projects();
        if let Some(watcher) = &self.plugin_ui.watcher {
            if self.plugin_ui.watched_projects != paths {
                watcher.resync();
            }
        } else {
            let env = self.plugin_env.clone();
            let events = env.events.clone();
            self.plugin_ui.watcher = Some(wings_gitwatch::Watcher::start(
                move || {
                    env.projects()
                        .into_iter()
                        .map(|path| (path.to_string_lossy().into_owned(), path))
                        .collect()
                },
                move |ids| {
                    let _ = events.try_send(UiEvent::Git(ids));
                },
            ));
        }
        self.plugin_ui.watched_projects = paths;
    }

    /// A tab's page said what its agent does or named its tab: the sidebar's Agents shows it and the tab strip its title, and
    /// plugins hear it now, since nothing in the main column draws for it and the main column's draw tells them the rest.
    pub(in crate::workspace) fn tab_agent_changed(&mut self, cx: &mut Context<Self>) {
        self.sync_sidebar_activity();
        self.sync_plugin_agents();
        // A tab opened for this one, shown as a tab of its own, names it and shows what its agent does.
        self.tell_placed(cx);
        // A thread's session id is set after its tab opens, and a tab linked to another is the one whose agent says so.
        self.sync_page_tabs(cx);
        self.notify_pieces(&[crate::workspace::parts::Piece::Sidebar, crate::workspace::parts::Piece::TitleBar], cx)
    }

    /// Tells the plugins that may see panes which tabs' pages run an agent and how each does, as `wings.onAgents` lists
    /// them. A frame that changed none of it hears nothing: the host compares what it would send with what it sent last.
    fn sync_plugin_agents(&self) {
        let mut hearing = self.plugins.iter().filter(|installed| wings_plugins::permissions::may_use_panes(&installed.plugin)).peekable();
        if hearing.peek().is_none() {
            return;
        }
        let entries = self.agent_entries();
        for installed in hearing {
            installed.host.publish_agents(&entries);
        }
    }

    /// The agents of every project's tabs, by tab id.
    pub(in crate::workspace) fn agent_entries(&self) -> Vec<AgentEntry> {
        self.tab_agents()
            .into_iter()
            .map(|(project, tab, agent)| AgentEntry {
                tab: crate::workspace::agent_terminals::page_caller(tab),
                project: self.tab_agent_project(&project),
                project_id: project.to_string_lossy().into_owned(),
                name: agent.name,
                state: agent.state,
                summary: agent.summary,
                asking: agent.asking,
                mark: agent.mark.unwrap_or_else(|| "claude".to_owned()),
                session_id: agent.session_id,
                since: self.tab_agent_since(tab),
            })
            .collect()
    }

    /// Every pane of every project, shown or not, with its project's folder, by pane id. Not one still waiting for its
    /// project to be shown to start (`start_waiting`), which has no terminal yet.
    pub(in crate::workspace) fn pane_projects(&self) -> Vec<(usize, &std::path::Path)> {
        let mut panes: Vec<_> = self
            .all_terminal_tabs()
            .flat_map(|(path, tab)| tab.layout.panes().into_iter().map(move |pane| (pane, path)))
            .filter(|(pane, _)| self.panes.contains_key(pane))
            .collect();
        panes.sort_unstable_by_key(|(pane, _)| *pane);
        panes
    }

    /// The pane that has focus: the focused one of the tab on screen.
    fn focused_pane_of_tab(&self) -> Option<usize> {
        let Active::Terminal(id) = self.shown.active else {
            return None;
        };
        self.shown.terminals
            .iter()
            .find(|tab| tab.id == id)
            .map(|tab| tab.focused)
    }

    /// Where the tab on screen works when it is a plugin page opened in a folder (`cwd` in its args), as a Claude chat
    /// tab: no pane is focused then, so plugins that follow the focused pane follow this.
    pub(in crate::workspace) fn page_tab_folder(&self) -> Option<&str> {
        let Active::Plugin(id) = self.shown.active else {
            return None;
        };
        let tab = self.shown.plugin_tabs.iter().find(|tab| tab.id == id)?;
        tab.args.as_ref()?.get("cwd")?.as_str().filter(|cwd| !cwd.is_empty())
    }

    /// What decides what the plugins are told: the projects, the folder of a page tab on screen, and each pane's place,
    /// folder, program, agent and focus.
    fn plugin_signature(&self, panes: &[(usize, &std::path::Path)]) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.config.project.hash(&mut hasher);
        self.page_tab_folder().hash(&mut hasher);
        for project in &self.projects {
            (&project.path, &project.name).hash(&mut hasher);
            self.side.sections_off(&project.path).hash(&mut hasher);
        }
        self.homes.hash(&mut hasher);
        let focused = self.focused_pane_of_tab();
        for (id, path) in panes {
            let info = self.pane_info.get(id);
            let agent = self.agents.get(id);
            (id, path, focused == Some(*id)).hash(&mut hasher);
            if let Some(info) = info {
                (&info.cwd, &info.command).hash(&mut hasher);
            }
            if let Some(agent) = agent {
                (
                    &agent.session_id,
                    &agent.name,
                    agent.started_at,
                    std::mem::discriminant(&agent.kind),
                    std::mem::discriminant(&agent.state),
                )
                    .hash(&mut hasher);
            }
        }
        hasher.finish()
    }

    /// Every pane, as `wings.onPanes` lists them: the desktop's `WingsPane`.
    fn plugin_panes_of(&self, panes: &[(usize, &std::path::Path)]) -> Vec<PaneEntry> {
        let focused = self.focused_pane_of_tab();
        panes
            .iter()
            .map(|&(id, path)| {
                let info = self.pane_info.get(&id);
                let agent = self.agents.get(&id);
                let name = self
                    .projects
                    .iter()
                    .find(|project| project.path == path)
                    .map(|project| project.name.clone())
                    .unwrap_or_else(|| {
                        path.file_name()
                            .unwrap_or(path.as_os_str())
                            .to_string_lossy()
                            .into_owned()
                    });
                PaneEntry {
                    pane_id: id.to_string(),
                    cwd: info
                        .and_then(|info| info.cwd.clone())
                        .unwrap_or_else(|| path.to_string_lossy().into_owned()),
                    command: info.map(|info| info.command.clone()).unwrap_or_default(),
                    project: name,
                    project_id: path.to_string_lossy().into_owned(),
                    session: agent.and_then(|agent| {
                        Some(SessionEntry {
                            session_id: agent.session_id.clone()?,
                            kind: serde_json::to_value(agent.kind)
                                .ok()
                                .and_then(|kind| kind.as_str().map(str::to_owned))?,
                            name: agent.name.clone(),
                            state: serde_json::to_value(agent.state)
                                .ok()
                                .and_then(|state| state.as_str().map(str::to_owned))?,
                            started_at: agent.started_at,
                            launcher: agent.launcher.clone(),
                            since: agent.state_since,
                        })
                    }),
                    focused: focused == Some(id),
                }
            })
            .collect()
    }

    /// Each pane's shell, for `wings.ports`.
    pub(in crate::workspace) fn pane_shells(&self, cx: &gpui::App) -> Vec<(String, Option<u32>)> {
        self.panes
            .iter()
            .map(|(id, pane)| {
                let pid = pane
                    .view
                    .as_ref()
                    .ok()
                    .and_then(|view| view.read(cx).process_id());
                (id.to_string(), pid)
            })
            .collect()
    }

    /// The Claude sessions running in panes, `(pane id, session id)`, whose transcripts plugins may follow.
    pub(in crate::workspace) fn claude_sessions(&self) -> Vec<(String, String)> {
        self.agents
            .values()
            .filter(|agent| agent.kind == AgentKind::Claude)
            .filter_map(|agent| Some((agent.pane_id.clone(), agent.session_id.clone()?)))
            .collect()
    }

    /// Tells the plugins allowed to read agent activity which OpenCode sessions did something, as `wings.onAgentActivity`'s events.
    pub(in crate::workspace) fn publish_agent_activity(&self, sessions: &[String]) {
        for session in sessions {
            for installed in &self.plugins {
                installed.host.publish_agent_activity(session);
            }
        }
    }

    /// Gives each plugin allowed the entry's type the entries Claude wrote, as `wings.onTranscript`'s events.
    pub(in crate::workspace) fn publish_transcripts(&self, lines: Vec<Line>) {
        for line in lines {
            let Some(event) = transcript_event(&self.transcript_plugins, line) else {
                continue;
            };
            let json = serde_json::json!({
                "sessionId": event.session_id,
                "paneId": event.pane_id,
                "entry": event.entry,
            })
            .to_string();
            for installed in &self.plugins {
                if event.plugins.contains(&installed.id) {
                    installed.host.publish_transcript(&json);
                }
            }
        }
    }
}

/// The project list as plugins know it. A worktree follows its project in the list, which is its `parentId`. The homes
/// come last, each with the ids of its repos.
fn published_projects(
    projects: &[crate::projects::ProjectEntry],
    homes: &[HomeEntry],
    side: &crate::workspace::sidebar::State,
) -> Vec<Project> {
    let mut top = None;
    let homes = homes.iter().map(|home| {
        let id = home.path.to_string_lossy().into_owned();
        let repos = home.repos.iter().map(|repo| repo.path.to_string_lossy().into_owned()).collect();
        Project {
            id: id.clone(),
            name: home.name.clone(),
            hidden_sections: Vec::new(),
            path: id,
            parent_id: None,
            home: Some(ProjectHome { repos }),
        }
    });
    projects
        .iter()
        .map(|project| {
            let id = project.path.to_string_lossy().into_owned();
            let parent_id = if project.child {
                top.clone()
            } else {
                top = Some(id.clone());
                None
            };
            Project {
                id: id.clone(),
                name: project.name.clone(),
                hidden_sections: side.sections_off(&project.path),
                path: id,
                parent_id,
                home: None,
            }
        })
        .chain(homes)
        .collect()
}

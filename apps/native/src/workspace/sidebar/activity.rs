//! Completed work stays bold until its project or agent is opened. No clock is needed.

use std::{collections::{HashMap, HashSet}, path::Path};

use crate::{agents::AgentState, workspace::{Active, Workspace}};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::workspace) enum AgentKey {
    Pane(usize),
    Loose(usize),
    Tab(usize),
}

#[cfg(feature = "test-support")]
impl Workspace {
    /// Made-up completion and model data for the offscreen sidebar scene.
    pub fn sample_sidebar_polish(&mut self, window: &mut gpui::Window, cx: &mut gpui::Context<Self>) {
        use crate::workspace::NotifyWorkspace;
        let Some(web) = self.projects.iter().find(|entry| entry.name == "acme-web").map(|entry| entry.path.clone()) else { return };
        let Some(api) = self.projects.iter().find(|entry| entry.name == "acme-api").map(|entry| entry.path.clone()) else { return };
        self.switch_project(web.clone(), window, cx);
        for (pane, path, state, name, model) in [
            (900, api, AgentState::Done, "Fix checkout redirect", Some("opus")),
            (901, web, AgentState::Working, "Review API changes", None),
        ] {
            self.agents.insert(pane, crate::agents::Agent {
                pane_id: pane.to_string(), space_id: path.to_string_lossy().into_owned(),
                pid: 1, kind: crate::agents::AgentKind::Claude, session_id: None,
                name: Some(name.into()), state, waiting_for: None,
                args: model.map(|model| vec!["--model".into(), model.into()]).unwrap_or_default(),
                launcher: None, started_at: super::now_ms() - 240_000,
                state_since: Some(super::now_ms() - 240_000),
                direct: true, summary: None, weak_name: false, claude_dir: None,
            });
        }
        self.sync_sidebar_activity();
        cx.notify_workspace();
    }
}

#[cfg(feature = "test-support")]
impl Workspace {
    /// The sidebar dragged to its narrowest, for the offscreen scenes.
    pub fn narrow_sidebar(&mut self, cx: &mut gpui::Context<Self>) {
        use crate::workspace::NotifyWorkspace;
        self.side.width = super::MIN_WIDTH;
        cx.notify_workspace();
    }

    /// Made-up sessions in every state for the offscreen Sessions scene, and the sidebar switched to them.
    pub fn sample_sessions(&mut self, window: &mut gpui::Window, cx: &mut gpui::Context<Self>) {
        use crate::workspace::NotifyWorkspace;
        let path = |name: &str| self.projects.iter().find(|entry| entry.name == name).map(|entry| entry.path.clone());
        let (Some(web), Some(api), Some(docs)) = (path("acme-web"), path("acme-api"), path("docs")) else { return };
        self.switch_project(web.clone(), window, cx);
        let ago = |minutes: u64| super::now_ms() - minutes * 60_000;
        let live = [
            (910, &web, AgentState::Working, "Refactor the API client", 4),
            (911, &api, AgentState::Blocked, "Fix the login redirect", 12),
            (912, &api, AgentState::Done, "Fix checkout redirect", 2),
        ];
        let settled = [
            ("Update the changelog", &docs, 35), ("Rename the settings keys", &web, 90), ("Trim the build output", &api, 180),
            ("Write the install notes", &docs, 240), ("Fix the flaky date test", &web, 600), ("Move the cache folder", &api, 1500),
            ("Review the retry policy", &api, 2000), ("Tidy the issue labels", &docs, 3000), ("Plan the next release", &web, 4000),
            ("Sketch the empty state", &web, 5000), ("Check the font fallback", &docs, 6000),
        ];
        let rows = live.iter().map(|(pane, path, state, name, minutes)| (*pane, (*path).clone(), *state, *name, *minutes))
            .chain(settled.iter().enumerate().map(|(at, (name, path, minutes))| (920 + at, (*path).clone(), AgentState::Idle, *name, *minutes)));
        for (pane, path, state, name, minutes) in rows {
            self.agents.insert(pane, crate::agents::Agent {
                pane_id: pane.to_string(), space_id: path.to_string_lossy().into_owned(),
                pid: 1, kind: crate::agents::AgentKind::Claude, session_id: None,
                name: Some(name.into()), state, waiting_for: None, args: Vec::new(),
                launcher: None, started_at: ago(minutes), state_since: Some(ago(minutes)),
                direct: true, summary: None, weak_name: false, claude_dir: None,
            });
        }
        self.agent_accounts.insert(911, "work".into());
        self.side.sessions = true;
        self.sync_sidebar_activity();
        cx.notify_workspace();
    }
}

#[derive(Default)]
pub(super) struct Activity {
    seen_agents: HashSet<AgentKey>,
    seen_projects: HashSet<AgentKey>,
    tab_since: HashMap<usize, (AgentState, u64)>,
    completions: HashMap<AgentKey, (u64, Option<u64>, Option<String>)>,
}

impl Workspace {
    pub(in crate::workspace) fn agent_unread(&self, key: AgentKey, state: AgentState) -> bool {
        state == AgentState::Done && !self.side.activity.seen_agents.contains(&key)
    }

    pub(in crate::workspace) fn project_unread(&self, path: &Path) -> bool {
        self.agents.iter().any(|(pane, agent)| {
            Path::new(&agent.space_id) == path
                && agent.state == AgentState::Done
                && !self.side.activity.seen_projects.contains(&AgentKey::Pane(*pane))
        }) || self.tab_agents().iter().any(|(project, tab, agent)| {
            project == path && agent.state == "done"
                && !self.side.activity.seen_projects.contains(&AgentKey::Tab(*tab))
        })
    }

    pub(in crate::workspace) fn see_agent(&mut self, key: AgentKey) {
        self.side.activity.seen_agents.insert(key);
    }

    pub(in crate::workspace) fn see_project(&mut self, path: &Path) -> bool {
        let mut changed = false;
        for (pane, agent) in &self.agents {
            if Path::new(&agent.space_id) == path && agent.state == AgentState::Done {
                changed |= self.side.activity.seen_projects.insert(AgentKey::Pane(*pane));
            }
        }
        for (project, tab, agent) in self.tab_agents() {
            if project == path && agent.state == "done" {
                changed |= self.side.activity.seen_projects.insert(AgentKey::Tab(tab));
            }
        }
        changed
    }

    /// State changes, not elapsed time, clear the acknowledgements for a new turn.
    pub(in crate::workspace) fn sync_sidebar_activity(&mut self) {
        let tabs = self.tab_agents();
        let activity = &mut self.side.activity;
        let live: HashSet<_> = self.agents.iter().map(|(pane, _)| AgentKey::Pane(*pane))
            .chain(self.loose_agents.iter().map(|(key, _)| AgentKey::Loose(*key))).collect();
        activity.completions.retain(|key, _| live.contains(key));
        for (key, agent) in self.agents.iter().map(|(pane, agent)| (AgentKey::Pane(*pane), agent))
            .chain(self.loose_agents.iter().map(|(key, agent)| (AgentKey::Loose(*key), agent)))
        {
            let completion = (agent.started_at, agent.state_since, agent.session_id.clone());
            if activity.completions.get(&key) != Some(&completion) {
                activity.seen_agents.remove(&key);
                activity.seen_projects.remove(&key);
                activity.completions.insert(key, completion);
            }
        }
        let done: HashSet<_> = self.agents.iter()
            .filter(|(_, agent)| agent.state == AgentState::Done)
            .map(|(pane, _)| AgentKey::Pane(*pane))
            .chain(self.loose_agents.iter()
                .filter(|(_, agent)| agent.state == AgentState::Done)
                .map(|(key, _)| AgentKey::Loose(*key)))
            .chain(tabs.iter().filter(|(_, _, agent)| agent.state == "done")
                .map(|(_, tab, _)| AgentKey::Tab(*tab)))
            .collect();
        self.side.activity.seen_agents.retain(|key| done.contains(key));
        self.side.activity.seen_projects.retain(|key| done.contains(key));
        self.side.activity.tab_since.retain(|tab, _| tabs.iter().any(|(_, id, _)| id == tab));
        // The tabs whose agent stopped working since the last sync: a turn ended, or it asks you something.
        let mut stopped = Vec::new();
        for (_, tab, agent) in tabs {
            let state = super::super::agent_list::tab_state(&agent.state);
            let since = self.side.activity.tab_since.entry(tab).or_insert((state, super::now_ms()));
            if since.0 != state {
                if since.0 == AgentState::Working {
                    stopped.push((tab, state));
                }
                *since = (state, super::now_ms());
            }
        }
        for (tab, state) in stopped {
            self.tab_agent_stopped(tab, state);
        }
        if self.window_active {
            self.see_project(&self.config.project.clone());
            if let Some(key) = self.loose_page() {
                self.see_agent(AgentKey::Loose(key));
            } else {
                match self.shown.active {
                    Active::Plugin(tab) => self.see_agent(AgentKey::Tab(tab)),
                    Active::Terminal(_) => {
                        if let Some(pane) = self.focused_pane() {
                            self.see_agent(AgentKey::Pane(pane));
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    pub(in crate::workspace) fn tab_agent_since(&self, tab: usize) -> Option<u64> {
        self.side.activity.tab_since.get(&tab).map(|(_, since)| *since)
    }
}

#[cfg(all(test, feature = "test-support"))]
mod tests {
    use super::*;
    use crate::{installed::{WINGS_VERSION, fixture::Data}, page::{plugin::TabAgent, runtime::fake}, workspace::tests::open_config};

    #[test]
    fn sidebar_tab_completion_is_seen_on_open_and_a_new_turn_is_unread_again() {
        let data = Data::temp();
        data.install_script("chatty", serde_json::json!({
            "contributes": { "ui": ["agents"], "views": [{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"] }] }
        }), &fake::idle("main"), &[("chat", &fake::page("page", |_| serde_json::json!({
            "id": 0, "type": "#root", "children": []
        })))], WINGS_VERSION);
        let (app, mut window) = open_config(|config| config.plugins = Some(data.paths()));
        let (tab, state, terminal) = window.update(|w, window, cx| {
            let terminal = w.shown.active;
            assert!(w.open_plugin_view("chatty", "chat", None, window, cx));
            let tab = w.shown.plugin_tabs.last().unwrap();
            let (id, state) = (tab.id, tab.state.clone());
            w.show(terminal, window, cx);
            (id, state, terminal)
        });
        let report = |status: &str| {
            state.set_agent(Some(TabAgent { state: status.into(), name: "Review".into(), summary: None, asking: false, session_id: None, account: None, mark: None, opener: None })).unwrap();
            app.run_until_parked();
        };
        report("working");
        report("done");
        assert!(window.read(|w, _| w.agent_unread(AgentKey::Tab(tab), AgentState::Done)));
        window.update(|w, window, cx| w.show(Active::Plugin(tab), window, cx));
        assert!(!window.read(|w, _| w.agent_unread(AgentKey::Tab(tab), AgentState::Done)));
        window.update(|w, window, cx| w.show(terminal, window, cx));
        report("working");
        report("done");
        assert!(window.read(|w, _| w.agent_unread(AgentKey::Tab(tab), AgentState::Done)));
    }

    /// A chat's turn ending plays the notification sound, in the tab you're looking at too, once per turn; a background
    /// turn that ends again before you look doesn't sound again.
    #[test]
    fn a_tab_agent_that_stops_working_plays_the_sound_once_per_turn() {
        use crate::workspace::sound::{PLAYED, SoundId};
        let played = || PLAYED.with(|played| std::mem::take(&mut *played.borrow_mut()));
        // Notifications within a second share one sound.
        let past_burst = || std::thread::sleep(std::time::Duration::from_millis(1100));
        let data = Data::temp();
        data.install_script("chatty", serde_json::json!({
            "contributes": { "ui": ["agents"], "views": [{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"] }] }
        }), &fake::idle("main"), &[("chat", &fake::page("page", |_| serde_json::json!({
            "id": 0, "type": "#root", "children": []
        })))], WINGS_VERSION);
        let (app, mut window) = open_config(|config| config.plugins = Some(data.paths()));
        let (tab, state, terminal) = window.update(|w, window, cx| {
            w.window_active = true;
            w.prefs.notify_sound.sound = SoundId::Drop;
            let terminal = w.shown.active;
            assert!(w.open_plugin_view("chatty", "chat", None, window, cx));
            let tab = w.shown.plugin_tabs.last().unwrap();
            (tab.id, tab.state.clone(), terminal)
        });
        let report = |status: &str, summary: &str| {
            state.set_agent(Some(TabAgent { state: status.into(), name: "Review".into(), summary: Some(summary.into()), asking: false, session_id: None, account: None, mark: None, opener: None })).unwrap();
            app.run_until_parked();
        };
        played();
        // Looking at the chat, its turn ends idle.
        report("working", "Reading");
        report("working", "Editing");
        report("idle", "");
        assert_eq!(played(), [SoundId::Drop], "the turn's end, in the tab on screen");
        report("idle", "Renamed");
        assert_eq!(played(), [], "a report that isn't a turn's end");
        past_burst();
        // Elsewhere, it ends done; a background turn that ends before you look sounds no more.
        window.update(|w, window, cx| w.show(terminal, window, cx));
        report("working", "Reading");
        report("done", "");
        assert_eq!(played(), [SoundId::Drop]);
        past_burst();
        report("working", "Reading");
        report("done", "");
        assert_eq!(played(), [], "finished again before you looked");
        report("working", "Reading");
        report("blocked", "Asks to use Bash");
        assert_eq!(played(), [SoundId::Drop], "it needs you");
        past_burst();
        // Sound off is off.
        window.update(|w, window, cx| {
            w.prefs.notify_sound.enabled = false;
            w.show(Active::Plugin(tab), window, cx);
        });
        report("working", "Reading");
        report("idle", "");
        assert_eq!(played(), []);
    }
}

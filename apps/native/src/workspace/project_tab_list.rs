//! What a plugin's tab page may see of its project's tabs and do with them, when its plugin declares `projectTabs`: it hears
//! the project's tabs (`projectTabs`) and brings one to the front (`showProjectTab`). Only pages of the project on screen hear
//! them; a project shown again tells its pages what changed while it was away.

use std::hash::{Hash, Hasher};

use gpui::{Context, Window};
use serde::Serialize;
use wings_plugins::permissions::may_see_project_tabs;

use crate::agents::AgentState;

use super::{Active, Workspace, views::CHAT};

/// A tab as a page hears of it.
#[derive(Hash, Serialize)]
struct ProjectTab {
    tab: String,
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    plugin: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    view: Option<String>,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    icon: Option<String>,
    state: Option<String>,
    running: Vec<String>,
}

fn state_name(state: AgentState) -> &'static str {
    match state {
        AgentState::Working => "working",
        AgentState::Blocked => "blocked",
        AgentState::Done => "done",
        AgentState::Idle => "idle",
    }
}

impl Workspace {
    /// Tells each page of the project on screen whose plugin may see its tabs what they are, in the strip's order. Called
    /// as the window draws: a draw that changed none of it only builds the list and hashes it, and no page hears anything.
    pub(in crate::workspace) fn sync_project_tabs(&mut self, cx: &mut Context<Self>) {
        let pages: Vec<usize> = self.shown.plugin_tabs.iter().filter(|tab| self.sees_project_tabs(&tab.plugin)).map(|tab| tab.id).collect();
        if pages.is_empty() {
            self.plugin_ui.project_tabs_signature = None;
            return;
        }
        let tabs = self.project_tab_list();
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (&pages, &tabs).hash(&mut hasher);
        let signature = Some(hasher.finish());
        if signature == self.plugin_ui.project_tabs_signature {
            return;
        }
        self.plugin_ui.project_tabs_signature = signature;
        for page in pages {
            let current = page.to_string();
            let list: Vec<serde_json::Value> = tabs
                .iter()
                .map(|tab| {
                    let mut entry = serde_json::to_value(tab).unwrap_or_default();
                    entry["current"] = (tab.tab == current).into();
                    entry
                })
                .collect();
            let json = serde_json::Value::Array(list).to_string();
            if let Some(tab) = self.shown.plugin_tabs.iter().find(|tab| tab.id == page) {
                tab.page.update(cx, |page, _| page.set_project_tabs(json));
            }
        }
    }

    fn sees_project_tabs(&self, plugin: &str) -> bool {
        self.plugins.iter().any(|installed| installed.id == plugin && may_see_project_tabs(&installed.plugin))
    }

    /// The tabs of the project on screen, terminals then pages, as the strip shows them.
    fn project_tab_list(&self) -> Vec<ProjectTab> {
        let terminals = self.shown.terminals.iter().map(|tab| ProjectTab {
            tab: tab.id.to_string(),
            kind: "terminal",
            plugin: None,
            view: None,
            title: self.steady_pane_title(tab.focused).to_string(),
            icon: None,
            state: self.tab_state(tab.id).map(|state| state_name(state).to_owned()),
            running: self.tab_running(tab.id),
        });
        let pages = self.shown.plugin_tabs.iter().map(|tab| {
            let icon = self
                .plugins
                .iter()
                .find(|installed| installed.id == tab.plugin)
                .and_then(|installed| installed.plugin.manifest.contributes.views.iter().find(|view| view.id == tab.view))
                .map(|view| view.icon.clone())
                .filter(|icon| !icon.is_empty());
            ProjectTab {
                tab: tab.id.to_string(),
                kind: if (tab.plugin.as_str(), tab.view.as_str()) == CHAT { "chat" } else { "page" },
                plugin: Some(tab.plugin.clone()),
                view: Some(tab.view.clone()),
                title: tab.label().to_string(),
                icon,
                state: tab.state.agent().map(|agent| agent.state),
                running: Vec::new(),
            }
        });
        terminals.chain(pages).collect()
    }

    /// `showProjectTab` from the page `frame` of `plugin`: the tab `tab` of the same project comes to the front. A terminal
    /// shown from the Chat view switches to the Terminals view, as showing one always does.
    pub(super) fn show_project_tab(
        &mut self,
        plugin: &str,
        frame: u64,
        tab: u64,
        reply: crate::page::runtime::Reply,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.shown.plugin_tabs.iter().any(|shown| shown.plugin == plugin && shown.state.frame() == Some(frame)) {
            return reply.err("This page isn't a tab of the project on screen".into());
        }
        let found = self
            .shown
            .terminals
            .iter()
            .find(|shown| shown.id as u64 == tab)
            .map(|shown| Active::Terminal(shown.id))
            .or_else(|| self.shown.plugin_tabs.iter().find(|shown| shown.id as u64 == tab).map(|shown| Active::Plugin(shown.id)));
        let Some(active) = found else {
            return reply.err(format!("Tab {tab} isn't a tab of this page's project"));
        };
        self.show(active, window, cx);
        reply.ok("null".into());
    }
}

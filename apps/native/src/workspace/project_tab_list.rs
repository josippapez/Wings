//! What a plugin's tab page may see of its project's tabs and do with them, when its plugin declares `projectTabs`: it hears
//! the project's tabs (`projectTabs`) and brings one to the front (`showProjectTab`). Only pages of the project on screen hear
//! them; a project shown again tells its pages what changed while it was away. In the Chat view a terminal picked is lent
//! to the page instead, which draws it, until it gives it back (`undockProjectTab`). A page closes another tab of its
//! project as the strip's close button does (`closeProjectTab`).

use std::hash::{Hash, Hasher};

use gpui::{Context, Window};
use serde::Serialize;
use wings_plugins::permissions::may_see_project_tabs;

use crate::agents::AgentState;

use super::{
    Active, NotifyWorkspace, Workspace,
    views::{CHAT, View},
};

/// A tab as a page hears of it.
#[derive(Hash, Serialize)]
pub(super) struct ProjectTab {
    pub(super) tab: String,
    pub(super) kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    plugin: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    view: Option<String>,
    pub(super) title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) icon: Option<String>,
    pub(super) state: Option<String>,
    pub(super) running: Vec<String>,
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
        let mut lent: Vec<(usize, usize)> = self.shown.lent.iter().map(|(terminal, page)| (*terminal, *page)).collect();
        lent.sort_unstable();
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (&pages, &tabs, &lent).hash(&mut hasher);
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
                    if tab.kind == "terminal" && lent.iter().any(|(terminal, at)| *at == page && terminal.to_string() == tab.tab) {
                        entry["docked"] = true.into();
                    }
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
    pub(super) fn project_tab_list(&self) -> Vec<ProjectTab> {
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

    /// `showProjectTab` from the page `frame` of `plugin`: the tab `tab` of the same project comes to the front. In the
    /// Chat view a terminal is lent to the page instead, which draws it where its terminals go, and the reply says so
    /// (`{"docked":true}`); the window stays in Chat. The last page it was lent to has it.
    pub(super) fn show_project_tab(
        &mut self,
        plugin: &str,
        frame: u64,
        tab: u64,
        reply: crate::page::runtime::Reply,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(page) = self.page_tab_of(plugin, frame) else {
            return reply.err("This page isn't a tab of the project on screen".into());
        };
        let Some(active) = self.project_tab(tab) else {
            return reply.err(format!("Tab {tab} isn't a tab of this page's project"));
        };
        if let Active::Terminal(terminal) = active
            && self.view() == View::Chat
            && self.shows_terminals(page)
        {
            self.shown.lent.insert(terminal, page);
            self.sync_pane_visibility(cx);
            cx.notify_workspace();
            return reply.ok(r#"{"docked":true}"#.into());
        }
        self.show(active, window, cx);
        reply.ok("null".into());
    }

    /// `undockProjectTab` from the page `frame` of `plugin`: the terminal tab `tab`, when it is lent to that page, is
    /// no longer drawn there. One lent to another page, or not at all, stays as it is.
    pub(super) fn undock_project_tab(
        &mut self,
        plugin: &str,
        frame: u64,
        tab: u64,
        reply: crate::page::runtime::Reply,
        cx: &mut Context<Self>,
    ) {
        let Some(page) = self.page_tab_of(plugin, frame) else {
            return reply.err("This page isn't a tab of the project on screen".into());
        };
        if self.shown.lent.get(&(tab as usize)) == Some(&page) {
            self.shown.lent.remove(&(tab as usize));
            self.sync_page_terminals(cx);
            self.sync_pane_visibility(cx);
            cx.notify_workspace();
        }
        reply.ok("null".into());
    }

    /// `closeProjectTab` from the page `frame` of `plugin`: the tab `tab` of the same project closes as its close button in
    /// the strip closes it, a terminal lent to a page with it. The page's own tab is refused: its page would go with it.
    pub(super) fn close_project_tab(
        &mut self,
        plugin: &str,
        frame: u64,
        tab: u64,
        reply: crate::page::runtime::Reply,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(page) = self.page_tab_of(plugin, frame) else {
            return reply.err("This page isn't a tab of the project on screen".into());
        };
        if page as u64 == tab {
            return reply.err("A page doesn't close its own tab with closeProjectTab".into());
        }
        let Some(closed) = self.project_tab(tab) else {
            return reply.err(format!("Tab {tab} isn't a tab of this page's project"));
        };
        self.close_tab_of(closed, window, cx);
        reply.ok("null".into());
    }

    /// The tab `tab` of the project on screen, a terminal or a page.
    fn project_tab(&self, tab: u64) -> Option<Active> {
        self.shown
            .terminals
            .iter()
            .find(|shown| shown.id as u64 == tab)
            .map(|shown| Active::Terminal(shown.id))
            .or_else(|| self.shown.plugin_tabs.iter().find(|shown| shown.id as u64 == tab).map(|shown| Active::Plugin(shown.id)))
    }

    /// The plugin tab of the project on screen whose page is the frame `frame` of `plugin`.
    fn page_tab_of(&self, plugin: &str, frame: u64) -> Option<usize> {
        self.shown
            .plugin_tabs
            .iter()
            .find(|shown| shown.plugin == plugin && shown.state.frame() == Some(frame))
            .map(|shown| shown.id)
    }
}

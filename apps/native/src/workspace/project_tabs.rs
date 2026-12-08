//! One project's tabs, in one place: what the shown project holds and what a parked one keeps.

use std::{collections::HashMap, path::Path};

use gpui::Entity;

use super::{Active, TerminalTab, Workspace, plugins::PluginTab, project_page::ProjectPage};

/// The tabs of a project, with the front one and the tab each view last showed (`views`).
pub(in crate::workspace) struct ProjectTabs {
    pub(in crate::workspace) terminals: Vec<TerminalTab>,
    /// The plugin pages open in the project, after the terminals in the tab strip.
    pub(in crate::workspace) plugin_tabs: Vec<PluginTab>,
    /// The project's page, once opened: a tab after the plugin pages that stays until it is closed.
    pub(in crate::workspace) project_page: Option<Entity<ProjectPage>>,
    /// The Issues tab is in the strip. Closing it hides it; opening Issues again brings it back.
    pub(in crate::workspace) issues_open: bool,
    pub(in crate::workspace) active: Active,
    pub(in crate::workspace) chat_tab: Option<Active>,
    pub(in crate::workspace) terminals_tab: Option<Active>,
    /// The terminal tabs a page picked from the Chat view, each lent to that plugin tab, which draws it in its page.
    pub(in crate::workspace) lent: HashMap<usize, usize>,
}

impl ProjectTabs {
    /// The tabs in strip order: terminals, plugin pages, the project page, and Issues when `issues` and it is open.
    pub(in crate::workspace) fn strip(&self, issues: bool) -> Vec<Active> {
        self.terminals
            .iter()
            .map(|tab| Active::Terminal(tab.id))
            .chain(self.plugin_tabs.iter().map(|tab| Active::Plugin(tab.id)))
            .chain(self.project_page.is_some().then_some(Active::Project))
            .chain((issues && self.issues_open).then_some(Active::Issues))
            .collect()
    }

    pub(in crate::workspace) fn has(&self, tab: Active) -> bool {
        match tab {
            Active::Terminal(id) => self.terminals.iter().any(|t| t.id == id),
            Active::Plugin(id) => self.plugin_tabs.iter().any(|t| t.id == id),
            Active::Project => self.project_page.is_some(),
            Active::Issues => self.issues_open,
        }
    }

    /// Where `tab` sits among its own kind: terminals among terminals, plugin pages among plugin pages.
    pub(in crate::workspace) fn index_of(&self, tab: Active) -> Option<usize> {
        match tab {
            Active::Terminal(id) => self.terminals.iter().position(|t| t.id == id),
            Active::Plugin(id) => self.plugin_tabs.iter().position(|t| t.id == id),
            Active::Project | Active::Issues => None,
        }
    }

    /// The tab a project falls back to when its front tab went away without a neighbour to pick: its first terminal.
    pub(in crate::workspace) fn first_terminal_or_issues(&self) -> Active {
        self.terminals.first().map_or(Active::Issues, |tab| Active::Terminal(tab.id))
    }

    /// What parking the shown project keeps: the lists and the two views' tabs move out, `issues_open` and `active`
    /// stay in place, because `show` and `leave_loose` compare against the front tab as it was.
    pub(in crate::workspace) fn take_tabs(&mut self) -> ProjectTabs {
        ProjectTabs {
            terminals: std::mem::take(&mut self.terminals),
            plugin_tabs: std::mem::take(&mut self.plugin_tabs),
            project_page: self.project_page.take(),
            issues_open: self.issues_open,
            active: self.active,
            chat_tab: self.chat_tab.take(),
            terminals_tab: self.terminals_tab.take(),
            lent: std::mem::take(&mut self.lent),
        }
    }
}

/// Every project's tabs, the shown project first and then the parked ones in the map's order.
impl Workspace {
    pub(in crate::workspace) fn all_tabs(&self) -> impl Iterator<Item = (&Path, &ProjectTabs)> {
        std::iter::once((self.config.project.as_path(), &self.shown))
            .chain(self.parked.iter().map(|(path, parked)| (path.as_path(), &parked.tabs)))
    }

    pub(in crate::workspace) fn all_terminal_tabs(&self) -> impl Iterator<Item = (&Path, &TerminalTab)> {
        self.all_tabs().flat_map(|(path, tabs)| tabs.terminals.iter().map(move |tab| (path, tab)))
    }

    pub(in crate::workspace) fn all_terminal_tabs_mut(&mut self) -> impl Iterator<Item = &mut TerminalTab> {
        std::iter::once(&mut self.shown)
            .chain(self.parked.values_mut().map(|parked| &mut parked.tabs))
            .flat_map(|tabs| tabs.terminals.iter_mut())
    }

    pub(in crate::workspace) fn all_plugin_tabs(&self) -> impl Iterator<Item = (&Path, &PluginTab)> {
        self.all_tabs().flat_map(|(path, tabs)| tabs.plugin_tabs.iter().map(move |tab| (path, tab)))
    }

    /// The parked project whose terminal tab holds `pane`.
    pub(in crate::workspace) fn hidden_project_of_pane(&self, pane: usize) -> Option<std::path::PathBuf> {
        self.parked.iter().find_map(|(path, parked)| {
            parked.tabs.terminals.iter().any(|tab| tab.layout.panes().contains(&pane)).then(|| path.clone())
        })
    }
}

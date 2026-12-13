//! The Chat, Terminals and Projects views: Terminals is the window's tab strip and panes;
//! Chat has no strip, carries the project bar in the title bar's row, and shows only the pages: a chat, the project page,
//! Issues or another plugin's page. Projects draws its main column the same way, for a Projects home. Each view remembers
//! the tab it last showed in each project.
//!
//! The view follows the kind of project on screen: a home is shown only in Projects, a repo only in Chat or Terminals.
//! Choosing a view of the other kind switches to the last project of that kind.

use std::path::PathBuf;

use gpui::{AnyElement, Context, FontWeight, Window, div, prelude::*, px, rgb};

use crate::{
    icons::{Icon, icon},
    installed::Installed,
    saved::SavedTabRef,
    theme,
    ui::{self, Variant},
};

use super::{Active, NotifyWorkspace, Workspace};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum View {
    Chat,
    #[default]
    Terminals,
    Projects,
}

impl View {
    pub(super) fn key(self) -> &'static str {
        match self {
            View::Chat => "chat",
            View::Terminals => "terminals",
            View::Projects => "projects",
        }
    }

    pub(super) fn from_key(key: Option<&str>) -> Self {
        match key {
            Some("chat") => View::Chat,
            Some("projects") => View::Projects,
            _ => View::Terminals,
        }
    }

    /// The other of the two views of a repo.
    pub(super) fn other(self) -> Self {
        match self {
            View::Chat => View::Terminals,
            View::Terminals | View::Projects => View::Chat,
        }
    }

    /// The view the toggle goes to: the other of Chat and Terminals, and from Projects `repos`, the view of the repos it was
    /// last in.
    pub(super) fn other_of(self, repos: View) -> Self {
        if self == View::Projects { repos } else { self.other() }
    }

    /// Whether the view draws pages with no tab strip, Chat's way.
    pub(super) fn paged(self) -> bool {
        matches!(self, View::Chat | View::Projects)
    }
}

/// A new project chat's id: `c` and the time in base 36, as the chat plugin makes one.
fn project_chat_id() -> String {
    let mut rest = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.as_millis() as u64);
    let mut digits = Vec::new();
    while rest > 0 {
        digits.push(b"0123456789abcdefghijklmnopqrstuvwxyz"[(rest % 36) as usize]);
        rest /= 36;
    }
    digits.reverse();
    format!("c{}", String::from_utf8_lossy(&digits))
}

/// Whether the Chat view has the tab among its pages: every kind but a terminal. A terminal is only ever shown there alone,
/// by the rail (`Workspace::chat_terminal`).
pub(super) fn in_chat(tab: Active) -> bool {
    !matches!(tab, Active::Terminal(_))
}

impl Workspace {
    /// The view the window is in.
    pub(super) fn view(&self) -> View {
        self.view
    }

    /// The tabs `view` shows, in strip order.
    pub(super) fn view_tabs(&self, view: View) -> Vec<Active> {
        let mut tabs = self.tabs();
        match view {
            View::Chat => tabs.retain(|tab| in_chat(*tab)),
            // A repo on screen has none of its own in Projects: the view shows its blank state.
            // The Issues tab is a repo's.
            View::Projects if self.home_shown() => tabs.retain(|tab| in_chat(*tab) && *tab != Active::Issues),
            View::Projects => tabs.clear(),
            View::Terminals => {}
        }
        tabs
    }

    /// The Chat or Projects view has no tab to show: the window shows what to open first.
    pub(super) fn chat_blank(&self) -> bool {
        self.view().paged() && !self.view_tabs(self.view()).contains(&self.shown.active) && self.chat_terminal().is_none()
    }

    /// A Projects home is on screen.
    pub(super) fn home_shown(&self) -> bool {
        !self.welcome && self.homes.iter().any(|home| home.path == self.config.project)
    }

    /// The terminal tab the Chat view shows alone, which the rail put on screen: it is never one of the view's saved tabs,
    /// so a view that comes back shows its last page again.
    pub(super) fn chat_terminal(&self) -> Option<usize> {
        let Active::Terminal(id) = self.shown.active else {
            return None;
        };
        (self.view().paged() && !self.welcome && self.shown.terminals.iter().any(|tab| tab.id == id)).then_some(id)
    }

    fn slot(&self, view: View) -> Option<Active> {
        match view {
            // A home keeps its tab where a repo keeps the Chat view's.
            View::Chat | View::Projects => self.shown.chat_tab,
            View::Terminals => self.shown.terminals_tab,
        }
    }

    /// The tab on screen is the one its view last showed.
    pub(super) fn remember_tab(&mut self) {
        let view = self.view();
        if self.view_tabs(view).contains(&self.shown.active) {
            match view {
                View::Chat | View::Projects => self.shown.chat_tab = Some(self.shown.active),
                View::Terminals => self.shown.terminals_tab = Some(self.shown.active),
            }
        }
    }

    /// The tab `view` shows when it comes on screen: the one it last showed if that is still open, else `preferred`, else
    /// the first page for Chat. None when it has nothing.
    pub(super) fn view_tab(&self, view: View, preferred: Option<Active>) -> Option<Active> {
        let tabs = self.view_tabs(view);
        self.slot(view)
            .into_iter()
            .chain(preferred)
            .find(|tab| tabs.contains(tab))
            .or_else(|| view.paged().then(|| tabs.first().copied()).flatten())
    }

    /// Shows the tab the view in front shows (`view_tab`), or what a project with no tab shows.
    pub(super) fn show_view_tab(&mut self, preferred: Option<Active>, window: &mut Window, cx: &mut Context<Self>) {
        let view = self.view();
        // The Terminals view shows the tab it is given as it always has, even one `tabs` no longer lists.
        let tab = self.view_tab(view, preferred).or(preferred.filter(|_| view == View::Terminals));
        match (tab, view) {
            (Some(tab), _) => self.show(tab, window, cx),
            (None, View::Chat) => self.show_blank(window, cx),
            // A home with no page open starts its coordinator chat.
            (None, View::Projects) => {
                if !(self.home_shown() && self.open_coordinator(window, cx)) {
                    self.show_blank(window, cx);
                }
            }
            (None, View::Terminals) if self.shown.issues_open => self.show(Active::Issues, window, cx),
            (None, View::Terminals) => self.new_terminal(window, cx),
        }
    }

    /// Switches to `view` and shows its tab, or `show` when a tab is being shown by what switches (a terminal, from Chat).
    /// A view of the other kind than the project on screen first switches to the last project of its kind.
    pub(super) fn set_view(&mut self, view: View, show: Option<Active>, window: &mut Window, cx: &mut Context<Self>) {
        if view == self.view() && show.is_none() {
            return;
        }
        if view == View::Projects {
            return self.choose_projects(window, cx);
        }
        self.repo_view = view;
        if self.home_shown() {
            let Some(repo) = self.repo_to_show() else {
                return;
            };
            // Taking the repo in puts the view of its kind in front.
            self.switch_project(repo, window, cx);
            if show.is_none() {
                return;
            }
        }
        self.remember_tab();
        self.view = view;
        // No strip is drawn in Chat, so what it knew of the tabs is stale when it comes back.
        self.clear_tab_slide();
        match show.or_else(|| self.view_tab(view, None)) {
            Some(tab) => self.show(tab, window, cx),
            None if view.paged() => self.show_view_tab(None, window, cx),
            None => self.show_view_tab(None, window, cx),
        }
    }

    /// Chat and Terminals swap; from a home, it goes to the last repo, in the view it was last in.
    pub(super) fn toggle_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.welcome {
            return;
        }
        let next = self.view().other_of(self.repo_view);
        self.set_view(next, None, window, cx);
    }

    /// The repo to show when a home gives way: the last one shown, else the first listed.
    pub(super) fn repo_to_show(&self) -> Option<PathBuf> {
        self.last_repo
            .clone()
            .filter(|last| self.projects.iter().any(|repo| repo.path == *last))
            .or_else(|| self.projects.first().map(|repo| repo.path.clone()))
    }

    /// Choosing Projects: the last home shown, else the first, else a blank view that offers to make one.
    fn choose_projects(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.home_shown() {
            return;
        }
        let home = self
            .last_home
            .clone()
            .filter(|last| self.homes.iter().any(|home| home.path == *last))
            .or_else(|| self.homes.first().map(|home| home.path.clone()));
        match home {
            Some(home) => self.switch_project(home, window, cx),
            None => self.show_projects_blank(window, cx),
        }
    }

    /// The Projects view with no home to show, over the repo on screen.
    pub(super) fn show_projects_blank(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.remember_tab();
        self.view = View::Projects;
        self.clear_tab_slide();
        self.show_blank(window, cx);
    }

    /// The view that goes with the kind of project that just came on screen: Projects for a home, else the repo views.
    pub(super) fn follow_kind(&mut self) {
        let path = self.config.project.clone();
        if self.homes.iter().any(|home| home.path == path) {
            self.view = View::Projects;
            self.last_home = Some(path);
        } else {
            if self.view == View::Projects {
                self.view = self.repo_view;
            }
            if self.projects.iter().any(|repo| repo.path == path) {
                self.last_repo = Some(path);
            }
        }
    }

    /// The home's coordinator chat in a tab of the home on screen: the chat plugin's page with the home's folder and id,
    /// and, for a project just made, its goal as the first message (`first_goal`). Equal args reuse the tab. False without
    /// the chat plugin.
    pub(super) fn open_coordinator(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((plugin, view)) = self.chat.page.clone() else {
            return false;
        };
        if !self.home_shown() {
            return false;
        }
        let home = self.config.project.to_string_lossy().into_owned();
        let mut args = serde_json::json!({ "cwd": home, "home": home, "provider": "claude-code/claude" });
        if let Some((_, goal)) = self.first_goal.take_if(|(goal_home, _)| *goal_home == self.config.project) {
            args["prompt"] = goal.into();
        }
        self.open_plugin_view(&plugin, &view, Some(args), window, cx)
    }

    /// Another project chat of the home `home`, in a tab of its own there: the chat plugin's page with the home's folder and
    /// a new `chat` id, which the threads it starts are kept under. False without the chat plugin.
    pub(super) fn open_project_chat(&mut self, home: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((plugin, view)) = self.chat.page.clone() else {
            return false;
        };
        if !self.homes.iter().any(|listed| listed.path == home) {
            return false;
        }
        if self.welcome || self.config.project != home {
            self.switch_project(home.clone(), window, cx);
        }
        let folder = home.to_string_lossy().into_owned();
        let args = serde_json::json!({ "cwd": folder, "home": folder, "provider": "claude-code/claude", "chat": project_chat_id() });
        let Some(tab) = self.new_plugin_tab(&plugin, &view, Some(args), cx) else {
            return false;
        };
        self.show(Active::Plugin(tab), window, cx);
        true
    }

    /// Chat with no page open: no tab is on screen. Issues, not open then, stands for it, as with the welcome.
    pub(super) fn show_blank(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.begin_fade(cx);
        self.shown.active = Active::Issues;
        self.leave_loose(cx);
        self.sync_plugin_visibility(cx);
        self.sync_pane_visibility(cx);
        self.sync_page_terminals(cx);
        self.sync_project_page(cx);
        self.issues_focus.focus(window, cx);
        self.save(cx);
        cx.notify_workspace();
    }

    /// The chat's page is there to open.
    pub(super) fn has_chat(&self) -> bool {
        self.chat.page.is_some()
    }

    /// Whether the plugin tab's page is the chat's.
    pub(super) fn is_chat_page(&self, plugin: &str, view: &str) -> bool {
        self.chat.page.as_ref().is_some_and(|(chat, page)| chat == plugin && page == view)
    }

    /// Finds the chat in `plugins` again: after every change of them, since render paths ask for it often.
    pub(super) fn find_chat(&mut self) {
        self.chat = Chat {
            page: chat_view(&self.plugins).map(|(plugin, view)| (plugin.to_owned(), view.to_owned())),
            chats_section: chat_plugin(&self.plugins).map(|chat| super::project_sections::section_key(&chat.id, "chats")),
        };
    }

    /// A new chat in the shown project, in a tab of its own. False without the chat plugin.
    pub(super) fn new_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((plugin, view)) = self.chat.page.clone() else {
            return false;
        };
        !self.welcome && self.open_plugin_view(&plugin, &view, None, window, cx)
    }

    /// The agents a new chat can run, one per session provider of the running plugins (`chat_agents`).
    pub(super) fn chat_agents(&self) -> Vec<ChatAgent> {
        match self.has_chat() {
            true => chat_agents(&self.plugins),
            false => Vec::new(),
        }
    }

    /// A new chat that runs `provider` (`<plugin>/<id>`), in a tab of its own, whatever the agent a chat starts with. False
    /// without the chat plugin.
    pub(super) fn new_chat_with(&mut self, provider: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((plugin, view)) = self.chat.page.clone() else {
            return false;
        };
        if self.welcome {
            return false;
        }
        let Some(tab) = self.new_plugin_tab(&plugin, &view, Some(serde_json::json!({ "provider": provider })), cx) else {
            return false;
        };
        self.show(Active::Plugin(tab), window, cx);
        true
    }

    /// What Chat shows with no page open: a chat to start, or the project page without the chat plugin. In Projects, the
    /// view's own blank state.
    pub(super) fn chat_blank_state(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.view() == View::Projects {
            return self.projects_blank_state(cx);
        }
        let (label, glyph) = if self.has_chat() {
            ("New chat", Icon::MessageSquare)
        } else {
            ("Open Project page", Icon::FileText)
        };
        let button = ui::button(
            "chat-blank-open",
            label,
            Variant::Default,
            false,
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(icon(glyph, 16.0, theme::on_foreground()))
                .child(label),
        );
        div()
            .id("chat-blank")
            .track_focus(&self.issues_focus)
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(16.0))
            .p(px(24.0))
            .child(
                div()
                    .text_size(px(14.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme::muted_foreground()))
                    .child("Nothing open in this project"),
            )
            .child(button.children(ui::spot(|| "chat-blank-open".into())).on_click(cx.listener(|this, _, window, cx| {
                if !this.new_chat(window, cx) && this.project_info.is_some() {
                    this.open_project_page(this.config.project.clone(), window, cx);
                }
            })))
            .into_any_element()
    }

    /// `tab` as the file keeps it, by its place among the project's tabs.
    pub(super) fn tab_ref(&self, tab: Option<Active>) -> Option<SavedTabRef> {
        let tab = tab?;
        Some(match tab {
            Active::Terminal(_) => SavedTabRef::Terminal(self.shown.index_of(tab)?),
            Active::Plugin(_) => SavedTabRef::Plugin(self.shown.index_of(tab)?),
            Active::Project => SavedTabRef::Project,
            Active::Issues => SavedTabRef::Issues,
        })
    }

    /// The tab a saved place stands for once the project's tabs are open. `pages` is the id each saved plugin page got.
    pub(super) fn tab_from_ref(&self, saved: Option<SavedTabRef>, pages: &[Option<usize>]) -> Option<Active> {
        Some(match saved? {
            SavedTabRef::Terminal(at) => Active::Terminal(self.shown.terminals.get(at)?.id),
            SavedTabRef::Plugin(at) => Active::Plugin((*pages.get(at)?)?),
            SavedTabRef::Project => Active::Project,
            SavedTabRef::Issues => Active::Issues,
        })
    }

    /// The tabs for the file: what each view last showed. The view in front shows the tab on screen.
    pub(super) fn saved_tabs(&self) -> (Option<SavedTabRef>, Option<SavedTabRef>) {
        let shown = |view: View| {
            if self.view() == view && self.view_tabs(view).contains(&self.shown.active) {
                Some(self.shown.active)
            } else {
                self.slot(view)
            }
        };
        // A home's tab is kept where a repo keeps the Chat view's.
        let paged = if self.view() == View::Projects { View::Projects } else { View::Chat };
        (self.tab_ref(shown(paged)), self.tab_ref(shown(View::Terminals)))
    }
}

/// An agent a new chat can run: a session provider of a running plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ChatAgent {
    /// `<plugin>/<id>`, as the chat's `provider` arg names it.
    pub provider: String,
    pub name: String,
    /// The icon its manifest names.
    pub icon: String,
}

/// The session providers the running plugins declare, with Claude Code first: what the new chat menus list. An agent whose
/// plugin isn't installed or is off isn't here, as there is nothing to start.
pub(super) fn chat_agents(plugins: &[Installed]) -> Vec<ChatAgent> {
    let mut agents: Vec<ChatAgent> = plugins
        .iter()
        .flat_map(|installed| {
            installed.plugin.manifest.contributes.session_providers.iter().map(|provider| ChatAgent {
                provider: format!("{}/{}", installed.id, provider.id),
                name: provider.name.clone(),
                icon: provider.icon.clone(),
            })
        })
        .collect();
    agents.sort_by_key(|agent| agent.provider != "claude-code/claude");
    agents
}

/// Where the chat is, found once per change of the plugins (`Workspace::find_chat`).
#[derive(Default)]
pub(super) struct Chat {
    /// The plugin and view a new chat opens (`chat_view`).
    page: Option<(String, String)>,
    /// The key of the chat plugin's chats section.
    pub(super) chats_section: Option<String>,
}

/// The plugin that is the chat: the first of Wings' own plugins whose manifest asks for `sessionChat`, whatever its id.
pub(super) fn chat_plugin(plugins: &[Installed]) -> Option<&Installed> {
    plugins.iter().find(|installed| wings_plugins::permissions::is_session_chat(&installed.plugin, installed.builtin))
}

/// The plugin and page a new chat opens: the chat plugin's view that opens as a tab and is listed as a new tab, else its
/// first view that opens as a tab, with a page installed. None without the chat plugin.
pub(super) fn chat_view(plugins: &[Installed]) -> Option<(&str, &str)> {
    let installed = chat_plugin(plugins)?;
    let mut tabs = installed
        .plugin
        .manifest
        .contributes
        .views
        .iter()
        .filter(|view| view.opens.iter().any(|place| place == "tab") && installed.pages.iter().any(|page| page.id == view.id));
    let first = tabs.next()?;
    let view = if first.new_tab { first } else { tabs.find(|view| view.new_tab).unwrap_or(first) };
    Some((installed.id.as_str(), view.id.as_str()))
}

/// For the screenshots: the window in a view, with the plugin's page open for Chat to show.
#[cfg(feature = "test-support")]
impl Workspace {
    pub fn shot_view(&mut self, chat: bool, page: Option<(&str, &str)>, hide_sidebar: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((plugin, view)) = page {
            self.open_plugin_view(plugin, view, None, window, cx);
        }
        self.set_view(if chat { View::Chat } else { View::Terminals }, None, window, cx);
        // The sidebar's state is saved, so a second window of a run starts as the first one left it.
        if hide_sidebar == self.sidebar {
            self.toggle_docked(cx);
        }
    }

    /// Chat on a chain of tabs, each opened beside the one before it (`openView` with `after: "self"`), the last shown, as
    /// `(plugin, view, title)`: what the head's menu lists.
    pub fn shot_crumbs(&mut self, chain: &[(&str, &str, &str)], hide_sidebar: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.shot_view(true, chain.first().map(|(plugin, view, _)| (*plugin, *view)), hide_sidebar, window, cx);
        if let Some(first) = self.shown.plugin_tabs.last_mut() {
            first.title = chain[0].2.to_owned().into();
        }
        for (plugin, view, title) in &chain[1..] {
            let opener = self.shown.plugin_tabs.last().map(|tab| tab.id);
            if let Some(id) = self.new_plugin_tab(plugin, view, None, cx) {
                if let Some(tab) = self.shown.plugin_tabs.last_mut() {
                    tab.opener = opener;
                    tab.title = (*title).to_owned().into();
                }
                self.show(Active::Plugin(id), window, cx);
            }
        }
    }

    /// The Projects view: the last home, or its blank state with none. `narrow` takes the sidebar to its narrowest.
    pub fn shot_projects(&mut self, narrow: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.set_view(View::Projects, None, window, cx);
        if narrow {
            self.side.width = 200.0;
        }
        cx.notify_workspace();
    }

    /// The menu of the home at `path`, where the pointer would be.
    pub fn shot_home_menu(&mut self, path: PathBuf, at: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
        self.open_menu(super::context_menu::MenuTarget::Home(path), at, cx);
    }

    /// Chat with every page closed.
    pub fn shot_chat_blank(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.shown.issues_open = false;
        self.set_view(View::Chat, None, window, cx);
    }

    /// Terminals listed under the project with an agent's state: a shell, Claude Code needing you and a working agent.
    pub fn shot_terminal_rows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while self.shown.terminals.len() < 3 {
            self.new_terminal(window, cx);
        }
        let first = self.shown.terminals[0].id;
        for (tab, name) in self.shown.terminals.iter().zip(["zsh", "Claude Code", "Release notes"]) {
            if let Some(entry) = self.panes.get_mut(&tab.focused) {
                entry.name = Some(name.into());
            }
        }
        self.show(Active::Terminal(first), window, cx);
    }

    /// The agents of those terminals, put in after the window has settled: the detection takes them out again.
    pub fn shot_terminal_agents(&mut self, cx: &mut Context<Self>) {
        use crate::agents::{Agent, AgentKind, AgentState};
        let project = self.config.project.to_string_lossy().into_owned();
        let panes: Vec<usize> = self.shown.terminals.iter().map(|tab| tab.focused).collect();
        for (&pane, (name, state)) in
            panes.iter().zip([("zsh", None), ("Claude Code", Some(AgentState::Blocked)), ("Release notes", Some(AgentState::Working))])
        {
            if let Some(state) = state {
                self.agents.insert(
                    pane,
                    Agent {
                        pane_id: pane.to_string(),
                        space_id: project.clone(),
                        pid: 1,
                        kind: AgentKind::Claude,
                        session_id: None,
                        name: Some(name.into()),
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
                    },
                );
            }
        }
        cx.notify_workspace();
    }
}

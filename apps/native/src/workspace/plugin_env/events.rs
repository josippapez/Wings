use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
};

use gpui::Context;

use super::WindowTask;
use crate::{
    page::plugin::{
        Notification, OpenPane, OpenView, SectionRow,
        ui::{Badge, DockStatus, PaneStatus, SidebarLabel},
    },
    workspace::{Active, NotifyWorkspace, Workspace, parts::Piece},
};

/// What a plugin asked of the window, for the window to do.
pub(in crate::workspace) enum UiEvent {
    SaveTabState,
    /// Something to do on the window's thread for a call from Claude Code (`claude`), which waits for it.
    Run(WindowTask),
    /// `Run` that doesn't draw the window afterwards, for the `performance` tool, which must not make frames itself.
    RunQuietly(WindowTask),
    FocusPane {
        pane: String,
        reply: crate::page::runtime::Reply,
    },
    ClosePane {
        pane: String,
        reply: crate::page::runtime::Reply,
    },
    OpenDiff(crate::diff::View),
    UpdateDiff {
        plugin: String,
        id: String,
        update: crate::diff::Update,
    },
    CloseDiff {
        plugin: String,
        id: String,
    },
    OpenPane {
        plan: OpenPane,
        reply: crate::page::runtime::Reply,
    },
    OpenView {
        plan: OpenView,
        reply: crate::page::runtime::Reply,
    },
    /// A page's `openHistory`: the Past sessions sheet, resuming sessions of `agents` in the page.
    OpenHistory {
        agents: Vec<String>,
        reply: crate::page::runtime::Reply,
    },
    /// A page's `showTab`: one of the tabs it opened for its agent comes to the front.
    ShowTab {
        plugin: String,
        frame: u64,
        tab: u64,
        reply: crate::page::runtime::Reply,
    },
    /// A page's `placeTab`: a tab opened for another moves into a tab of its own or back beside its opener, or its opener
    /// comes to the front. `tab` is one the page opened, or none for the page's own tab.
    PlaceTab {
        plugin: String,
        frame: u64,
        tab: Option<u64>,
        to: String,
        reply: crate::page::runtime::Reply,
    },
    /// A page's `showProjectTab`: a tab of the project that holds the page's tab comes to the front.
    ShowProjectTab {
        plugin: String,
        frame: u64,
        tab: u64,
        reply: crate::page::runtime::Reply,
    },
    /// A page's `undockProjectTab`: a terminal tab docked in the page's tab goes back.
    UndockProjectTab {
        plugin: String,
        frame: u64,
        tab: u64,
        reply: crate::page::runtime::Reply,
    },
    /// A page's `closeProjectTab`: a tab of the project that holds the page's tab closes.
    CloseProjectTab {
        plugin: String,
        frame: u64,
        tab: u64,
        reply: crate::page::runtime::Reply,
    },
    /// A page's `openPalette`: the palette opens with the query in its field.
    OpenPalette {
        query: String,
        reply: crate::page::runtime::Reply,
    },
    CloseView {
        plugin: String,
        view: String,
    },
    /// Paste a message into the prompt of the agent in a pane.
    SendToAgent {
        pane: String,
        text: String,
        reply: crate::page::runtime::Reply,
    },
    /// The same for the agent whose session is `session`, wherever it is open.
    SendToSession {
        session: String,
        text: String,
        reply: crate::page::runtime::Reply,
    },
    /// Show a plugin's settings page.
    OpenSettings {
        plugin: String,
    },
    /// Show Settings, Plugins at a plugin, installed or not.
    OpenPlugin {
        plugin: String,
    },
    /// The project list changed, as a plugin made a worktree.
    Projects,
    Git(Vec<String>),
    Badge {
        plugin: String,
        pane: String,
        badge: Option<Badge>,
    },
    Status {
        plugin: String,
        pane: String,
        status: Option<PaneStatus>,
    },
    SidebarLabel {
        plugin: String,
        page: String,
        label: Option<SidebarLabel>,
    },
    DockStatus {
        plugin: String,
        project: Option<String>,
        status: Option<DockStatus>,
    },
    /// A notification for the system to show as the app's own, which only the window's thread can post, and the pane a
    /// click on it goes to.
    SystemNotification {
        notification: gpui::SystemNotification,
        pane: Option<String>,
    },
    /// A notification the system couldn't show, for the window to show itself.
    Notice {
        title: String,
        body: String,
    },
    /// A plugin's notification, for the inbox.
    Notified(Notification),
    /// A page's `copyText`.
    Copy(String),
    /// A page's `openFile`, checked to be a file in one of your projects.
    OpenFile {
        file: PathBuf,
        line: Option<u32>,
    },
    /// A page's `showFile`, checked to be a file in one of your projects.
    ShowFile {
        file: PathBuf,
        line: Option<u32>,
    },
    /// A page's `openInEditor`, checked to be a folder in one of your projects.
    OpenInEditor {
        folder: PathBuf,
        editor: Option<String>,
    },
    ProjectSection {
        plugin: String,
        project: String,
        section: String,
        rows: Option<Vec<SectionRow>>,
    },
    SectionSort {
        plugin: String,
        section: String,
        sort: String,
    },
    /// The chat's `editProject`: the Edit project dialog of the home with this id.
    EditProject(String),
}

impl Workspace {
    /// What the window is doing for plugins, on its own thread.
    pub(in crate::workspace) fn apply_plugin_event(
        &mut self,
        event: UiEvent,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        // Each event draws the whole window again, sidebar, title bar and main column, unless it names the pieces that
        // show what it changed, so one that changes nothing on screen returns before that: plugins send the same badge,
        // status or section rows again on every poll.
        let mut shown_in: Option<&[Piece]> = None;
        match event {
            UiEvent::SaveTabState => return self.save(cx),
            UiEvent::Run(task) => task(self, window, cx),
            UiEvent::RunQuietly(task) => return task(self, window, cx),
            UiEvent::FocusPane { pane, reply } => {
                // A chat's agent is a tab of its own, in whichever project.
                if let Some(tab) = crate::workspace::agent_terminals::page_of_caller(&pane) {
                    let Some(project) = self.all_plugin_tabs().find(|(_, found)| found.id == tab).map(|(project, _)| project.to_path_buf()) else {
                        return reply.err(format!("no tab {pane}"));
                    };
                    self.show_agent_tab(project, tab, window, cx);
                    return reply.ok("null".into());
                }
                let Some(id) = self.plugin_pane(&pane) else {
                    return reply.err(format!("no pane {pane}"));
                };
                if let Some(project) = self.hidden_project_of_pane(id) {
                    self.switch_project(project, window, cx);
                }
                let Some(tab) = self
                    .shown
                    .terminals
                    .iter()
                    .find(|tab| tab.layout.panes().contains(&id))
                else {
                    return reply.err(format!("no pane {pane}"));
                };
                // A tab lent to the chat on screen is shown by the chat, in its pane: the window stays where it is.
                if self.shown.lent.get(&tab.id).is_some_and(|page| self.shown.active == Active::Plugin(*page)) {
                    return reply.ok(serde_json::json!({ "docked": true, "tab": tab.id.to_string() }).to_string());
                }
                // The desktop shows the pane's tab too.
                self.shown.active = Active::Terminal(tab.id);
                self.focus_pane(id, window, cx);
                reply.ok("null".into());
            }
            UiEvent::ClosePane { pane, reply } => {
                reply.done(self.close_named_pane(&pane, window, cx).map(|()| "null".into()))
            }
            UiEvent::OpenDiff(view) => self.open_diff_view(view, window, cx),
            UiEvent::OpenFile { file, line } => self.open_file_in_editor(file, line, None, cx),
            UiEvent::ShowFile { file, line } => self.show_file_view(file, line, window, cx),
            UiEvent::OpenInEditor { folder, editor } => self.open_folder_in_editor(folder, editor.as_deref(), cx),
            UiEvent::UpdateDiff { plugin, id, update } => {
                if let Some((viewer, _)) = &self.plugin_ui.diff {
                    let current = &viewer.read(cx).view;
                    if current.plugin_id == plugin && current.id == id {
                        viewer.update(cx, |viewer, cx| viewer.update(update, cx));
                    }
                }
            }
            UiEvent::CloseDiff { plugin, id } => {
                if self.plugin_ui.diff.as_ref().is_some_and(|(viewer, _)| {
                    let view = &viewer.read(cx).view;
                    view.plugin_id == plugin && view.id == id
                }) {
                    self.close_diff_view(window, cx);
                }
            }
            UiEvent::Projects => self.projects_changed(cx),
            UiEvent::Git(ids) => {
                for installed in &self.plugins {
                    installed.host.publish_git(&ids);
                }
                return;
            }
            UiEvent::OpenPane { plan, reply } => {
                self.open_plugin_pane(plan, reply, window, cx);
            }
            UiEvent::OpenHistory { agents, reply } => self.open_history_resuming(agents, reply, window, cx),
            UiEvent::OpenView { plan, reply } => self.open_view_for_plugin(plan, reply, window, cx),
            UiEvent::ShowTab { plugin, frame, tab, reply } => self.show_opened_tab(&plugin, frame, tab, reply, window, cx),
            UiEvent::PlaceTab { plugin, frame, tab, to, reply } => self.place_opened_tab(&plugin, frame, tab, &to, reply, window, cx),
            UiEvent::ShowProjectTab { plugin, frame, tab, reply } => self.show_project_tab(&plugin, frame, tab, reply, window, cx),
            UiEvent::UndockProjectTab { plugin, frame, tab, reply } => self.undock_project_tab(&plugin, frame, tab, reply, cx),
            UiEvent::CloseProjectTab { plugin, frame, tab, reply } => self.close_project_tab(&plugin, frame, tab, reply, window, cx),
            UiEvent::OpenPalette { query, reply } => self.open_palette_with(&query, reply, window, cx),
            UiEvent::CloseView { plugin, view } => {
                self.close_plugin_view(&plugin, &view, window, cx)
            }
            UiEvent::SendToAgent { pane, text, reply } => {
                self.send_to_agent(&pane, &text, reply, cx)
            }
            UiEvent::SendToSession { session, text, reply } => self.send_to_session(&session, &text, reply, cx),
            UiEvent::OpenSettings { plugin } => self.open_plugin_settings(&plugin, window, cx),
            UiEvent::OpenPlugin { plugin } => self.show_plugin_in_settings(&plugin, window, cx),
            UiEvent::Badge {
                plugin,
                pane,
                badge,
            } => {
                let Some(pane) = self.plugin_pane(&pane) else {
                    return;
                };
                if !set(&mut self.plugin_ui.badges, pane, plugin, badge) {
                    return;
                }
                // Pane cards are in the main column.
                shown_in = Some(&[Piece::Main]);
            }
            UiEvent::Status {
                plugin,
                pane,
                status,
            } => {
                let Some(pane) = self.plugin_pane(&pane) else {
                    return;
                };
                if !set(&mut self.plugin_ui.statuses, pane, plugin, status) {
                    return;
                }
                shown_in = Some(&[Piece::Main]);
            }
            UiEvent::SidebarLabel {
                plugin,
                page,
                label,
            } => {
                let key = (plugin, page);
                if self.plugin_ui.labels.get(&key) == label.as_ref() {
                    return;
                }
                match label {
                    Some(label) => self.plugin_ui.labels.insert(key, label),
                    None => self.plugin_ui.labels.remove(&key),
                };
                // The label is on the project bar's button, in the main column.
                shown_in = Some(&[Piece::Main]);
            }
            UiEvent::DockStatus {
                plugin,
                project,
                status,
            } => {
                // A plugin that stopped has nothing to show.
                if !self.plugins.iter().any(|installed| installed.id == plugin) {
                    return;
                }
                let alerts = self.dock_alerts();
                let has_status = status.is_some();
                if !self.plugin_ui.dock.set(&plugin, project.as_deref(), status) {
                    return;
                }
                if has_status {
                    self.dock_track_focus(&plugin, window, cx);
                }
                // The line shows the status for the project on screen, and every plugin's for all of them.
                if project.is_some_and(|project| project != self.config.project.to_string_lossy()) {
                    return;
                }
                // With the sidebar hidden the title bar counts the plugins that need you.
                shown_in = Some(if self.docked() || self.dock_alerts() == alerts {
                    &[Piece::Sidebar]
                } else {
                    &[Piece::Sidebar, Piece::TitleBar]
                });
            }
            UiEvent::SystemNotification { notification, pane } => {
                if let Some(pane) = pane {
                    let tag = notification.tag.clone();
                    self.plugin_ui.notified_panes.insert(tag, pane);
                }
                cx.show_system_notification(notification)
            }
            UiEvent::Notice { title, body } => self.show_notice(title, body, cx),
            UiEvent::Notified(notification) => self.inbox_plugin(notification),
            UiEvent::Copy(text) => return cx.write_to_clipboard(gpui::ClipboardItem::new_string(text)),
            UiEvent::ProjectSection {
                plugin,
                project,
                section,
                rows,
            } => {
                let key = crate::workspace::project_sections::section_key(&plugin, &section);
                if !self.sections.set(std::path::Path::new(&project), &key, rows) {
                    return;
                }
                shown_in = Some(&[Piece::Sidebar]);
            }
            UiEvent::EditProject(home) => {
                let home = PathBuf::from(home);
                // Only a home Wings lists: the dialog edits its repos.
                if self.homes.iter().any(|known| known.path == home) {
                    self.open_new_project(Some(home), window, cx);
                }
                return;
            }
            UiEvent::SectionSort {
                plugin,
                section,
                sort,
            } => {
                let key = crate::workspace::project_sections::section_key(&plugin, &section);
                if !self.sections.set_sort(&key, &sort) {
                    return;
                }
                shown_in = Some(&[Piece::Sidebar]);
            }
        }
        match shown_in {
            Some(pieces) => self.notify_pieces(pieces, cx),
            None => cx.notify_workspace(),
        }
    }

    /// Draws only `pieces` again, or the whole window while they don't exist yet.
    pub(in crate::workspace) fn notify_pieces(&self, pieces: &[Piece], cx: &mut Context<Self>) {
        match &self.parts {
            Some(parts) => parts.notify(pieces, cx),
            None => cx.notify_workspace(),
        }
    }

    /// A plugin's `openView`: places the view in the sidebar, a tab, a window or a dialog, and answers `reply`.
    pub(in crate::workspace) fn open_view_for_plugin(
        &mut self,
        plan: OpenView,
        reply: crate::page::runtime::Reply,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        // A tab's page in a project not on screen opens its own project's sidebar, which shows when you go there.
        if plan.place == "sidebar"
            && let Some(parked) = plan.tab_project.as_ref().filter(|project| **project != self.config.project).and_then(|project| self.parked.get_mut(project))
        {
            parked.right.get_or_insert_with(Default::default).add((plan.plugin.clone(), plan.id.clone()));
            return reply.done(Ok("null".into()));
        }
        if plan.place == "sidebar" {
            let shown = self.open_sidebar_from_plugin(&plan.plugin, &plan.id, cx);
            reply.done(if shown {
                Ok("null".into())
            } else {
                Err("The view has no native sidebar page".into())
            });
        } else if let Some(caller) = plan.for_caller.clone().filter(|_| plan.place == "tab") {
            self.open_view_for_caller(plan, &caller, reply, window, cx);
        } else if plan.by_other && plan.place == "tab" && plan.project.is_none() && super::super::web_page::is_browser(&plan.plugin, &plan.id) {
            let opened = self.open_web_page(plan.args.unwrap_or_else(|| serde_json::json!({})), window, cx);
            reply.done(opened.map(opened_tab).ok_or_else(|| "The view has no native tab page".into()));
        } else if let Some(chat) = self.chat_to_open_beside(&plan) {
            self.open_view_beside_chat(plan, chat, reply, cx);
        } else if plan.place == "tab" {
            // In that project's tabs without showing it: the project on screen and its tab and keys stay.
            if let Some(project) = plan.project.clone() {
                if !self.knows_project(&project) {
                    return reply.err("The tab's project is no longer open".into());
                }
                let shown = self.config.project.clone();
                let opened = self.in_project(project, window, cx, |this, _, cx| {
                    this.new_plugin_tab(&plan.plugin, &plan.id, plan.args, cx)
                });
                self.show_project_again(shown, window, cx);
                self.sync_plugins(cx);
                return reply.done(opened.map(opened_tab).ok_or_else(|| "The view has no native tab page".into()));
            }
            let before: Vec<usize> = self.shown.plugin_tabs.iter().map(|tab| tab.id).collect();
            let opened = if plan.new_tab {
                self.new_plugin_tab(&plan.plugin, &plan.id, plan.args, cx).inspect(|id| {
                    self.show(Active::Plugin(*id), window, cx);
                })
            } else {
                self.open_plugin_view(&plan.plugin, &plan.id, plan.args, window, cx)
                    .then_some(self.shown.active)
                    .and_then(|active| match active {
                        Active::Plugin(id) => Some(id),
                        _ => None,
                    })
            };
            if let Some(frame) = plan.after.filter(|_| opened.is_some()) {
                self.place_after(&plan.plugin, frame, &before, cx);
            }
            reply.done(opened.map(opened_tab).ok_or_else(|| "The view has no native tab page".into()));
        } else if plan.place == "window" {
            // A size asked for is answered with the size the window got, which the screen may have cut.
            reply.done(self.open_plugin_window(&plan.plugin, &plan.id, plan.args.as_ref(), plan.size, cx).map(|got| {
                got.map_or("null".into(), |(width, height)| serde_json::json!({ "width": width, "height": height }).to_string())
            }));
        } else if plan.place == "modal" {
            reply.done(
                self.open_plugin_modal(&plan.plugin, &plan.id, window, cx)
                    .map(|_| "null".into()),
            );
        } else {
            reply.err(format!("Native views don't open as {} yet", plan.place));
        }
    }
}

/// Sets, or with `None` takes away, what `plugin` shows on `pane`.
/// Whether it changed what the pane shows.
fn set<T: PartialEq>(
    all: &mut HashMap<usize, BTreeMap<String, T>>,
    pane: usize,
    plugin: String,
    value: Option<T>,
) -> bool {
    match value {
        Some(value) => {
            let shown = all.entry(pane).or_default();
            if shown.get(&plugin) == Some(&value) {
                return false;
            }
            shown.insert(plugin, value);
            true
        }
        None => {
            let Some(shown) = all.get_mut(&pane) else {
                return false;
            };
            let removed = shown.remove(&plugin).is_some();
            if shown.is_empty() {
                all.remove(&pane);
            }
            removed
        }
    }
}

/// What `openView` answers for a tab it opened or showed: its id as `list_sessions` and `send_to_agent` name it, so an
/// agent that had a plugin open a chat can message it straight away.
fn opened_tab(id: usize) -> String {
    serde_json::json!({ "tabId": format!("tab-{id}") }).to_string()
}

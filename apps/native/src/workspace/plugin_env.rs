//! What the window gives its plugins, and what it takes from them: the panes plugins are told of, the badges, status
//! strips, notifications and URLs they ask for, the transcript entries Claude writes and the clicks on a badge's buttons.
//!
//! Plugins run on threads of their own, so they reach the window through `AppEnv`, which hands each request to the
//! window as an event; the window applies them on its own thread. The checks are `wings-plugins`' and the host's
//! (`page::plugin::calls`): by the time a request gets here the plugin was allowed to make it.

use crate::workspace::NotifyWorkspace;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use async_channel::Sender;
use gpui::{Context, SharedString, Task, Window};
use wings_spaces::{
    claude_accounts::{self, Accounts},
    spaces::WorktreeSetup,
};

use crate::{
    page::plugin::{
        Env, Notification, OpenPane, OpenView, PanePort, Project, Running, SectionRow,
        ToolCall,
        ui::{Badge, DockStatus, PaneStatus, SidebarLabel},
    },
    ports,
    projects::{Projects, with_setup},
};

use super::{Active, Workspace};

mod events;
mod publish;
mod system;
mod web_jobs;

pub(super) use events::UiEvent;
pub(super) use system::System;
use system::{Os, in_bundle};
use web_jobs::{run_clear_site, run_web};

/// How long a badge's button waits for the plugin before it says the plugin didn't respond: just over the 5 minutes
/// `exec` may take, so an action waiting on a long exec can finish (the desktop's `ask`).
pub(super) const ACTION_TIMEOUT: Duration = Duration::from_secs(310);
/// How long after pasting a message Enter is pressed, as the desktop's `sendToPane`.
const SUBMIT_AFTER: Duration = Duration::from_millis(150);
/// How long a notice the system couldn't show stays in the window.
const NOTICE_FOR: Duration = Duration::from_secs(8);
/// How long a plugin's `readPane` waits for the window to hand over a pane's output, as Claude Code's tools wait.
const PANE_WAIT: Duration = Duration::from_secs(10);

#[cfg(test)]
#[test]
fn dropping_plugin_ui_stops_its_git_watcher() {
    struct End(std::sync::mpsc::Sender<()>);
    impl Drop for End {
        fn drop(&mut self) {
            let _ = self.0.send(());
        }
    }
    let (ended, rx) = std::sync::mpsc::channel();
    let end = End(ended);
    let ui = PluginUi {
        watcher: Some(wings_gitwatch::Watcher::start(
            move || {
                let _keep = &end;
                Vec::new()
            },
            |_| {},
        )),
        ..PluginUi::default()
    };
    drop(ui);
    rx.recv_timeout(Duration::from_secs(5))
        .expect("the watcher thread outlived the workspace's plugin UI");
}

/// The plugins that need a native build, as `(id, name, built for JavaScript)`, for `plugins.json` as written then and the plugins running.
pub(super) type NeedsUpdate = (
    Option<(Option<std::time::SystemTime>, Vec<String>)>,
    Vec<(String, String, bool)>,
);

/// Work for the window's thread, with the window.
pub(super) type WindowTask =
    Box<dyn FnOnce(&mut Workspace, &mut gpui::Window, &mut Context<Workspace>) + Send>;

/// What the window tells the plugins' hosts it knows: the project on screen, and where each pane's shell is.
#[derive(Default)]
struct Known {
    current: Option<PathBuf>,
    shells: Vec<(String, Option<u32>)>,
}

/// The window, as the plugins' hosts see it.
pub(super) struct AppEnv {
    events: Sender<UiEvent>,
    known: Mutex<Known>,
    /// The native app's projects, which the window shows and plugins change.
    projects: Arc<Projects>,
    pub(super) running: Running,
    claude_dir: PathBuf,
    system: Mutex<Arc<dyn System>>,
    /// What Claude Code last told `wings statusline`, for `wings.statusline()`.
    pub(super) statusline: Mutex<wings_connect::statusline::Statusline>,
    /// The installed plugins, which the window and the `wings plugin` CLI change, as the desktop's `AppState.plugins`.
    pub(super) store: Option<Arc<Mutex<wings_plugins::store::Store>>>,
    /// The connections of the socket, told when the plugins' tools change.
    pub(super) clients: Arc<wings_connect::server::Clients>,
    /// The past sessions the Past Sessions sheet lists, for `wings.pastSessions`.
    sessions: super::history::Sessions,
    /// The words plugins narrowed their links to, by plugin and link (`wings.setLinkWords`).
    pub(super) link_words: Mutex<HashMap<(String, String), Arc<HashSet<String>>>>,
    /// The terminal servers, which run the programs tabs keep through a restart.
    #[cfg(unix)]
    servers: std::sync::OnceLock<crate::host::TerminalServers>,
}

impl AppEnv {
    /// The state of a sidebar's page, which only names the sidebar's header (`setTabTitle`): the window draws it again
    /// each time the name changes.
    pub(super) fn sidebar_state(&self) -> crate::page::plugin::FrameState {
        let redraw = self.events.clone();
        crate::page::plugin::FrameState::new(crate::page::plugin::StatePlace::Sidebar, None, |_| Err("A sidebar's page keeps no state".into())).on_agent(
            move || {
                let _ = redraw.try_send(UiEvent::Run(Box::new(|_, _, cx| cx.notify_workspace())));
            },
        )
    }

    pub(super) fn tab_state(
        &self,
        initial: Option<serde_json::Value>,
    ) -> crate::page::plugin::FrameState {
        let (events, redraw, closing, showing, moving) = (self.events.clone(), self.events.clone(), self.events.clone(), self.events.clone(), self.events.clone());
        crate::page::plugin::FrameState::new(
            crate::page::plugin::StatePlace::Tab,
            initial,
            move |_| {
                events
                    .try_send(UiEvent::SaveTabState)
                    .map_err(|_| "The Wings window is closed or busy".into())
            },
        )
        // The sidebar's Agents shows what the tab's agent does and the tab strip its title; nothing in the main column does.
        .on_agent(move || {
            let _ = redraw.try_send(UiEvent::RunQuietly(Box::new(|workspace, _, cx| workspace.tab_agent_changed(cx))));
        })
        .on_close(move |state| {
            let state = state.clone();
            let _ = closing.try_send(UiEvent::Run(Box::new(move |workspace, window, cx| {
                workspace.close_tab_of_page(&state, window, cx);
            })));
        })
        .on_show(move |state| {
            let state = state.clone();
            let _ = showing.try_send(UiEvent::Run(Box::new(move |workspace, window, cx| workspace.show_tab_of(&state, window, cx))));
        })
        .on_move(move |state, folder, reply| {
            let (state, answer) = (state.clone(), reply.clone());
            let moved = moving.try_send(UiEvent::Run(Box::new(move |workspace, window, cx| {
                let project = workspace.move_tab_of(&state, &folder, window, cx);
                answer.done(project.map(|project| serde_json::Value::from(project.to_string_lossy()).to_string()));
            })));
            if moved.is_err() {
                reply.err("The Wings window is closed or busy".into());
            }
        })
    }
    pub(super) fn new(
        events: Sender<UiEvent>,
        claude_dir: PathBuf,
        projects: Arc<Projects>,
        store: Option<wings_plugins::store::Store>,
        socket: Option<PathBuf>,
        state: Option<PathBuf>,
        sessions: super::history::Sessions,
    ) -> Self {
        let os = Os {
            socket,
            state,
            bundle: in_bundle().then(|| events.clone()),
        };
        Self {
            events,
            known: Mutex::default(),
            projects,
            running: Running::default(),
            claude_dir,
            system: Mutex::new(Arc::new(os)),
            statusline: Mutex::default(),
            store: store.map(|store| Arc::new(Mutex::new(store))),
            clients: Arc::default(),
            sessions,
            link_words: Mutex::default(),
            #[cfg(unix)]
            servers: std::sync::OnceLock::new(),
        }
    }

    /// The terminal servers, which run the programs tabs keep through a restart. Set once, before any plugin starts.
    #[cfg(unix)]
    pub(super) fn use_servers(&self, servers: Option<crate::host::TerminalServers>) {
        if let Some(servers) = servers {
            let _ = self.servers.set(servers);
        }
    }

    /// Records in `plugins.json` that the plugin stored or deleted the secret, as the desktop does, so removing the
    /// plugin deletes it. Only under the scope on file: a dev plugin's `dev` scope has no entry to record it in.
    fn note_secret(
        &self,
        plugin: &str,
        scope: &str,
        name: &str,
        stored: bool,
    ) -> Result<(), String> {
        let Some(store) = &self.store else {
            return Ok(());
        };
        let mut store = store.lock().unwrap();
        if store.known_storage_scope(plugin).as_deref() != Some(scope) {
            return Ok(());
        }
        store.note_secret(plugin, name, stored)
    }

    /// Runs `task` on the window's thread and waits up to `wait` for what it returns, for a call from Claude Code.
    pub(super) fn on_window<T: Send + 'static>(
        &self,
        wait: Duration,
        task: impl FnOnce(&mut Workspace, &mut gpui::Window, &mut Context<Workspace>) -> T
        + Send
        + 'static,
    ) -> Result<T, String> {
        self.run_on_window(UiEvent::Run, wait, task)
    }

    /// `on_window`, without the draw of the window that follows it: for what must not make a frame (`performance`).
    pub(super) fn on_window_quietly<T: Send + 'static>(
        &self,
        wait: Duration,
        task: impl FnOnce(&mut Workspace, &mut gpui::Window, &mut Context<Workspace>) -> T
        + Send
        + 'static,
    ) -> Result<T, String> {
        self.run_on_window(UiEvent::RunQuietly, wait, task)
    }

    fn run_on_window<T: Send + 'static>(
        &self,
        event: fn(WindowTask) -> UiEvent,
        wait: Duration,
        task: impl FnOnce(&mut Workspace, &mut gpui::Window, &mut Context<Workspace>) -> T
        + Send
        + 'static,
    ) -> Result<T, String> {
        let (done, answer) = std::sync::mpsc::channel();
        self.events
            .try_send(event(Box::new(move |workspace, window, cx| {
                let _ = done.send(task(workspace, window, cx));
            })))
            .map_err(|_| "The Wings window is closed or busy".to_string())?;
        answer
            .recv_timeout(wait)
            .map_err(|_| "The Wings window didn't answer in time".to_string())
    }

    /// The native app's projects, for Claude Code's tools.
    pub(super) fn spaces(&self) -> &Projects {
        &self.projects
    }

    /// Shows a notification for Claude Code: the system's, which a click on takes to `pane`, else the window's own.
    pub(super) fn show_notification(&self, title: String, body: String, pane: Option<String>) {
        if self.system().notify(&title, &body, pane).is_err() {
            self.send(UiEvent::Notice { title, body });
        }
    }

    /// Tests put their own in place of the system, which would open a browser.
    #[cfg(all(test, feature = "test-support"))]
    pub(super) fn use_system(&self, system: Arc<dyn System>) {
        *self.system.lock().unwrap() = system;
    }

    fn system(&self) -> Arc<dyn System> {
        self.system.lock().unwrap().clone()
    }

    /// Opens `url` in the system browser, whatever the setting for links says.
    pub(super) fn open_in_system_browser(&self, url: &str) -> Result<(), String> {
        self.system().open_url(url)
    }

    pub(super) fn send(&self, event: UiEvent) {
        // Closed when the window is, and a plugin that outlives it has no one to show anything to.
        let _ = self.events.try_send(event);
    }
}

/// What a system notification from the tab of the page `frame` of `plugin` holds in place of a pane id, for a click to find the
/// tab by (`notification_clicked`).
fn tab_target(plugin: &str, frame: u64) -> String {
    format!("tab:{frame}:{plugin}")
}

fn parse_tab_target(target: &str) -> Option<(String, u64)> {
    let (frame, plugin) = target.strip_prefix("tab:")?.split_once(':')?;
    Some((plugin.to_owned(), frame.parse().ok()?))
}

impl Env for AppEnv {
    #[cfg(unix)]
    fn job_server(&self) -> Option<PathBuf> {
        self.servers.get()?.0.current()
    }

    #[cfg(unix)]
    fn replace_job_server(&self, gone: &std::path::Path, error: &str) -> Option<PathBuf> {
        let servers = &self.servers.get()?.0;
        servers.note(&format!(
            "A tab's program couldn't start in the terminal server at {}: {error}",
            gone.display()
        ));
        servers.replace(gone)
    }

    #[cfg(unix)]
    fn left_jobs(&self, plugin: &str) -> Vec<crate::page::plugin::LeftJob> {
        let Some(servers) = self.servers.get() else {
            return Vec::new();
        };
        servers
            .0
            .claim_jobs(plugin)
            .into_iter()
            .map(|(socket, info)| crate::page::plugin::LeftJob { socket, info })
            .collect()
    }

    fn past_sessions(&self, project: &std::path::Path, query: &str, limit: usize) -> Vec<serde_json::Value> {
        let filter = wings_agents::history::Filter {
            project: Some(project.to_string_lossy().into_owned()),
            ..Default::default()
        };
        self.sessions
            .search(query, &filter, limit)
            .sessions
            .into_iter()
            .filter(|hit| hit.agent == wings_agents::history::Agent::Claude)
            .map(|hit| {
                let account = self.sessions.account_label(&hit).map(|name| name.to_string());
                serde_json::json!({
                    "id": hit.id, "title": hit.name.or(hit.title), "firstPrompt": hit.first_prompt, "cwd": hit.cwd,
                    "account": account,
                    "gitBranch": hit.git_branch, "lastActiveMs": hit.last_active_ms, "messages": hit.messages,
                    "matches": hit.matches,
                })
            })
            .collect()
    }
    fn focus_pane(&self, pane: &str, reply: crate::page::runtime::Reply) {
        let event = UiEvent::FocusPane { pane: pane.into(), reply: reply.clone() };
        if self.events.try_send(event).is_err() {
            reply.err("The Wings window is closed or busy".into());
        }
    }
    fn close_pane(&self, pane: &str, reply: crate::page::runtime::Reply) {
        let event = UiEvent::ClosePane { pane: pane.into(), reply: reply.clone() };
        if self.events.try_send(event).is_err() {
            reply.err("The Wings window is closed or busy".into());
        }
    }
    fn open_diff(&self, view: crate::diff::View) -> Result<(), String> {
        self.events
            .try_send(UiEvent::OpenDiff(view))
            .map_err(|_| "The Wings window is closed or busy".into())
    }
    fn update_diff(
        &self,
        plugin: &str,
        id: &str,
        update: crate::diff::Update,
    ) -> Result<(), String> {
        self.events
            .try_send(UiEvent::UpdateDiff {
                plugin: plugin.into(),
                id: id.into(),
                update,
            })
            .map_err(|_| "The Wings window is closed or busy".into())
    }
    fn close_diff(&self, plugin: &str, id: &str) {
        self.send(UiEvent::CloseDiff {
            plugin: plugin.into(),
            id: id.into(),
        });
    }
    fn current_project(&self) -> Option<PathBuf> {
        self.known.lock().unwrap().current.clone()
    }

    fn open_pane(&self, mut plan: OpenPane, reply: crate::page::runtime::Reply) {
        // The first pane a plugin opens in a worktree just made runs the project's setup line before the command.
        plan.input = with_setup(
            self.projects.take_setup(&plan.project).as_deref(),
            plan.input,
        );
        if self
            .events
            .try_send(UiEvent::OpenPane {
                plan,
                reply: reply.clone(),
            })
            .is_err()
        {
            reply.err("The Wings window is closed or busy".into());
        }
    }

    fn open_history(&self, agents: Vec<String>, reply: crate::page::runtime::Reply) {
        if self
            .events
            .try_send(UiEvent::OpenHistory {
                agents,
                reply: reply.clone(),
            })
            .is_err()
        {
            reply.err("The Wings window is closed or busy".into());
        }
    }

    fn show_project_tab(&self, plugin: &str, frame: u64, tab: u64, reply: crate::page::runtime::Reply) {
        if self
            .events
            .try_send(UiEvent::ShowProjectTab {
                plugin: plugin.to_owned(),
                frame,
                tab,
                reply: reply.clone(),
            })
            .is_err()
        {
            reply.err("The Wings window is closed or busy".into());
        }
    }

    fn undock_project_tab(&self, plugin: &str, frame: u64, tab: u64, reply: crate::page::runtime::Reply) {
        if self
            .events
            .try_send(UiEvent::UndockProjectTab {
                plugin: plugin.to_owned(),
                frame,
                tab,
                reply: reply.clone(),
            })
            .is_err()
        {
            reply.err("The Wings window is closed or busy".into());
        }
    }

    fn close_project_tab(&self, plugin: &str, frame: u64, tab: u64, reply: crate::page::runtime::Reply) {
        if self
            .events
            .try_send(UiEvent::CloseProjectTab {
                plugin: plugin.to_owned(),
                frame,
                tab,
                reply: reply.clone(),
            })
            .is_err()
        {
            reply.err("The Wings window is closed or busy".into());
        }
    }

    fn open_palette(&self, query: String, reply: crate::page::runtime::Reply) {
        if self.events.try_send(UiEvent::OpenPalette { query, reply: reply.clone() }).is_err() {
            reply.err("The Wings window is closed or busy".into());
        }
    }

    fn show_tab(&self, plugin: &str, frame: u64, tab: u64, reply: crate::page::runtime::Reply) {
        if self
            .events
            .try_send(UiEvent::ShowTab {
                plugin: plugin.to_owned(),
                frame,
                tab,
                reply: reply.clone(),
            })
            .is_err()
        {
            reply.err("The Wings window is closed or busy".into());
        }
    }

    fn place_tab(&self, plugin: &str, frame: u64, tab: Option<u64>, to: &str, reply: crate::page::runtime::Reply) {
        let event = UiEvent::PlaceTab { plugin: plugin.to_owned(), frame, tab, to: to.to_owned(), reply: reply.clone() };
        if self.events.try_send(event).is_err() {
            reply.err("The Wings window is closed or busy".into());
        }
    }

    fn open_view(&self, plan: OpenView, reply: crate::page::runtime::Reply) {
        if self
            .events
            .try_send(UiEvent::OpenView {
                plan,
                reply: reply.clone(),
            })
            .is_err()
        {
            reply.err("The Wings window is closed or busy".into());
        }
    }
    fn close_view(&self, plugin: &str, view: &str) {
        self.send(UiEvent::CloseView {
            plugin: plugin.to_owned(),
            view: view.to_owned(),
        });
    }

    fn builtin(&self, plugin: &str) -> Option<bool> {
        self.running.builtin(plugin)
    }

    fn view_opens(&self, plugin: &str, id: &str) -> Option<Vec<String>> {
        self.running.view_opens(plugin, id)
    }

    fn session_providers(&self) -> Vec<serde_json::Value> {
        self.running.session_providers()
    }

    fn call_provider(&self, provider: &str, method: &str, params: serde_json::Value, reply: crate::page::runtime::Reply) {
        self.running.call_provider(provider, method, params, reply);
    }

    fn send_frame(&self, from: &str, provider: &str, session: &str, frame: &str) -> Result<(), String> {
        self.running.send_frame(from, provider, session, frame)
    }

    fn emit(&self, from: &str, name: &str, data: &serde_json::Value) {
        self.running.emit(from, name, data);
    }

    fn secret_get(&self, plugin: &str, scope: &str, name: &str) -> Result<Option<String>, String> {
        crate::secrets::get(plugin, scope, name)
    }

    fn secret_set(&self, plugin: &str, scope: &str, name: &str, value: &str) -> Result<(), String> {
        crate::secrets::set(plugin, scope, name, value)?;
        self.note_secret(plugin, scope, name, true)
    }

    fn secret_delete(&self, plugin: &str, scope: &str, name: &str) -> Result<(), String> {
        crate::secrets::delete(plugin, scope, name)?;
        self.note_secret(plugin, scope, name, false)
    }

    fn send_to_session(&self, session: &str, text: &str, reply: crate::page::runtime::Reply) {
        let event = UiEvent::SendToSession { session: session.to_owned(), text: text.to_owned(), reply: reply.clone() };
        if self.events.try_send(event).is_err() {
            reply.err("The Wings window is closed or busy".into());
        }
    }

    fn send_to_agent(&self, pane: &str, text: &str, reply: crate::page::runtime::Reply) {
        if self
            .events
            .try_send(UiEvent::SendToAgent {
                pane: pane.to_owned(),
                text: text.to_owned(),
                reply: reply.clone(),
            })
            .is_err()
        {
            reply.err("The Wings window is closed or busy".into());
        }
    }

    fn open_settings(&self, plugin: &str) -> Result<(), String> {
        self.events
            .try_send(UiEvent::OpenSettings {
                plugin: plugin.to_owned(),
            })
            .map_err(|_| "The Wings window is closed or busy".into())
    }

    fn open_plugin(&self, plugin: &str) -> Result<(), String> {
        self.events
            .try_send(UiEvent::OpenPlugin {
                plugin: plugin.to_owned(),
            })
            .map_err(|_| "The Wings window is closed or busy".into())
    }

    fn call_tool(&self, call: ToolCall, reply: crate::page::runtime::Reply) {
        self.running.call_tool(call, reply);
    }

    fn create_worktree(
        &self,
        project: &str,
        branch: &str,
        base: Option<&str>,
    ) -> Result<Project, String> {
        let made = self.projects.create_worktree(project, branch, base)?;
        // Before the answer, so the window lists it by the time the plugin opens a pane there.
        self.send(UiEvent::Projects);
        Ok(made.into())
    }

    fn worktree_setup(&self, project: &str) -> Result<WorktreeSetup, String> {
        self.projects.worktree_setup(project)
    }

    fn set_worktree_setup(
        &self,
        project: &str,
        include: Option<Vec<String>>,
        setup: Option<String>,
    ) -> Result<(), String> {
        self.projects.set_worktree_setup(project, include, setup)
    }

    fn projects(&self) -> Vec<PathBuf> {
        self.projects.paths()
    }

    fn claude_dirs(&self) -> Vec<PathBuf> {
        claude_accounts::dirs_with_default(self.claude_dir.clone())
    }

    fn claude_config_dir(&self, project: &std::path::Path) -> Option<PathBuf> {
        self.projects.claude_config_dir(project)
    }

    fn claude_accounts(&self) -> Result<Accounts, String> {
        let system = self.system();
        Ok(self
            .projects
            .claude_accounts(|name| system.claude_auth(name)))
    }

    fn claude_accounts_quick(&self) -> Result<Accounts, String> {
        Ok(self.projects.claude_accounts(|name| claude_accounts::AuthStatus {
            logged_in: claude_accounts::login(name).is_some(),
            method: None,
        }))
    }

    fn set_claude_account(&self, project: &str, name: Option<&str>) -> Result<(), String> {
        let system = self.system();
        self.projects
            .set_claude_account(project, name, |name| system.prepare_claude_account(name))?;
        // After the project list is let go of, as it may run `claude`. The assignment stands if this fails.
        if let Some(name) = name {
            system.connect_claude_account(name);
        }
        Ok(())
    }

    fn prepare_claude_account(&self, name: &str) -> Result<(), String> {
        let system = self.system();
        system.prepare_claude_account(name)?;
        system.connect_claude_account(name);
        Ok(())
    }

    fn share_claude_setup(&self, name: &str, on: bool) -> Result<(), String> {
        let system = self.system();
        system.share_claude_setup(name, on)?;
        // Turned off, the account has its own settings.json back, which may lack Wings.
        system.connect_claude_account(name);
        Ok(())
    }

    fn agent_activity(&self, session_id: &str) -> Result<serde_json::Value, String> {
        let activity = wings_agents::agent_activity::fetch_live(session_id)?;
        serde_json::to_value(activity).map_err(|error| error.to_string())
    }

    fn statusline(&self) -> serde_json::Value {
        self.statusline.lock().unwrap().view()
    }

    fn record_usage(
        &self,
        account: Option<&str>,
        five_hour: Option<wings_connect::statusline::Window>,
        seven_day: Option<wings_connect::statusline::Window>,
    ) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        let login = super::claude::login_of(account);
        self.statusline
            .lock()
            .unwrap()
            .record_reported(account, login.as_deref(), five_hour, seven_day, now);
    }

    fn ports(&self) -> Result<Vec<PanePort>, String> {
        let shells = self.known.lock().unwrap().shells.clone();
        ports::scan(&shells)
    }

    fn pane_output(&self, pane: &str) -> Result<Vec<u8>, String> {
        let id = pane.to_owned();
        self.on_window(PANE_WAIT, move |workspace, _, cx| workspace.pane_output(&id, cx))?.ok_or_else(|| format!("no pane {pane}"))
    }

    fn open_url(&self, plugin: &str, url: &str) -> Result<(), String> {
        let (from, address) = (plugin.to_owned(), url.to_owned());
        // The system browser is started here, off the window's thread.
        if self.on_window(PANE_WAIT, move |workspace, window, cx| workspace.open_link_in_browser(&from, &address, window, cx))? {
            return Ok(());
        }
        self.system().open_url(url)
    }

    fn editors(&self) -> Result<(Vec<wings_editors::EditorView>, Option<String>), String> {
        self.on_window(PANE_WAIT, |workspace, _, _| {
            (workspace.editors.clone(), workspace.default_editor().map(|editor| editor.id.clone()))
        })
    }

    fn open_in_editor(&self, folder: &std::path::Path, editor: Option<&str>) -> Result<(), String> {
        self.events
            .try_send(UiEvent::OpenInEditor { folder: folder.to_owned(), editor: editor.map(str::to_owned) })
            .map_err(|_| "The Wings window is closed or busy".into())
    }

    fn open_file(&self, file: &std::path::Path, line: Option<u32>) -> Result<(), String> {
        self.events
            .try_send(UiEvent::OpenFile { file: file.to_owned(), line })
            .map_err(|_| "The Wings window is closed or busy".into())
    }

    fn show_file(&self, file: &std::path::Path, line: Option<u32>) -> Result<(), String> {
        self.events
            .try_send(UiEvent::ShowFile { file: file.to_owned(), line })
            .map_err(|_| "The Wings window is closed or busy".into())
    }

    fn open_local_file(&self, file: &std::path::Path, reveal: bool) -> Result<(), String> {
        self.system().open_local_file(file, reveal)
    }

    fn show_local_file(&self, file: &std::path::Path, view: crate::page::plugin::LocalFileView) -> Result<(), String> {
        let file = file.to_owned();
        self.events
            .try_send(UiEvent::Run(Box::new(move |workspace, _, cx| workspace.show_local_file(file, view, cx))))
            .map_err(|_| "The Wings window is closed or busy".into())
    }

    fn open_web_file(&self, file: &std::path::Path) -> Result<(), String> {
        let file = file.to_owned();
        self.events
            .try_send(UiEvent::Run(Box::new(move |workspace, window, cx| workspace.open_web_file(&file, window, cx))))
            .map_err(|_| "The Wings window is closed or busy".into())
    }

    fn open_link(&self, text: &str) -> Result<(), String> {
        let text = text.to_owned();
        self.on_window(PANE_WAIT, move |workspace, window, cx| workspace.open_link_text(&text, window, cx))?
    }

    fn notify(&self, notification: Notification) -> Result<(), String> {
        let title = notification.system_title();
        // Where the system has no way to show it, the window does, so a notification is never lost.
        if self
            .system()
            .notify(&title, &notification.body, notification.tab.map(|frame| tab_target(&notification.plugin, frame)))
            .is_err()
        {
            self.send(UiEvent::Notice {
                title,
                body: notification.body.clone(),
            });
        }
        self.send(UiEvent::Notified(notification));
        Ok(())
    }

    fn copy_text(&self, text: String) -> Result<(), String> {
        self.events
            .try_send(UiEvent::Copy(text))
            .map_err(|_| "The Wings window is closed or busy".into())
    }

    fn pick_files(&self, multiple: bool, reply: crate::page::runtime::Reply) {
        let spare = reply.clone();
        let event = UiEvent::Run(Box::new(move |_, _, cx| {
            let picked = cx.prompt_for_paths(gpui::PathPromptOptions {
                files: true,
                directories: false,
                multiple,
                prompt: Some("Attach".into()),
            });
            // The files are read off the window's thread: a pick can be megabytes.
            cx.background_executor()
                .spawn(async move {
                    match picked.await {
                        Ok(Ok(paths)) => {
                            reply.ok(crate::page::plugin::picked_images(&paths.unwrap_or_default()))
                        }
                        Ok(Err(error)) => reply.err(format!("The file picker didn't open: {error}")),
                        Err(_) => reply.ok("[]".into()),
                    }
                })
                .detach();
        }));
        if self.events.try_send(event).is_err() {
            spare.err("The Wings window is closed or busy".into());
        }
    }

    fn web(&self, job: crate::web::Job, done: Box<dyn FnOnce(Result<String, String>) + Send>) {
        // The answer comes back to the call's thread through this, once WebKit's completion handler runs.
        let (answer, answered) = std::sync::mpsc::channel::<Result<String, String>>();
        let event = UiEvent::Run(Box::new(move |_, window, cx| run_web(job, answer, window, cx)));
        if self.events.try_send(event).is_err() {
            return done(Err("The Wings window is closed or busy".into()));
        }
        std::thread::spawn(move || done(answered.recv().unwrap_or_else(|_| Err("WebKit didn't answer".into()))));
    }

    fn clear_site(&self, profile: crate::web::Profile, site: crate::web::engine::site::Site, done: Box<dyn FnOnce(Result<String, String>) + Send>) {
        let (answer, answered) = std::sync::mpsc::channel::<Result<String, String>>();
        let event = UiEvent::Run(Box::new(move |_, _, _| run_clear_site(profile, site, answer)));
        if self.events.try_send(event).is_err() {
            return done(Err("The Wings window is closed or busy".into()));
        }
        std::thread::spawn(move || done(answered.recv().unwrap_or_else(|_| Err("WebKit didn't answer".into()))));
    }

    fn set_badge(&self, plugin: &str, pane: &str, badge: Option<Badge>) {
        self.send(UiEvent::Badge {
            plugin: plugin.to_owned(),
            pane: pane.to_owned(),
            badge,
        });
    }

    fn set_pane_status(&self, plugin: &str, pane: &str, status: Option<PaneStatus>) {
        self.send(UiEvent::Status {
            plugin: plugin.to_owned(),
            pane: pane.to_owned(),
            status,
        });
    }

    fn set_sidebar_label(&self, plugin: &str, page: &str, label: Option<SidebarLabel>) {
        self.send(UiEvent::SidebarLabel {
            plugin: plugin.to_owned(),
            page: page.to_owned(),
            label,
        });
    }

    fn set_dock_status(&self, plugin: &str, project: Option<&str>, status: Option<DockStatus>) {
        self.send(UiEvent::DockStatus {
            plugin: plugin.to_owned(),
            project: project.map(str::to_owned),
            status,
        });
    }

    fn set_link_words(&self, plugin: &str, link: &str, words: Option<HashSet<String>>) {
        let key = (plugin.to_owned(), link.to_owned());
        {
            let mut known = self.link_words.lock().unwrap();
            match words {
                Some(words) => known.insert(key, Arc::new(words)),
                None => known.remove(&key),
            };
        }
        self.send(UiEvent::Run(Box::new(|workspace, _, cx| workspace.refresh_links(cx))));
    }

    fn set_session_parents(&self, plugin: &str, parents: Vec<crate::page::plugin::SessionParent>) {
        self.sessions.set_parents(plugin, parents);
    }

    fn set_project_section(
        &self,
        plugin: &str,
        project: &str,
        section: &str,
        rows: Option<Vec<SectionRow>>,
    ) -> Result<(), String> {
        self.events
            .try_send(UiEvent::ProjectSection {
                plugin: plugin.to_owned(),
                project: project.to_owned(),
                section: section.to_owned(),
                rows,
            })
            .map_err(|_| "The Wings window is closed or busy".into())
    }

    fn edit_project(&self, home: &str) {
        self.send(UiEvent::EditProject(home.to_owned()));
    }

    fn set_section_sort(&self, plugin: &str, section: &str, sort: &str) {
        self.send(UiEvent::SectionSort {
            plugin: plugin.to_owned(),
            section: section.to_owned(),
            sort: sort.to_owned(),
        });
    }
}

/// A notification the window shows itself.
pub(super) struct Notice {
    pub(super) id: usize,
    pub(super) title: SharedString,
    pub(super) body: SharedString,
}

/// The plugins' panes, badges and status strips of a window, kept by the window.
#[derive(Default)]
pub(super) struct PluginUi {
    pub(super) diff: Option<(
        gpui::Entity<crate::diff::viewer::Viewer>,
        gpui::Subscription,
    )>,
    /// A file a page asked to show, in the diff's place: one or the other is in the dock.
    pub(super) file: Option<(gpui::Entity<super::file_view::FileView>, gpui::Subscription)>,
    /// Where the diff shows: beside the tab it opened from, or filling the window, and the dock's width.
    pub(super) diff_dock: super::diff::Dock,
    pub(super) windows:
        HashMap<(String, String), gpui::WindowHandle<super::plugin_windows::PluginViewWindow>>,
    pub(super) windows_release: Option<gpui::Subscription>,
    /// The plugin view that shows as a dialog over the window, if one does.
    pub(super) modal: Option<super::plugin_modal::PluginModal>,
    pub(super) windows_closed: Option<gpui::Subscription>,
    watcher: Option<wings_gitwatch::Watcher>,
    watched_projects: Vec<PathBuf>,
    /// A hash of what the plugins were last told of the panes and projects, to tell them only of a change.
    pub(super) signature: u64,
    /// A hash of what the pages that may see their project's tabs were last told of them (`projectTabs`).
    pub(super) project_tabs_signature: Option<u64>,
    /// By pane, then plugin id, which is also the order they are drawn in.
    pub(super) badges: HashMap<usize, BTreeMap<String, Badge>>,
    pub(super) statuses: HashMap<usize, BTreeMap<String, PaneStatus>>,
    /// The local files shown in the right panel, by their key in it (`file_page::key`).
    pub(super) files: HashMap<(String, String), gpui::Entity<super::plugin_ui::FilePage>>,
    /// The label by each sidebar's or view's title bar button, by plugin id and page id.
    pub(super) labels: HashMap<(String, String), SidebarLabel>,
    /// What each plugin shows in the sidebar's plugin line, and the line's state.
    pub(super) dock: super::dock::Dock,
    pub(super) popover: super::plugin_ui::HoverPopover,
    /// What `Workspace::plugins_without_native_build` last found, and when for.
    pub(super) needs_update: std::cell::RefCell<NeedsUpdate>,
    /// The notifications the system couldn't show, newest last.
    pub(super) notices: Vec<Notice>,
    /// The pane each system notification from one came from, by its tag, until it's clicked.
    notified_panes: HashMap<SharedString, String>,
    /// The plugin buttons kept in the project bar, as `plugin:sidebar`, in the order they were pinned.
    pub(super) pinned: Vec<String>,
    /// The project bar's menu of plugin buttons is open.
    pub(super) buttons_menu: bool,
    next_notice: usize,
    notice_timers: Vec<Task<()>>,
    pub(super) right_slide: super::plugin_ui::RightSlide,
    pub(super) right_size: super::right_edge::Size,
    pub(super) right_split: super::right_stack::SplitDrag,
}

impl AppEnv {
    /// Tells `callTool` which plugins run, once they have started.
    pub(super) fn set_plugins(&self, plugins: &[crate::installed::Installed]) {
        for installed in plugins {
            self.running
                .add(&installed.plugin, installed.builtin, &installed.host);
        }
    }
}

impl Workspace {
    pub(super) fn sync_plugin_visibility(&self, cx: &gpui::App) {
        for tab in &self.shown.plugin_tabs {
            tab.page.read(cx).set_visible(self.plugin_tab_visible(tab, cx));
        }
        // A tab opened for another that is the front tab is shown as a page of its own.
        self.tell_placed(cx);
        for parked in self.parked.values() {
            for tab in &parked.tabs.plugin_tabs {
                // Not a tab linked to the front tab, which draws it in its pane from here.
                tab.page.read(cx).set_visible(self.tab_docked(tab, cx));
            }
        }
        for (key, page) in &self.sidebar_pages {
            page.read(cx).set_visible(self.right.contains(key));
        }
    }
    /// The shell `plan` asks for, in its project, which is then the one shown: what `open_plugin_pane` opens before it
    /// places it.
    pub(super) fn start_plugin_pane(
        &mut self,
        plan: &OpenPane,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> Result<usize, String> {
        if !self
            .projects
            .iter()
            .any(|project| project.path == plan.project)
        {
            return Err("The pane's project is no longer open".into());
        }
        let roots: Vec<_> = self
            .projects
            .iter()
            .map(|project| project.path.clone())
            .collect();
        let (_, cwd) = wings_plugins::panes::pane_cwd(&plan.cwd, &roots, None)?;
        self.switch_project(plan.project.clone(), window, cx);
        // The account `openPane` asked for, else the project's. The host checked the plugin may, and the name.
        if let Some(Err(error)) = plan.claude_account.as_ref().map(claude_accounts::pick_dir) {
            return Err(error);
        }
        let pane = self.open_pane_as(Some(cwd), None, plan.claude_account.clone(), cx);
        if let Err(error) = &self.panes[&pane].view {
            let error = error.to_string();
            self.panes.remove(&pane);
            return Err(error);
        }
        Ok(pane)
    }

    pub(super) fn open_plugin_pane(
        &mut self,
        plan: OpenPane,
        reply: crate::page::runtime::Reply,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        if plan.placement == "background" {
            return self.open_plugin_pane_behind(plan, reply, window, cx);
        }
        let replace = plan.replace.clone();
        let beside = plan.beside.clone();
        match self.place_plugin_pane(plan, window, cx) {
            Ok((pane, tab)) => {
                // Beside a chat that draws terminals, in the Chat view, the terminal is lent to the chat and the window
                // stays where it is, as `showProjectTab` does; anywhere else it is a tab that comes to the front.
                let chat = beside
                    .and_then(|(plugin, frame)| self.page_tab_of(&plugin, frame))
                    .filter(|page| self.view().paged() && self.shows_terminals(*page));
                match (chat, tab) {
                    (Some(page), Active::Terminal(id)) => {
                        self.shown.lent.insert(id, page);
                        self.sync_pane_visibility(cx);
                        cx.notify_workspace();
                    }
                    _ => self.show(tab, window, cx),
                }
                // The page's tab goes once its terminal is on screen, as a terminal goes when its session moves to a chat.
                let replaced = replace.and_then(|(plugin, frame)| {
                    self.shown.plugin_tabs.iter().position(|tab| tab.plugin == plugin && tab.state.frame() == Some(frame))
                });
                if let Some(index) = replaced {
                    self.close_plugin_tab(index, window, cx);
                }
                self.sync_plugins(cx);
                reply.ok(serde_json::json!({ "paneId": pane.to_string() }).to_string());
            }
            Err(error) => reply.err(error),
        }
    }

    /// A tab of `plan`'s project with a new shell, the project on screen and its tab and keys left as they are, as the
    /// tabs Claude's `open_pane` opens.
    fn open_plugin_pane_behind(
        &mut self,
        plan: OpenPane,
        reply: crate::page::runtime::Reply,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        let shown = self.config.project.clone();
        let project = plan.project.clone();
        if !self.knows_project(&project) {
            return reply.err("The pane's project is no longer open".into());
        }
        let placed = self.in_project(project, window, cx, |this, window, cx| this.place_plugin_pane(plan, window, cx));
        self.show_project_again(shown, window, cx);
        self.sync_plugins(cx);
        match placed {
            Ok((pane, _)) => reply.ok(serde_json::json!({ "paneId": pane.to_string() }).to_string()),
            Err(error) => reply.err(error),
        }
    }

    /// Back to `shown` when working in another project had to show it, as one not entered yet has to be.
    pub(super) fn show_project_again(&mut self, shown: PathBuf, window: &mut gpui::Window, cx: &mut Context<Self>) {
        if self.config.project != shown {
            self.switch_project(shown, window, cx);
        }
    }

    /// Starts the shell `plan` asks for and puts it in a tab of its own, or in a split of the tab on screen, without
    /// showing it: the pane and its tab.
    pub(super) fn place_plugin_pane(
        &mut self,
        plan: OpenPane,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> Result<(usize, Active), String> {
        let pane = self.start_plugin_pane(&plan, window, cx)?;
        let split =
            (!matches!(plan.placement.as_str(), "tab" | "background"))
                .then_some(self.shown.active)
                .and_then(|active| match active {
                    Active::Terminal(id) => Some(id),
                    _ => None,
                });
        let active = if let Some(id) = split {
            let tab = self.shown.terminals.iter_mut().find(|tab| tab.id == id).unwrap();
            let dir = if plan.placement == "right" {
                crate::layout::Dir::Row
            } else {
                crate::layout::Dir::Column
            };
            tab.layout.split(tab.focused, dir, pane);
            tab.focused = pane;
            tab.zoomed = None;
            Active::Terminal(id)
        } else {
            let id = self.next_tab;
            self.next_tab += 1;
            self.shown.terminals.push(super::TerminalTab {
                id,
                layout: crate::layout::Layout::Pane(pane),
                focused: pane,
                zoomed: None,
                focus: cx.focus_handle().tab_stop(true),
            });
            Active::Terminal(id)
        };
        if let Some(input) = plan.input {
            self.terminal(pane)
                .unwrap()
                .update(cx, |view, cx| view.write_input(&input, cx));
        }
        Ok((pane, active))
    }

    /// Pastes a plugin's message into the prompt of the agent in `pane`, as the desktop's `sendToAgent` does: only an agent
    /// gets it, since a shell would run the text, and not one waiting on an answer, which the text would be taken for.
    /// Nor one where you typed into the prompt and haven't sent it, which the text would be sent with. Enter is pressed
    /// a moment after the paste only while "Let agents message each other" is on and the checks still pass then; the
    /// answer comes after that and says whether it was: `{ submitted }`.
    pub(super) fn send_to_agent(
        &mut self,
        pane: &str,
        text: &str,
        reply: crate::page::runtime::Reply,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.plugin_pane(pane) else {
            return reply.err(format!("unknown pane {pane}"));
        };
        let Some(agent) = self.agents.get(&id) else {
            return reply.err(format!(
                "Pane {pane} isn't running an agent, so Wings won't type into it: a shell would run the text."
            ));
        };
        if agent.state == crate::agents::AgentState::Blocked {
            return reply.err(format!(
                "The agent in pane {pane} is waiting for {}. Try again once it's past that.",
                agent.waiting_for.as_deref().unwrap_or("an answer")
            ));
        }
        let Some(view) = self.terminal(id) else {
            return reply.err(format!("unknown pane {pane}"));
        };
        if view.read(cx).has_typed() {
            return reply.err(format!(
                "Someone typed into the prompt of the agent in pane {pane} and hasn't sent it. Wings won't type over it."
            ));
        }
        view.update(cx, |view, cx| view.paste_text(text, cx));
        if !self.prefs.agents_message {
            return reply.ok(serde_json::json!({ "submitted": false }).to_string());
        }
        // Enter in a write of its own, a moment later, as the desktop's `sendToPane`: one in the paste would be text. The
        // checks run again first, since the agent may have come to a prompt or you may have typed meanwhile; the answer
        // waits for them, so `submitted` says whether Enter was pressed.
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SUBMIT_AFTER).await;
            let submitted = this
                .update(cx, |this, cx| {
                    let agent = this.agents.get(&id)?;
                    let view = this.terminal(id)?;
                    if agent.state == crate::agents::AgentState::Blocked
                        || view.read(cx).has_typed()
                    {
                        return None;
                    }
                    view.update(cx, |view, cx| view.write_input("\r", cx));
                    Some(())
                })
                .ok()
                .flatten()
                .is_some();
            reply.ok(serde_json::json!({ "submitted": submitted }).to_string());
        })
        .detach();
    }

    /// `send_to_agent` to the agent whose session is `session`: in the pane it runs in, or the tab whose page runs it, like a
    /// chat's Claude, with the same checks. A session that isn't open gets nothing, and none is started for it.
    pub(super) fn send_to_session(&mut self, session: &str, text: &str, reply: crate::page::runtime::Reply, cx: &mut Context<Self>) {
        let pane = self.agents.iter().find(|(_, agent)| agent.session_id.as_deref() == Some(session)).map(|(id, _)| id.to_string());
        if let Some(pane) = pane {
            return self.send_to_agent(&pane, text, reply, cx);
        }
        let Some(tab) = self.agent_tabs().into_iter().find(|tab| tab.session_id.as_deref() == Some(session)) else {
            return reply.err("That session isn't open in Wings".into());
        };
        if tab.asking {
            return reply.err(format!("The agent in that session is waiting for an answer ({}). Try again once it's past that.", tab.summary.as_deref().unwrap_or("a prompt")));
        }
        let Some(id) = super::agent_terminals::page_of_caller(&tab.id) else {
            return reply.err("That session isn't open in Wings".into());
        };
        let (page_reply, answer) = crate::page::runtime::Reply::channel();
        self.send_to_tab_agent(id, text, page_reply);
        // The page answers from its own thread, once it is through what it has to do first.
        std::thread::spawn(move || {
            let said = answer.wait(super::claude::WINDOW_WAIT).unwrap_or_else(|| Err("The tab's page didn't answer".into()));
            reply.done(said.and_then(|said| super::claude::tab_answer(&said)).map(|said| said.to_string()));
        });
    }

    /// Clicks on the system's notifications come to `notification_clicked`. Registering wakes the notification centre,
    /// which asks nothing of the user until a notification is posted.
    pub(super) fn listen_for_notification_clicks(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (workspace, handle) = (cx.entity().downgrade(), window.window_handle());
        cx.on_system_notification_response(move |response, cx| {
            let _ = handle.update(cx, |_, window, cx| {
                workspace.update(cx, |this, cx| {
                    this.notification_clicked(&response.tag, window, cx)
                })
            });
        });
    }

    /// Goes to the pane the notification came from, while it's open. macOS has brought Wings forward already.
    pub(super) fn notification_clicked(
        &mut self,
        tag: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pane) = self.plugin_ui.notified_panes.remove(tag) else {
            return;
        };
        // A plugin's notification from a page's tab: the tab comes to the front, in its project, as its row in the sidebar does.
        if let Some((plugin, frame)) = parse_tab_target(&pane) {
            return self.show_page_frame(&plugin, frame, window, cx);
        }
        let Some(id) = self.plugin_pane(&pane) else {
            return;
        };
        let project = self
            .pane_projects()
            .into_iter()
            .find(|(pane, _)| *pane == id)
            .map(|(_, project)| project.to_path_buf());
        if let Some(project) = project {
            self.go_to_pane(project, id, window, cx);
        }
    }

    /// The pane a plugin named, if it is still open: one that closed since the call has nothing to draw on.
    pub(super) fn plugin_pane(&self, pane: &str) -> Option<usize> {
        let pane = pane.parse().ok()?;
        self.panes.contains_key(&pane).then_some(pane)
    }

    /// What the terminal pane `pane` printed lately, oldest first, for Wings' `read_pane` tool and a plugin's
    /// `wings.readPane`. A full-screen program's output is cursor moves, so the screen it leaves is what reads.
    pub(super) fn pane_output(&self, pane: &str, cx: &gpui::App) -> Option<Vec<u8>> {
        let terminal = self.terminal(self.plugin_pane(pane)?)?.read(cx);
        Some(terminal.screen_text().map_or_else(|| terminal.recent_output(), String::into_bytes))
    }

    pub(super) fn show_notice(&mut self, title: String, body: String, cx: &mut Context<Self>) {
        let ui = &mut self.plugin_ui;
        let id = ui.next_notice;
        ui.next_notice += 1;
        ui.notices.push(Notice {
            id,
            title: title.into(),
            body: body.into(),
        });
        ui.notice_timers.push(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(NOTICE_FOR).await;
            let _ = this.update(cx, |this, cx| this.dismiss_notice(id, cx));
        }));
    }

    pub(super) fn dismiss_notice(&mut self, id: usize, cx: &mut Context<Self>) {
        self.plugin_ui.notices.retain(|notice| notice.id != id);
        cx.notify_workspace();
    }
}

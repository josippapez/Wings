//! What a plugin host asks of the app around it. The permission checks and the argument rules are the host's, in
//! `calls`; this is only what the app has to do or know: show a badge, open a URL, say which folders are projects.
//!
//! Every method may be called from any thread, a frame's or a worker's, so an implementation hands work on rather than
//! touching the window.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex, Weak},
};

use serde::Serialize;
use wings_plugins::{
    manifest::Plugin,
    permissions::{may_hear_event, may_use_session_chat},
};
use wings_spaces::{
    claude_accounts::{AccountPick, Accounts},
    spaces::{Space, WorktreeSetup},
};

use super::{
    PluginHost,
    ui::{Badge, DockStatus, PaneStatus, SidebarLabel},
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub name: String,
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    /// The sections the user turned off for this project, as `plugin:section`, so a plugin skips its work for it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub hidden_sections: Vec<String>,
    /// Set for a Projects home, which only Wings' own chat is told about.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub home: Option<ProjectHome>,
}

/// What a home has of its repos, by their project ids.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ProjectHome {
    pub repos: Vec<String>,
}

/// What the window shows of a local file itself, instead of handing it to the file's default app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LocalFileView {
    /// Markdown source, drawn rendered.
    Markdown(String),
    /// Plain text, drawn in a monospace font.
    Text(String),
    /// A file of a kind the window shows but past its size cap: only its name and buttons show.
    TooLarge,
}

/// A project of the list, as plugins know it: its folder is its id.
impl From<Space> for Project {
    fn from(space: Space) -> Self {
        Self {
            id: space.path.clone(),
            name: space.name,
            path: space.path,
            parent_id: None, hidden_sections: Vec::new(), home: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct OpenPane {
    pub cwd: PathBuf,
    pub project: PathBuf,
    pub input: Option<String>,
    /// `tab`, `right`, `down`, or `background`: a tab in its project that is not shown (`openPane`'s `background`).
    pub placement: String,
    /// The Claude Code account the pane's shell runs under instead of its project's (`openPane`'s `claudeAccount`).
    pub claude_account: Option<AccountPick>,
    /// The plugin and frame of the page whose tab the new tab takes the place of (`openPane`'s `"replace"`).
    pub replace: Option<(String, u64)>,
    /// The plugin and frame of the page the new terminal is shown beside, when the window is in the Chat view and that
    /// page draws terminals (`openPane`'s `"beside"`); anywhere else it opens as a tab.
    pub beside: Option<(String, u64)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct OpenView {
    pub plugin: String,
    pub id: String,
    pub place: String,
    pub args: Option<serde_json::Value>,
    /// The width and height in points a window asks for (`as: "window"`).
    pub size: Option<(f64, f64)>,
    pub new_tab: bool,
    /// The project the tab opens in, which Wings then shows, as `openPane` does (`openView`'s `projectId`). None is the
    /// project on screen.
    pub project: Option<PathBuf>,
    /// The frame of the tab a new tab goes right after (`openView`'s `after: "self"`).
    pub after: Option<u64>,
    /// For a sidebar a tab's page opens: the tab's project, whose own sidebar it opens in, shown or not. A chat in a project
    /// not on screen opened a mod's pane in the sidebar of the project that was.
    pub tab_project: Option<PathBuf>,
    /// The pane or tab of the agent a tool call came from, when the tab is for that agent (`openView`'s `for`): it opens right
    /// after that agent's tab, with it as its opener, and its page draws it.
    pub for_caller: Option<String>,
    /// Another plugin opens it than the one whose view it is.
    pub by_other: bool,
}

/// One plugin's call of another's tool, as the app is asked to run it. The caller's permission is checked.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolCall {
    pub target: String,
    pub tool: String,
    pub input: serde_json::Value,
    pub project: Option<Project>,
}

/// Who a call from Claude Code comes from, as a plugin's handler is told: the pane, its project and the agent session
/// in it, each null when there is none (the desktop's `caller`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClaudeCaller {
    pub pane_id: Option<String>,
    pub project: serde_json::Value,
    pub session: serde_json::Value,
}

/// A running plugin, as another plugin's `callTool` finds it.
struct Target {
    plugin: Plugin,
    builtin: bool,
    /// The tools its manifest declares.
    tools: Vec<String>,
    host: Weak<PluginHost>,
}

/// How long a session provider has to answer a call before the caller is told it didn't.
pub const PROVIDER_CALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

/// The plugins an app runs, for the calls between them. It holds no plugin alive. The second field is the provider call
/// timeout in milliseconds, 0 for `PROVIDER_CALL_TIMEOUT` (tests set a short one).
#[derive(Default)]
pub struct Running(Mutex<HashMap<String, Target>>, std::sync::atomic::AtomicU64);

impl Running {
    /// Makes `host` the plugin `plugin` is run by, `builtin` if it is one of Wings' own.
    pub fn add(&self, plugin: &Plugin, builtin: bool, host: &Arc<PluginHost>) {
        let mut running = self.0.lock().unwrap();
        let before = provider_list(&running);
        running.insert(
            plugin.manifest.id.clone(),
            Target {
                plugin: plugin.clone(),
                builtin,
                tools: plugin
                    .manifest
                    .contributes
                    .mcp_tools
                    .iter()
                    .map(|tool| tool.name.clone())
                    .collect(),
                host: Arc::downgrade(host),
            },
        );
        tell_providers(&running, &before);
    }

    /// The plugin stopped: other plugins' calls to it fail as for one that never ran.
    pub fn remove(&self, plugin: &str) {
        let mut running = self.0.lock().unwrap();
        let before = provider_list(&running);
        running.remove(plugin);
        tell_providers(&running, &before);
    }

    /// The session providers of the running plugins, each `{ provider: "<plugin>/<id>", plugin, id, name, icon? }`, in
    /// the order of their plugins' ids.
    pub fn session_providers(&self) -> Vec<serde_json::Value> {
        provider_list(&self.0.lock().unwrap())
    }

    /// Hands the call `method` to the main of the session provider `provider` (`<plugin>/<id>`), or answers `reply` with
    /// why it can't. The host has checked the caller may.
    pub fn call_provider(&self, provider: &str, method: &str, params: serde_json::Value, reply: crate::page::runtime::Reply) {
        let found = {
            let running = self.0.lock().unwrap();
            provider.split_once('/').and_then(|(plugin, id)| {
                let target = running.get(plugin)?;
                let declared = target.plugin.manifest.contributes.session_providers.iter().any(|p| p.id == id);
                declared.then(|| (id.to_owned(), target.host.upgrade()))
            })
        };
        match found {
            Some((id, Some(host))) => {
                let timeout = match self.1.load(std::sync::atomic::Ordering::Relaxed) {
                    0 => PROVIDER_CALL_TIMEOUT,
                    ms => std::time::Duration::from_millis(ms),
                };
                host.run_provider_call(&id, method, params, timeout, reply)
            }
            _ => reply.err(format!("There is no session provider {provider}. Its plugin may be turned off or not installed.")),
        }
    }

    /// A shorter provider call timeout, for tests.
    #[cfg(test)]
    pub(crate) fn set_provider_timeout(&self, timeout: std::time::Duration) {
        self.1.store(timeout.as_millis() as u64, std::sync::atomic::Ordering::Relaxed);
    }

    /// Hands `frame` (the JSON text of a checked frame of the session `session`) the plugin `from` streamed as its provider
    /// `provider` to the main of every running plugin that may act as the Session chat, in order, tagged with
    /// `<from>/<provider>`, and to the pages of those plugins that follow that session, paced (`PluginHost::hear_session_frame`).
    /// Only a plugin that declares `provider` sends. Fails when a consumer is too far behind to take it.
    pub fn send_frame(&self, from: &str, provider: &str, session: &str, frame: &str) -> Result<(), String> {
        let running = self.0.lock().unwrap();
        let declared = running.get(from).is_some_and(|sender| sender.plugin.manifest.contributes.session_providers.iter().any(|p| p.id == provider));
        if !declared {
            return Err(format!("{from} has no session provider {provider}"));
        }
        let name = format!("{from}/{provider}");
        let tag = serde_json::Value::String(name.clone());
        let text = format!(r#"{{"provider":{tag},"frame":{frame}}}"#);
        let mut behind = false;
        // Neither waits for a frame: each only queues the text, so holding `running` here holds up no page.
        for target in running.values() {
            if may_use_session_chat(&target.plugin)
                && let Some(host) = target.host.upgrade()
            {
                behind |= !host.hear_frame(&text);
                behind |= !host.hear_session_frame(&name, session, &text);
            }
        }
        if behind { Err("The chat is too far behind to take this frame. Ask it to read the session again".into()) } else { Ok(()) }
    }

    /// Whether the plugin is one of Wings' own, or `None` when it doesn't run here.
    pub fn builtin(&self, plugin: &str) -> Option<bool> {
        self.0
            .lock()
            .unwrap()
            .get(plugin)
            .map(|target| target.builtin)
    }

    /// Where the running plugin's view `id` opens (its manifest's `opens`), or `None` when the plugin doesn't run here or
    /// has no such view.
    pub fn view_opens(&self, plugin: &str, id: &str) -> Option<Vec<String>> {
        let running = self.0.lock().unwrap();
        let target = running.get(plugin)?;
        target.plugin.manifest.contributes.views.iter().find(|view| view.id == id).map(|view| view.opens.clone())
    }

    /// Sends the event `name` with `data` of the plugin `from` to the main of every other running plugin that declared
    /// `<from> <name>` in its `events`. Only Wings' own plugins send and hear events.
    pub fn emit(&self, from: &str, name: &str, data: &serde_json::Value) {
        let running = self.0.lock().unwrap();
        if running.get(from).is_none_or(|sender| !sender.builtin) {
            return;
        }
        let text = serde_json::json!({ "from": from, "name": name, "data": data }).to_string();
        for (id, target) in running.iter() {
            if id != from
                && target.builtin
                && may_hear_event(&target.plugin, from, name)
                && let Some(host) = target.host.upgrade()
            {
                host.hear_event(&text);
            }
        }
    }

    /// Every running plugin's MCP tools, as Claude Code lists them, `<plugin>__<tool>`, and what only Wings' bridge reads.
    pub fn mcp_tools(&self) -> Vec<serde_json::Value> {
        self.mcp_tool_groups().into_iter().flat_map(|(_, tools)| tools).collect()
    }

    /// `mcp_tools` by plugin, each with the plugin's display name, in the order of their ids.
    pub fn mcp_tool_groups(&self) -> Vec<(String, Vec<serde_json::Value>)> {
        let running = self.0.lock().unwrap();
        let mut ids: Vec<&String> = running.keys().collect();
        ids.sort();
        ids.into_iter()
            .map(|id| {
                let manifest = &running[id].plugin.manifest;
                let tools = manifest
                    .contributes
                    .mcp_tools
                    .iter()
                    .map(|tool| {
                        let mut listed = serde_json::json!({
                            "name": format!("{id}__{}", tool.name),
                            "description": tool.description,
                            "inputSchema": tool.input_schema,
                        });
                        // The MCP bridge waits this long for the tool (`wings_connect::bridge`), and tells Claude nothing of it.
                        if let Some(seconds) = tool.max_seconds {
                            listed["maxSeconds"] = seconds.into();
                        }
                        if tool.always_load {
                            listed = wings_connect::server::always_load(listed);
                        }
                        if tool.cli_only { wings_connect::server::cli_only(listed) } else { listed }
                    })
                    .collect();
                (manifest.name.clone(), tools)
            })
            .collect()
    }

    /// The `mcpInstructions` line of every running plugin that has one.
    pub fn mcp_instructions(&self) -> Vec<String> {
        let running = self.0.lock().unwrap();
        let mut ids: Vec<&String> = running.keys().collect();
        ids.sort();
        ids.into_iter()
            .map(|id| {
                running[id]
                    .plugin
                    .manifest
                    .contributes
                    .mcp_instructions
                    .clone()
            })
            .filter(|line| !line.is_empty())
            .collect()
    }

    /// How long the running plugin `plugin`'s tool `tool` may take, as its manifest says (`maxSeconds`).
    pub fn tool_max_seconds(&self, plugin: &str, tool: &str) -> Option<u32> {
        let running = self.0.lock().unwrap();
        let tools = &running.get(plugin)?.plugin.manifest.contributes.mcp_tools;
        tools.iter().find(|declared| declared.name == tool)?.max_seconds
    }

    /// The running plugins that answer the Claude Code hook `event`.
    pub fn hooked(&self, event: &str) -> Vec<String> {
        let running = self.0.lock().unwrap();
        let mut ids: Vec<String> = running
            .iter()
            .filter(|(_, target)| {
                target
                    .plugin
                    .manifest
                    .contributes
                    .hooks
                    .iter()
                    .any(|h| h == event)
            })
            .map(|(id, _)| id.clone())
            .collect();
        ids.sort();
        ids
    }

    /// Hands Claude Code's call of the plugin's tool `tool`, or with `hook` its hook `tool`, to the plugin's main, or
    /// answers `reply` with why it can't, in the desktop's words.
    pub fn call_for_claude(
        &self,
        plugin: &str,
        tool: &str,
        input: serde_json::Value,
        caller: &ClaudeCaller,
        hook: bool,
        reply: crate::page::runtime::Reply,
    ) {
        let target = {
            let running = self.0.lock().unwrap();
            running.get(plugin).map(|target| {
                let declared = if hook {
                    target
                        .plugin
                        .manifest
                        .contributes
                        .hooks
                        .iter()
                        .any(|h| h == tool)
                } else {
                    target.tools.iter().any(|t| t == tool)
                };
                (declared, target.host.upgrade())
            })
        };
        match target {
            Some((true, Some(host))) => host.run_for_claude(tool, input, caller, hook, reply),
            Some((false, Some(_))) => reply.err(format!("{plugin} has no tool {tool}")),
            _ => reply.err(format!("{plugin} is turned off in Wings")),
        }
    }

    /// Hands the call to the plugin's main, or answers `reply` with why it can't.
    pub fn call_tool(&self, call: ToolCall, reply: crate::page::runtime::Reply) {
        let target = {
            let running = self.0.lock().unwrap();
            running
                .get(&call.target)
                .map(|target| (target.tools.contains(&call.tool), target.host.upgrade()))
        };
        match target {
            Some((true, Some(host))) => {
                host.run_tool(&call.tool, call.input, call.project.as_ref(), reply)
            }
            Some((false, Some(_))) => {
                reply.err(format!("{} has no tool {}", call.target, call.tool))
            }
            _ => reply.err(format!("{} is turned off or not installed", call.target)),
        }
    }
}

/// The session providers the running plugins declare.
fn provider_list(running: &HashMap<String, Target>) -> Vec<serde_json::Value> {
    let mut ids: Vec<&String> = running.keys().collect();
    ids.sort();
    ids.into_iter()
        .flat_map(|plugin| {
            running[plugin].plugin.manifest.contributes.session_providers.iter().map(move |provider| {
                let mut listed = serde_json::json!({
                    "provider": format!("{plugin}/{}", provider.id),
                    "plugin": plugin,
                    "id": provider.id,
                    "name": provider.name,
                });
                if !provider.icon.is_empty() {
                    listed["icon"] = provider.icon.clone().into();
                }
                listed
            })
        })
        .collect()
}

/// Tells the main of every plugin that may act as the Session chat the new provider list, if it isn't `before`.
fn tell_providers(running: &HashMap<String, Target>, before: &[serde_json::Value]) {
    let now = provider_list(running);
    if now == before {
        return;
    }
    let text = serde_json::Value::Array(now).to_string();
    for target in running.values() {
        if may_use_session_chat(&target.plugin)
            && let Some(host) = target.host.upgrade()
        {
            host.hear_providers(&text);
        }
    }
}

/// One program listening for TCP connections that `localhost` reaches, as `wings.ports` lists them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PanePort {
    pub pane_id: String,
    pub pid: u32,
    /// The program, like `node` or `Python`.
    pub name: String,
    pub port: u16,
    /// When the program started, in ms since the epoch.
    pub started_at: u64,
}

/// A button on a plugin's notification, as the desktop's `cleanButtons` keeps it: `Open` shows one of the plugin's views
/// that open as a tab, `Url` opens a web page, which the app checks against the plugin's `openUrl` grant on the click.
#[derive(Clone, Debug, PartialEq)]
pub enum NotifyButton {
    Open {
        label: String,
        view: String,
        args: Option<serde_json::Value>,
    },
    Url {
        label: String,
        url: String,
    },
}

impl NotifyButton {
    pub fn label(&self) -> &str {
        match self {
            NotifyButton::Open { label, .. } | NotifyButton::Url { label, .. } => label,
        }
    }
}

/// A plugin's notification, checked and cut to length by the host.
#[derive(Clone, Debug, PartialEq)]
pub struct Notification {
    pub plugin: String,
    /// The plugin's name, which leads the system notification's title and names it in the inbox.
    pub name: String,
    /// The title without the plugin's name.
    pub title: String,
    pub body: String,
    /// The folder of the project its tabs open in; else they open in the one on screen.
    pub project: Option<String>,
    pub buttons: Vec<NotifyButton>,
    /// The frame of the page whose tab a click on the system's notification comes back to (`notify`'s `tab`).
    pub tab: Option<u64>,
}

impl Notification {
    /// The system notification's title: the plugin's name leads it, so a plugin can't pass for Wings or Claude.
    pub fn system_title(&self) -> String {
        format!("{}: {}", self.name, self.title)
    }
}

/// The app a host runs in.
pub trait Env: Send + Sync + 'static {
    fn open_diff(&self, _view: crate::diff::View) -> Result<(), String> {
        Err("Native diffs aren't available in this host".into())
    }
    fn update_diff(
        &self,
        _plugin: &str,
        _id: &str,
        _update: crate::diff::Update,
    ) -> Result<(), String> {
        Err("Native diffs aren't available in this host".into())
    }
    fn close_diff(&self, _plugin: &str, _id: &str) {}
    fn current_project(&self) -> Option<PathBuf> {
        None
    }
    fn open_pane(&self, _plan: OpenPane, reply: crate::page::runtime::Reply) {
        reply.err("Opening panes isn't available".into());
    }
    fn open_view(&self, _plan: OpenView, reply: crate::page::runtime::Reply) {
        reply.err("Opening views isn't available".into());
    }
    /// Brings the tab `tab` to the front, when it is one the tab of the page `frame` of `plugin` opened for its agent (`openView`'s
    /// `for`); anything else is refused.
    fn show_tab(&self, _plugin: &str, _frame: u64, _tab: u64, reply: crate::page::runtime::Reply) {
        reply.err("Showing tabs isn't available".into());
    }
    /// Moves a tab opened for another (`placeTab`): `tab`, one the tab of the page `frame` of `plugin` opened, or that page's own
    /// tab when none, goes `to` a tab of its own ("own") or back beside its opener ("beside"), or its opener puts it away ("away"), or its opener comes to the front
    /// ("opener").
    fn place_tab(&self, _plugin: &str, _frame: u64, _tab: Option<u64>, _to: &str, reply: crate::page::runtime::Reply) {
        reply.err("Moving tabs isn't available".into());
    }
    /// Brings the tab `tab` to the front, when it is a tab of the project that holds the tab of the page `frame` of `plugin`
    /// (`showProjectTab`); a tab of another project, or none, is refused.
    fn show_project_tab(&self, _plugin: &str, _frame: u64, _tab: u64, reply: crate::page::runtime::Reply) {
        reply.err("Switching tabs isn't available".into());
    }
    /// Gives back the terminal tab `tab` that `showProjectTab` docked in the tab of the page `frame` of `plugin`
    /// (`undockProjectTab`); one docked elsewhere, or not at all, stays as it is.
    fn undock_project_tab(&self, _plugin: &str, _frame: u64, _tab: u64, reply: crate::page::runtime::Reply) {
        reply.err("Undocking tabs isn't available".into());
    }
    /// Closes the tab `tab` of the project that holds the tab of the page `frame` of `plugin` (`closeProjectTab`); that
    /// page's own tab, a tab of another project, or none, is refused.
    fn close_project_tab(&self, _plugin: &str, _frame: u64, _tab: u64, reply: crate::page::runtime::Reply) {
        reply.err("Closing tabs isn't available".into());
    }
    /// Opens Wings' palette with `query` in its field (`openPalette`).
    fn open_palette(&self, _query: String, reply: crate::page::runtime::Reply) {
        reply.err("The palette isn't available".into());
    }
    fn focus_pane(&self, _pane: &str, reply: crate::page::runtime::Reply) {
        reply.err("Focusing panes isn't available".into());
    }
    /// Opens the Past sessions sheet over the project on screen, whose Resume continues a session of one of `agents` (as
    /// a view's `resumes` names them) in the page that asked: `reply` gets `{ resume, cwd }` then, or null once the sheet
    /// closes otherwise.
    fn open_history(&self, _agents: Vec<String>, reply: crate::page::runtime::Reply) {
        reply.err("Past sessions aren't available in this host".into());
    }
    /// The Claude Code sessions of the project in `project`, most recent first, matching `query`: each its `id`,
    /// `title`, `firstPrompt`, `cwd`, `gitBranch`, `lastActiveMs` and `messages`. Reads transcripts: off the frame's thread.
    fn past_sessions(&self, _project: &std::path::Path, _query: &str, _limit: usize) -> Vec<serde_json::Value> {
        Vec::new()
    }
    /// Ends a pane's program and closes the pane, in the project on screen.
    fn close_pane(&self, _pane: &str, reply: crate::page::runtime::Reply) {
        reply.err("Closing panes isn't available".into());
    }
    /// Closes the plugin's page `view` wherever the app shows it.
    fn close_view(&self, _plugin: &str, _view: &str) {}
    /// Whether the plugin is one of Wings' own, or `None` when it doesn't run here.
    fn builtin(&self, _plugin: &str) -> Option<bool> {
        None
    }
    /// Where the view `id` of another running plugin opens, or `None` when it doesn't run here or has no such view.
    fn view_opens(&self, _plugin: &str, _id: &str) -> Option<Vec<String>> {
        None
    }
    /// Runs the tool of another running plugin, and answers `reply` with `{ text, isError }`, now or later.
    fn call_tool(&self, call: ToolCall, reply: crate::page::runtime::Reply) {
        reply.err(format!("{} is turned off or not installed", call.target));
    }
    /// The session providers of the running plugins (`Running::session_providers`). The host has checked the plugin may.
    fn session_providers(&self) -> Vec<serde_json::Value> {
        Vec::new()
    }
    /// Calls the session provider `provider`'s `method` and answers `reply` with its JSON, now or later. The host has
    /// checked the plugin may and that the names are well formed.
    fn call_provider(&self, provider: &str, _method: &str, _params: serde_json::Value, reply: crate::page::runtime::Reply) {
        reply.err(format!("There is no session provider {provider}"));
    }
    /// Streams `frame`, the JSON text of a checked frame of the session `session`, as the plugin `from`'s session provider
    /// `provider` (`Running::send_frame`). The host has checked `from` declares it.
    fn send_frame(&self, _from: &str, _provider: &str, _session: &str, _frame: &str) -> Result<(), String> {
        Ok(())
    }
    /// Makes a git worktree of the project in folder `project`, on a new `branch` from `base` or the repo's default
    /// branch, and lists it under that project. The host has checked the plugin may.
    fn create_worktree(
        &self,
        _project: &str,
        _branch: &str,
        _base: Option<&str>,
    ) -> Result<Project, String> {
        Err("Worktrees aren't available in this host".into())
    }
    /// What the new worktrees of the project in folder `project` get.
    fn worktree_setup(&self, _project: &str) -> Result<WorktreeSetup, String> {
        Err("Worktrees aren't available in this host".into())
    }
    /// Changes the worktree setup of the project in folder `project`, only what is given: include pattern lines (none
    /// resets to the default list) and the setup line (blank clears it).
    fn set_worktree_setup(
        &self,
        _project: &str,
        _include: Option<Vec<String>>,
        _setup: Option<String>,
    ) -> Result<(), String> {
        Err("Worktrees aren't available in this host".into())
    }
    /// Tells the other plugins that listen for the event `name` of plugin `from` (`wings.emit`). The host has checked
    /// `name` and `data`.
    fn emit(&self, _from: &str, _name: &str, _data: &serde_json::Value) {}
    /// The secret `name` the plugin `plugin` kept under its install scope `scope`, if it kept one. The host has checked
    /// the plugin may.
    fn secret_get(
        &self,
        _plugin: &str,
        _scope: &str,
        _name: &str,
    ) -> Result<Option<String>, String> {
        Err("Secrets aren't available in this host".into())
    }
    fn secret_set(
        &self,
        _plugin: &str,
        _scope: &str,
        _name: &str,
        _value: &str,
    ) -> Result<(), String> {
        Err("Secrets aren't available in this host".into())
    }
    fn secret_delete(&self, _plugin: &str, _scope: &str, _name: &str) -> Result<(), String> {
        Err("Secrets aren't available in this host".into())
    }
    /// Pastes `text` into the prompt of the agent in pane `pane` and answers `{ "submitted": bool }`, now or later.
    /// The host has checked the plugin may, and that the text is a message.
    fn send_to_agent(&self, _pane: &str, _text: &str, reply: crate::page::runtime::Reply) {
        reply.err("Sending messages to agents isn't available in this host".into());
    }
    /// `send_to_agent`, to the agent whose session is `session`, in whichever pane or tab it is open now.
    fn send_to_session(&self, _session: &str, _text: &str, reply: crate::page::runtime::Reply) {
        reply.err("Sending messages to agents isn't available in this host".into());
    }
    /// Shows the settings page of `plugin`, which the host has checked it has.
    fn open_settings(&self, _plugin: &str) -> Result<(), String> {
        Err("Plugin settings aren't available in this host".into())
    }
    /// Shows Settings, Plugins at the plugin `plugin`, installed or not.
    fn open_plugin(&self, _plugin: &str) -> Result<(), String> {
        Err("Plugins aren't available in this host".into())
    }
    /// The folders of the app's projects, which `exec` may run in.
    fn projects(&self) -> Vec<PathBuf>;
    /// The folders of the Claude Code accounts, the default one's first: where the transcripts are.
    fn claude_dirs(&self) -> Vec<PathBuf>;
    /// The folder for `CLAUDE_CONFIG_DIR` in a new terminal of the project in folder `project`: its account's, or `None`
    /// for the default account.
    fn claude_config_dir(&self, _project: &std::path::Path) -> Option<PathBuf> {
        None
    }
    /// The Claude Code accounts, and the one each project's terminals use.
    fn claude_accounts(&self) -> Result<Accounts, String> {
        Err("Claude Code accounts aren't available in this host".into())
    }
    /// `claude_accounts`, where whether an account is signed in is the hint its config gives instead of `claude auth
    /// status`'s answer, so it is quick.
    fn claude_accounts_quick(&self) -> Result<Accounts, String> {
        self.claude_accounts()
    }
    /// Makes new terminals in the project in folder `project` use the account `name`, or the default account with
    /// `None`. The host has checked the plugin may, and that `name` is an account name.
    fn set_claude_account(&self, _project: &str, _name: Option<&str>) -> Result<(), String> {
        Err("Claude Code accounts aren't available in this host".into())
    }
    /// Gets the named account ready for a terminal a plugin opens in it: its folder, then its share of the default
    /// account's setup unless that is off, then Wings in its Claude Code. The host has checked the plugin may, and that
    /// `name` is an account name. May run `claude`: called on a thread of its own.
    fn prepare_claude_account(&self, _name: &str) -> Result<(), String> {
        Err("Claude Code accounts aren't available in this host".into())
    }
    /// Turns on or off that the named account uses the default account's setup. The host has checked the plugin may,
    /// and that `name` is an account name.
    fn share_claude_setup(&self, _name: &str, _on: bool) -> Result<(), String> {
        Err("Claude Code accounts aren't available in this host".into())
    }
    /// What the OpenCode session `session_id` is doing, as `wings.agentActivity` answers it, asked of OpenCode's
    /// background service. The host has checked the plugin may. Takes a while: called on a thread of its own.
    fn agent_activity(&self, _session_id: &str) -> Result<serde_json::Value, String> {
        Err("Agent activity isn't available in this host".into())
    }
    /// What Claude Code last told `wings statusline`, as `wings.statusline()` resolves it: `{ rateLimits, sessions }`.
    /// The host has checked the plugin may.
    fn statusline(&self) -> serde_json::Value {
        serde_json::json!({ "rateLimits": [], "sessions": {} })
    }
    /// Keeps the limits of `account` (`None` the default one) a plugin heard from Claude Code, as `wings.reportUsage`
    /// passes them on. The host has checked the plugin may.
    fn record_usage(
        &self,
        _account: Option<&str>,
        _five_hour: Option<wings_connect::statusline::Window>,
        _seven_day: Option<wings_connect::statusline::Window>,
    ) {
    }
    /// The local ports the programs in the panes listen on. Takes a while: called on a thread of its own.
    fn ports(&self) -> Result<Vec<PanePort>, String>;
    /// What the terminal pane `pane` printed lately, oldest first, as Wings' `read_pane` tool reads it. The host has
    /// checked the plugin may and that the pane is listed. Takes a while: called on a thread of its own.
    fn pane_output(&self, _pane: &str) -> Result<Vec<u8>, String> {
        Err("Reading a pane isn't available in this host".into())
    }
    /// Opens `url`, a link from `plugin`, in Wings' Browser or the system browser, as you chose. The host has checked the
    /// plugin may.
    fn open_url(&self, plugin: &str, url: &str) -> Result<(), String>;
    /// Opens `file` in the editor chosen in Settings, at `line` where the editor can. The host has checked the file is in
    /// one of your projects and that you just clicked.
    fn open_file(&self, _file: &std::path::Path, _line: Option<u32>) -> Result<(), String> {
        Err("Opening a file isn't available in this host".into())
    }
    /// Shows `file` in the window beside the tab on screen, at `line`. The host has checked the file is in one of your
    /// projects and that you just clicked.
    fn show_file(&self, _file: &std::path::Path, _line: Option<u32>) -> Result<(), String> {
        Err("Showing a file isn't available in this host".into())
    }
    /// The installed editors and the id of the one chosen in Settings (else the first one found), for `editors`.
    fn editors(&self) -> Result<(Vec<wings_editors::EditorView>, Option<String>), String> {
        Err("Opening an editor isn't available in this host".into())
    }
    /// Opens `folder` in the editor with id `editor`, else the one chosen in Settings. The host has checked the folder is in
    /// one of your projects and that you just clicked.
    fn open_in_editor(&self, _folder: &std::path::Path, _editor: Option<&str>) -> Result<(), String> {
        Err("Opening an editor isn't available in this host".into())
    }
    /// Opens `file` in its default app (`reveal` false) or shows it selected in the file manager (`reveal` true). The host
    /// has checked the plugin may, that it is a plain file and, for opening, that you just clicked.
    fn open_local_file(&self, _file: &std::path::Path, _reveal: bool) -> Result<(), String> {
        Err("Opening a file isn't available in this host".into())
    }
    /// Shows `file` in the window itself, with `view` read from it. Ok when it is on screen; an Err sends the call on to the
    /// file's default app.
    fn show_local_file(&self, _file: &std::path::Path, _view: LocalFileView) -> Result<(), String> {
        Err("Showing a file isn't available in this host".into())
    }
    /// Opens the web page `file` in Wings' own Browser, or in its default app when links open there or Wings doesn't serve
    /// the file. An Err sends the call on to the file's default app.
    fn open_web_file(&self, _file: &std::path::Path) -> Result<(), String> {
        Err("Opening a web page isn't available in this host".into())
    }
    /// Opens what the plugins' links make of `text`, as a click on that text in a page would. The host has checked that you
    /// just clicked.
    fn open_link(&self, _text: &str) -> Result<(), String> {
        Err("Opening a link isn't available in this host".into())
    }
    /// Shows a notification and keeps it in the inbox.
    fn notify(&self, notification: Notification) -> Result<(), String>;
    /// Puts `text` on the clipboard, for a page's `copyText`.
    fn copy_text(&self, _text: String) -> Result<(), String> {
        Err("The clipboard isn't available in this host".into())
    }
    /// Asks for files, one or `multiple`, in the system's file picker, for a page's `pickFiles`, and answers `reply` once
    /// it closes with the pictures among them, as `picked_images` reads them.
    fn pick_files(&self, _multiple: bool, reply: crate::page::runtime::Reply) {
        reply.err("The file picker isn't available in this host".into());
    }
    /// Does `job` for the plugin's web views on the window's thread, and hands `done` its answer as JSON.
    fn web(&self, _job: crate::web::Job, done: Box<dyn FnOnce(Result<String, String>) + Send>) {
        done(Err("Web pages aren't available in this host".into()));
    }
    /// Removes the cookies and storage of `site`, and of no other site, from the plugin's web views in both engines, on
    /// the window's thread, and hands `done` its answer as JSON.
    fn clear_site(&self, _profile: crate::web::Profile, _site: crate::web::engine::site::Site, done: Box<dyn FnOnce(Result<String, String>) + Send>) {
        done(Err("Web pages aren't available in this host".into()));
    }
    /// The plugin set, or with `None` took away, its section `section` under the project in folder `project`. The host
    /// has checked the plugin declares the section and the project is listed.
    fn set_project_section(
        &self,
        _plugin: &str,
        _project: &str,
        _section: &str,
        _rows: Option<Vec<super::SectionRow>>,
    ) -> Result<(), String> {
        Err("Project sections aren't available in this host".into())
    }
    /// The plugin said which past sessions belong under another (`setSessionParents`), in place of what it said before.
    fn set_session_parents(&self, _plugin: &str, _parents: Vec<super::SessionParent>) {}
    /// The plugin said which of its section's sorts its rows are in, for every project. The host has checked the plugin
    /// declares the sort.
    fn set_section_sort(&self, _plugin: &str, _section: &str, _sort: &str) {}
    /// Wings' own chat asked for the Edit project dialog of the home `home` (its id, the folder). The host has checked it is the chat.
    fn edit_project(&self, _home: &str) {}
    /// The plugin set, or with `None` took away, the badge of a pane.
    fn set_badge(&self, plugin: &str, pane: &str, badge: Option<Badge>);
    /// The plugin set, or with `None` took away, the status under a pane's terminal.
    fn set_pane_status(&self, plugin: &str, pane: &str, status: Option<PaneStatus>);
    /// The plugin set, or with `None` took away, the label by the title bar button of its sidebar or view `page`, which
    /// the host has checked it has.
    fn set_sidebar_label(&self, _plugin: &str, _page: &str, _label: Option<SidebarLabel>) {}
    /// The plugin set, or with `None` took away, what its icon in the sidebar's plugin line shows: for `project` (a folder
    /// the host has checked is one of Wings' projects), or for every project with none.
    fn set_dock_status(&self, _plugin: &str, _project: Option<&str>, _status: Option<DockStatus>) {}
    /// The plugin narrowed its link `link` to `words`, or with `None` let its pattern alone say again. The host has checked
    /// the plugin declares the link, and the words.
    fn set_link_words(&self, _plugin: &str, _link: &str, _words: Option<std::collections::HashSet<String>>) {}
    /// The socket of the terminal server that runs the programs a tab's page, or an integration plugin's main, asks to
    /// keep through a restart of Wings (`spawn`'s `survive`), while one runs. `None` runs them in the app.
    fn job_server(&self) -> Option<PathBuf> {
        None
    }
    /// The terminal server at `gone` couldn't start a program a tab's page or a main asked to keep (`error`): the app says so in the
    /// terminal server's log and, when that server no longer answers, starts another, as it does for a pane. The
    /// server to try once more, `None` to run the program in the app.
    fn replace_job_server(&self, _gone: &std::path::Path, _error: &str) -> Option<PathBuf> {
        None
    }
    /// The programs of `plugin` the terminal server kept running from Wings' run before this one, once: the plugin's
    /// host takes them over as it starts.
    fn left_jobs(&self, _plugin: &str) -> Vec<LeftJob> {
        Vec::new()
    }
}

/// A program a plugin's tab page or main ran in the terminal server, which Wings' run before this one left running.
#[derive(Clone, Debug)]
pub struct LeftJob {
    pub socket: PathBuf,
    pub info: wings_ptyd::proto::JobInfo,
}

/// A plugin that is on and approved, and the app it runs in: what every call of its frames is checked against.
#[derive(Clone)]
pub struct Access {
    pub plugin: Plugin,
    /// One of Wings' own plugins, which may make the calls the desktop lets those make anywhere.
    pub builtin: bool,
    pub env: std::sync::Arc<dyn Env>,
}

impl Access {
    /// Whether the plugin declares `sessionProviders`: it provides sessions to the chat, one of Wings' own or from outside.
    pub fn provides_sessions(&self) -> bool {
        wings_plugins::permissions::session_provider_ids(&self.plugin).next().is_some()
    }

    /// Whether the plugin is a built-in integration plugin: one of Wings' own that runs a coding agent's CLI for the chat
    /// (it provides sessions). Its main writes to the programs it starts without a click, keeps them running
    /// through a restart of Wings. Any other plugin, an outside provider included, keeps the limits
    /// every plugin has.
    pub fn integration(&self) -> bool {
        self.builtin && self.provides_sessions()
    }

    /// Whether the disk may be asked about a path the plugin names. On Windows not one on another computer, which would get
    /// the user's sign-in, unless it is in a project you have open (`wings_plugins::paths::may_open`).
    pub(super) fn may_look_at(&self, path: &str) -> bool {
        let projects = self.env.projects();
        wings_plugins::paths::may_open(path, projects.iter().filter_map(|project| project.to_str()))
    }

    /// The folder for `CLAUDE_CONFIG_DIR` in a program the plugin runs in `cwd` with `account`, `None` to leave it as it
    /// is: with no `account` asked, or for the default account. Picking an account by name needs `claudeAccounts`.
    pub(super) fn claude_config_dir(
        &self,
        account: Option<&super::account::AccountRequest>,
        cwd: &std::path::Path,
    ) -> Result<Option<PathBuf>, String> {
        let Some(request) = account else { return Ok(None) };
        if request.picks() && !wings_plugins::permissions::may_use_claude_accounts(&self.plugin) {
            return Err(format!("{} may not use Claude Code accounts", self.plugin.manifest.id));
        }
        super::account::config_dir(request, &self.env.claude_dirs(), || {
            let projects = self.env.projects();
            self.env.claude_config_dir(super::account::holder(&projects, cwd)?)
        })
    }
}

/// A pane as `wings.onPanes` lists it: the desktop's `WingsPane`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PaneEntry {
    pub pane_id: String,
    /// Where the pane's program is now, which follows `cd`.
    pub cwd: String,
    /// What runs in the pane, like `zsh` or `claude`.
    pub command: String,
    pub project: String,
    /// The folder of that project, which is its id.
    pub project_id: String,
    /// Set while an agent runs in the pane and has a session id.
    pub session: Option<SessionEntry>,
    /// The focused pane of the tab on screen: at most one pane has it.
    pub focused: bool,
}

/// An agent that runs in a tab's page, like a chat's, as `wings.onAgents` lists it. The terminals' agents are in
/// `onPanes`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentEntry {
    /// The tab's id as `send_to_agent` and `list_sessions` name it, like `tab-4`.
    pub tab: String,
    /// The project it runs in, by name, and its folder, which is its id.
    pub project: String,
    pub project_id: String,
    pub name: String,
    /// `working`, `blocked`, `done` or `idle`.
    pub state: String,
    /// What it does now, or what it waits for.
    pub summary: Option<String>,
    /// It shows a prompt that a message could answer.
    pub asking: bool,
    /// The name of its provider mark, like `claude` or `antigravity`.
    pub mark: String,
    pub session_id: Option<String>,
    /// When it came to `state` (ms since 1970), which the page counts up from, once Wings knows.
    pub since: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionEntry {
    pub session_id: String,
    /// `claude`, `opencode`, ...
    pub kind: String,
    pub name: Option<String>,
    /// `working`, `blocked`, `done` or `idle`.
    pub state: String,
    /// When the agent process started, in ms since 1970.
    pub started_at: u64,
    /// The wrapper it was started through, like `claude-rtk`, to start it again the same way.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub launcher: Option<String>,
    /// When it came to `state` (ms since 1970), once Wings knows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub since: Option<u64>,
}

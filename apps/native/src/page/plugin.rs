//! One plugin running natively: its main script and any number of its pages, talking through `wings.broadcast` and
//! keeping what they save in `wings.storage`. Each runs on a thread of its own.
//!
//! This does what the desktop's plugin host does for its frames (`apps/desktop/src/lib/plugins.ts`, the `broadcast` and
//! `storage*` cases, and `plugin_storage_*` in `src-tauri/src/lib.rs`):
//!
//! - **Broadcast.** The message is JSON (`JSON.stringify(message ?? null)`) of at most 1,000,000 characters, counted in
//!   JS string units; a longer one rejects the sender's promise with "A broadcast is limited to 1 MB" and goes to no
//!   one, and the SDK doesn't split it into parts. It goes to every *other* open frame of the same
//!   plugin, never to the sender and never to another plugin's frames, in the order the frames were opened, and each
//!   frame gets its own parsed copy. A frame still starting up gets it once its bundle has run, which is when its
//!   listeners exist. The sender doesn't wait for the listeners. A frame that is too far behind, or has stopped,
//!   misses it, and nothing else is held up.
//! - **Storage.** One folder of keys per plugin and install scope, kept by `wings-plugin-storage` (the desktop's own
//!   crate, so the files are the same): keys of 1 to 128 letters, digits and `- _ . : /`, JSON values of at most 1 MB
//!   and 500 MB together, all frames of the plugin sharing them. Only what `JSON.stringify` keeps is stored, so a value
//!   with nothing to stringify is refused (`delete` removes a key).
//!
//! - **The rest of `wings`.** A host built with `with_access` has the plugin's manifest and the app it runs in (`Env`),
//!   and answers the calls `calls` lists: `exec`, `openUrl`, `ports`, `notify`, `transcript`, `statusline`, `setBadge`
//!   and `setPaneStatus`, each under the permission `wings-plugins` says the manifest grants. The app tells it the panes
//!   (`publish_panes`), which every frame hears with `onPanes`, and the transcript entries Claude writes
//!   (`publish_transcript`); a click on a badge's button is `send_action`, which the main frame's `onAction` listeners
//!   answer. Projects, focus and permission-gated git events follow the workspace. Disk searches and opening panes or
//!   views use the desktop's contracts too. A plugin's main answers the tools another of Wings' own plugins calls (`onTool`;
//!   `callTool` hands the call over with `run_tool`). A host without access refuses calls.

use super::runtime::{
    Delivery, Event, Inbox, Link, Message, PageRuntime, Reply, Role, Store,
};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, Condvar, Mutex, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use wings_plugin_storage::Storage;
use wings_plugins::permissions::{NotifyLog, may_read_agent_activity};

mod account;
mod calls;
mod diff;
mod disk;
mod env;
mod follow;
mod pages;
#[cfg(feature = "ui")]
mod pick;
mod process;
mod state;
#[cfg(feature = "ui")]
pub use pick::{MAX_IMAGE_BYTES, fit_image, picked_images};
#[cfg(all(test, feature = "ui"))]
pub use pick::noisy_png;
pub use process::Handover;
pub use state::{FrameState, StatePlace, TabAgent};


#[cfg(test)]
mod focus_tests;
pub mod ui;

pub use calls::{SectionIcon, SectionMark, SectionRow, SectionStatus, SessionParent};
pub(crate) use calls::{MAX_SHOWN_BYTES, SHOW_IN_FILE_MANAGER, is_web_page, refused_to_run, runs_when_opened};
pub use env::{
    Access, AgentEntry, ClaudeCaller, Env, LeftJob, LocalFileView, Notification, NotifyButton, OpenPane, OpenView, PaneEntry,
    PanePort, Project, ProjectHome, Running, SessionEntry, ToolCall,
};

/// The most JSON a broadcast may hold, in JS string units (the desktop's host allowed 64,000; a page-to-page message has the same 1,000,000 as `MAX_PAGE_MESSAGE_CHARS`).
pub const MAX_BROADCAST_CHARS: usize = 1_000_000;

fn effective_focus(windows: &HashMap<u64, bool>, role: Role, window: u64) -> bool {
    if role == Role::Main {
        windows.values().any(|active| *active)
    } else {
        windows.get(&window).copied().unwrap_or(false)
    }
}

pub struct PluginWindow {
    pub id: u64,
    shared: Arc<Shared>,
}

impl PluginWindow {
    pub fn set_active(&self, active: bool) {
        self.shared.window_focus(self.id, Some(active));
    }

    /// Whether it was registered with `host`.
    pub fn is_of(&self, host: &PluginHost) -> bool {
        Arc::ptr_eq(&self.shared, &host.shared)
    }
}

impl Drop for PluginWindow {
    fn drop(&mut self) {
        self.shared.window_focus(self.id, None);
    }
}

/// Which plugin this is and where it keeps what it saves. The storage root and scope come from the app, as the Issues
/// tab's do, never from the plugin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginConfig {
    /// The plugin's id, as in its manifest: ASCII letters, digits and `-`.
    pub id: String,
    /// The folder the app keeps every plugin's storage in.
    pub root: PathBuf,
    /// The install scope, which a plugin that is removed and added again doesn't share: ASCII letters, digits and `-`.
    pub scope: String,
}

fn json(value: &impl serde::Serialize) -> Result<String, String> {
    serde_json::to_string(value).map_err(|error| error.to_string())
}

/// An open frame, as the plugin's other frames and the host reach it.
struct Open {
    id: u64,
    role: Role,
    inbox: Inbox,
    visible: Arc<AtomicBool>,
    window: u64,
}

/// The pane list the app last published, and its JSON, which is what each frame is sent.
#[derive(Default)]
struct Panes {
    list: Vec<PaneEntry>,
    json: Option<String>,
}

/// The tab agents the app last published, and their JSON.
#[derive(Default)]
struct Agents {
    list: Vec<AgentEntry>,
    json: Option<String>,
}

/// What a badge button's click comes to: the plugin settled it, or the error one of its listeners threw.
type Done = Box<dyn FnOnce(Result<(), String>) + Send>;

/// Badge buttons clicked and not yet answered by the plugin's main, by the token the frame answers with.
#[derive(Default)]
struct Actions {
    last: u32,
    waiting: HashMap<u32, Done>,
    /// The pane of each badge button clicked and not yet answered: the only panes the plugin may close.
    panes: HashMap<u32, String>,
}

/// Tool calls from other plugins that this plugin's main hasn't answered, by the token it answers with.
#[derive(Default)]
struct Tools {
    last: u32,
    waiting: HashMap<u32, Reply>,
    /// The pane or tab each waiting call from Claude Code came from, which an `openView` `for` may name while the plugin
    /// answers it (`Shared::answering`).
    callers: HashMap<u32, String>,
}

/// Calls from session consumers that this plugin's main, as a provider, hasn't answered, by the token it answers with.
/// Each holds a sender whose dropping, when the call settles, ends the thread that waits out its timeout.
#[derive(Default)]
struct ProviderCalls {
    last: u32,
    waiting: HashMap<u32, (Reply, std::sync::mpsc::Sender<()>)>,
}

/// What all of a plugin's frames share.
struct Shared {
    config: PluginConfig,
    storage: Storage,
    /// The plugin's manifest and the app, which the calls of `calls` are checked against and answered by.
    access: Option<Access>,
    next_frame: AtomicU64,
    /// The open frames in the order they opened.
    frames: Mutex<Vec<Open>>,
    panes: Mutex<Panes>,
    /// The tab agents the app last published and their JSON, which is what each frame is sent (`onAgents`).
    agents: Mutex<Agents>,
    actions: Mutex<Actions>,
    tools: Mutex<Tools>,
    provider_calls: Mutex<ProviderCalls>,
    notified: Mutex<NotifyLog>,
    projects: Mutex<Vec<Project>>,
    /// The JSON of the project on screen (or `null`) that the frames were last told, once the app has said.
    current: Mutex<Option<String>>,
    focused: Mutex<HashMap<u64, bool>>,
    next_window: AtomicU64,
    diffs: Mutex<HashMap<String, (u64, Option<u32>)>>,
    next_diff: AtomicU64,
    scans: Mutex<HashMap<String, Arc<std::sync::atomic::AtomicBool>>>,
    /// The programs the frames keep running, by token (see `process`).
    processes: Mutex<HashMap<String, Arc<process::Running>>>,
    /// The programs the plugin's run before this one left running, until a frame takes them over.
    orphans: Mutex<Vec<process::Orphan>>,
    next_orphan: AtomicU64,
    /// The names the pages took, and the writes handed between them (see `pages`).
    pages: Mutex<pages::Pages>,
    /// The pages that follow a session, and the session frames waiting for each (see `follow`).
    follows: follow::Follows,
    /// The threads the frames' calls run on (`off_thread`), and the calls waiting for one.
    workers: Arc<Mutex<calls::Workers>>,
}

impl Shared {
    fn window_focus(&self, id: u64, active: Option<bool>) {
        let mut windows = self.focused.lock().unwrap();
        if windows.get(&id).copied() == active {
            return;
        }
        let previous_main = windows.values().any(|active| *active);
        match active {
            Some(active) => {
                windows.insert(id, active);
            }
            None => {
                windows.remove(&id);
            }
        }
        let main = windows.values().any(|active| *active);
        for frame in self.frames.lock().unwrap().iter() {
            if (frame.role == Role::Main && previous_main != main)
                || (frame.role == Role::Page && frame.window == id)
            {
                frame.inbox.send(Message::Focus, 0, serde_json::json!({ "focused": effective_focus(&windows, frame.role, frame.window) && frame.visible.load(Ordering::Relaxed) }).to_string());
            }
        }
    }
    fn broadcast(&self, from: u64, json: String) -> Result<(), String> {
        if json.encode_utf16().count() > MAX_BROADCAST_CHARS {
            return Err("A broadcast is limited to 1 MB".into());
        }
        // A frame that has stopped is dropped from the list as it's found. Delivering never waits for a frame.
        self.frames.lock().unwrap().retain(|frame| {
            frame.id == from || frame.inbox.deliver(json.clone()) != Delivery::Stopped
        });
        Ok(())
    }

    /// Tells every open frame `message`. A frame that is behind misses it, and one that has stopped is let go of.
    fn tell_all(&self, message: Message, text: &str) {
        self.frames
            .lock()
            .unwrap()
            .retain(|frame| frame.inbox.send(message, 0, text.to_owned()) != Delivery::Stopped);
    }

    /// The plugin's main answered a badge button, or failed to: ends the wait for `token`.
    fn settle_action(&self, token: u32, error: Option<String>) {
        for (_, pending) in self.diffs.lock().unwrap().values_mut() {
            if *pending == Some(token) {
                *pending = None;
            }
        }
        let done = {
            let mut actions = self.actions.lock().unwrap();
            actions.panes.remove(&token);
            actions.waiting.remove(&token)
        };
        if let Some(done) = done {
            done(error.map_or(Ok(()), Err));
        }
    }

    /// The plugin's main answered a tool call: the caller's promise resolves with `{ text, isError, images }`, with the
    /// web view snapshot at `image` as an image Claude sees, when it is one of the plugin's (`web::snapshot::attach`).
    fn settle_tool(&self, token: u32, text: &str, is_error: bool, image: Option<&str>) {
        let waiting = {
            let mut tools = self.tools.lock().unwrap();
            tools.callers.remove(&token);
            tools.waiting.remove(&token)
        };
        if let Some(reply) = waiting {
            let config = &self.config;
            let web = crate::web::Profile::of(&config.id, &config.scope, &config.root).dir;
            let answer = match image.map(|path| crate::web::snapshot::attach(&web, path)).transpose() {
                Ok(None) => serde_json::json!({ "text": text, "isError": is_error }),
                Ok(Some(image)) => serde_json::json!({ "text": text, "isError": is_error, "images": [image] }),
                Err(why) => serde_json::json!({ "text": format!("{text}\n{why}"), "isError": true }),
            };
            reply.ok(answer.to_string());
        }
    }

    /// The plugin's main answered a session provider call, or its timeout passed: the consumer's promise settles with
    /// `result`, once.
    fn settle_provider_call(&self, token: u32, result: Result<String, String>) {
        let waiting = self.provider_calls.lock().unwrap().waiting.remove(&token);
        if let Some((reply, _alive)) = waiting {
            reply.done(result);
        }
    }

    /// Answers every session provider call still waiting as failed.
    fn fail_provider_calls(&self, why: &str) {
        let waiting = std::mem::take(&mut self.provider_calls.lock().unwrap().waiting);
        for (reply, _alive) in waiting.into_values() {
            reply.err(why.to_owned());
        }
    }

    /// Whether the plugin is answering a tool call from `caller` (a pane or tab as Wings' MCP tools name it) now.
    fn answering(&self, caller: &str) -> bool {
        self.tools.lock().unwrap().callers.values().any(|waiting| waiting == caller)
    }

    /// Answers every tool call still waiting as failed, as the desktop does for a plugin that is turned off.
    fn fail_tools(&self, why: &str) {
        let waiting = {
            let mut tools = self.tools.lock().unwrap();
            tools.callers.clear();
            std::mem::take(&mut tools.waiting)
        };
        for reply in waiting.into_values() {
            reply.ok(serde_json::json!({ "text": why, "isError": true }).to_string());
        }
    }

    /// Fails every button click still waiting for an answer, and the panes they let the plugin close with them.
    fn fail_actions(&self, why: &str) {
        let waiting = {
            let mut actions = self.actions.lock().unwrap();
            actions.panes.clear();
            std::mem::take(&mut actions.waiting)
        };
        for done in waiting.into_values() {
            done(Err(why.to_owned()));
        }
    }

    fn store(&self, call: Store) -> Result<String, String> {
        let PluginConfig { id, scope, .. } = &self.config;
        let storage = &self.storage;
        match call {
            Store::Get(key) => json(&storage.get(id, scope, &key)?),
            Store::Set(key, text) => {
                // Before it is parsed: `[0,0,...]` takes some sixteen times its length as a value.
                if text.len() > wings_plugin_storage::MAX_VALUE_BYTES {
                    return Err(format!("A stored value is limited to 1 MB, and this one is {} KB.", text.len().div_ceil(1024)));
                }
                let value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
                storage.set(id, scope, &key, value)?;
                json(&())
            }
            Store::Delete(key) => {
                storage.delete(id, scope, &key)?;
                json(&())
            }
            Store::Keys => json(&storage.keys(id, scope)?),
            Store::Entries(prefix) => json(&storage.entries(id, scope, &prefix)?),
        }
    }
}

/// What one frame of the plugin is given to reach the others.
struct FrameLink {
    id: u64,
    shared: Arc<Shared>,
    visible: Arc<AtomicBool>,
    role: Role,
    window: u64,
    /// The focus the frame was first told, set once it's registered. Its bundle reads this, not the live value,
    /// so `wings.focused` agrees with the first focus message it hears.
    ready: Arc<(Mutex<Option<bool>>, Condvar)>,
    /// What the page was opened with, as JSON, for `wings.viewArgs`.
    args: Option<String>,
    state: Option<FrameState>,
    /// When the app last handed the page a click, key or other event of yours.
    acted: Mutex<Option<Instant>>,
    /// The calls the frame was refused and why, each kept in the plugins' log once: a plugin that drops a call's error
    /// left nothing to read when it broke (Claude chat's 110 KB pane, refused on its way to the sidebar).
    refused: Arc<Mutex<std::collections::HashSet<(String, String)>>>,
}

/// The most refusals one frame has kept in the plugins' log. A refusal often names what was asked (`no pane 7`), so a
/// frame asking in a loop grew the set of those it had logged without bound.
const REFUSALS_LOGGED: usize = 256;

/// How long after your click or key a page may still put text on the clipboard: a browser's transient user activation,
/// which is what lets a desktop page's `navigator.clipboard.writeText` work.
const USER_ACTION: Duration = Duration::from_secs(5);

impl Link for FrameLink {
    /// A provider's main keeps the sessions it streams, so any plugin that declares `sessionProviders`, one from outside
    /// too, gets the bigger heap. Only the heap: writing without a click and surviving programs stay with built-in
    /// integration plugins.
    fn big_heap(&self) -> bool {
        self.role == Role::Main && self.shared.access.as_ref().is_some_and(Access::provides_sessions)
    }

    fn user_event(&self) {
        *self.acted.lock().unwrap() = Some(Instant::now());
    }

    /// The same click `call` lets one call that needs it use (`copyText`, `webExtensions`...): a page's, as no click
    /// reaches main.
    fn take_user_event(&self) -> bool {
        self.role == Role::Page && self.acted.lock().unwrap().take().is_some_and(|at| at.elapsed() < USER_ACTION)
    }

    fn focused(&self) -> bool {
        let (ready, wake) = &*self.ready;
        let mut started = ready.lock().unwrap();
        loop {
            if let Some(focused) = *started {
                return focused;
            }
            started = wake.wait(started).unwrap();
        }
    }

    /// `ready` is set once `open_frame` has put the frame on `frames`, which is what a broadcast reaches.
    fn wait_to_join(&self) {
        self.focused();
    }

    fn set_visible(&self, visible: bool) {
        if self.visible.load(Ordering::Relaxed) == visible {
            return;
        }
        let focused = self.shared.focused.lock().unwrap();
        let frames = self.shared.frames.lock().unwrap();
        if self.visible.swap(visible, Ordering::Relaxed) == visible {
            return;
        }
        if let Some(frame) = frames.iter().find(|frame| frame.id == self.id) {
            frame.inbox.send(
                Message::Focus,
                0,
                serde_json::json!({ "focused": effective_focus(&focused, self.role, self.window) && visible }).to_string(),
            );
        }
    }
    fn broadcast(&self, json: String) -> Result<(), String> {
        self.shared.broadcast(self.id, json)
    }

    fn view_args(&self) -> Option<String> {
        self.args.clone()
    }

    fn storage(&self, call: Store) -> Result<String, String> {
        self.shared.store(call)
    }

    fn call(&self, method: &str, mut params: serde_json::Value, reply: Reply) {
        let reply = match &self.shared.access {
            Some(access) => {
                let (plugin, frame, call, refused) = (
                    access.plugin.manifest.id.clone(),
                    if self.role == Role::Main { "main" } else { "page" },
                    method.to_owned(),
                    self.refused.clone(),
                );
                reply.noting(Arc::new(move |message: &str| {
                    let mut refused = refused.lock().unwrap();
                    if refused.len() < REFUSALS_LOGGED && refused.insert((call.clone(), message.to_owned())) {
                        super::log::line(&plugin, frame, &format!("{call} refused: {message}"));
                    }
                }))
            }
            None => reply,
        };
        if matches!(
            method,
            "tabState" | "setTabState" | "blockState" | "setBlockState"
        ) {
            let place = if method.contains("Tab") || method == "tabState" {
                StatePlace::Tab
            } else {
                StatePlace::Block
            };
            if !method.starts_with("set") {
                return reply.ok(self
                    .state
                    .as_ref()
                    .map_or(serde_json::Value::Null, |state| state.read(place))
                    .to_string());
            }
            let Some(state) = self.state.clone() else {
                return reply
                    .err("State can only be saved by a page shown as a tab or block".into());
            };
            let Some(value) = params.get("state").cloned() else {
                return reply.err("State must be a JSON value".into());
            };
            return self.shared.off_thread(reply, move |_| state.write(place, value).map(|()| "null".into()));
        }
        // A tab's page that runs an agent, like Claude chat, lists it with the terminals' agents in the sidebar.
        if method == "setAgent" {
            if let Some(access) = &self.shared.access
                && let Err(error) = calls::needs(&access.plugin, "agents")
            {
                return reply.err(error);
            }
            let Some(state) = self.state.clone() else {
                return reply.err("Only a page shown as a tab can show as an agent".into());
            };
            let agent = match params.get("agent") {
                None | Some(serde_json::Value::Null) => None,
                Some(agent) => match tab_agent(agent) {
                    Ok(agent) => Some(agent),
                    Err(error) => return reply.err(error),
                },
            };
            return reply.done(state.set_agent(agent).map(|()| "null".into()));
        }
        // A tab's page closes its own tab, and only that one: `closeView` closes every tab of the view. A page in a window
        // of its own closes its window.
        if method == "closeTab" {
            let Some(state) = self.state.clone() else {
                return reply.err("Only a page shown as a tab or in a window of its own can close it".into());
            };
            return reply.done(state.close().map(|()| "null".into()));
        }
        // A tab's page moves its own tab, and the tabs it opened, into the project that holds a folder: a chat whose agent
        // went into a worktree belongs with that worktree's tabs.
        if method == "moveTab" {
            let Some(state) = self.state.clone() else {
                return reply.err("Only a page shown as a tab can move its tab".into());
            };
            let Some(folder) = params
                .get("folder")
                .and_then(serde_json::Value::as_str)
                .filter(|folder| folder.len() <= 4096 && std::path::Path::new(folder).is_absolute())
            else {
                return reply.err("moveTab takes the absolute path of a folder".into());
            };
            return state.move_to(folder.into(), reply);
        }
        // A page in a window of its own sizes its window, as a person would drag its edge; Wings keeps it on the screen.
        if method == "resizeWindow" {
            let size = |key: &str| params.get(key).and_then(serde_json::Value::as_f64).filter(|points| points.is_finite());
            let (Some(width), Some(height)) = (size("width"), size("height")) else {
                return reply.err("resizeWindow takes a width and a height in points".into());
            };
            let Some(state) = self.state.clone() else {
                return reply.err("Only a page in a window of its own can size its window".into());
            };
            return state.resize(width, height, reply);
        }
        // A tab's page names its own tab, as a terminal's tab shows what runs in it; a sidebar's page names its header.
        if method == "setTabTitle" {
            let Some(state) = self.state.clone() else {
                return reply.err("Only a page shown as a tab or in a sidebar can name its tab".into());
            };
            let title = match tab_title(params.get("title")) {
                Ok(title) => title,
                Err(error) => return reply.err(error),
            };
            return reply.done(state.set_title(title).map(|()| "null".into()));
        }
        if let Some(done) = pages::call(self, method, &params) {
            return reply.done(done);
        }
        if method == "openView" {
            return match pages::after(self, &params) {
                Ok(after) => self.shared.open_view_call(params, after, self.state.as_ref().and_then(|state| state.project()), reply),
                Err(error) => reply.err(error),
            };
        }
        // Each click or key lets the page try once to copy, to write to a program it runs, to open the file picker, or to
        // open a file in your editor: what reaches an agent, like the answer to its permission prompt, is what you just
        // asked for in the page, never the plugin alone, and a picker never opens by itself. A write another page handed
        // on with your click there counts as one here (`pages`), and goes before a click of this page's own.
        // Arming a message for later (`processArm`) needs a click too; taking it back, arming what is armed already, or
        // arming the one message of a chat you let continue by itself (`autoContinue`), doesn't.
        // A built-in integration plugin's main drives the agent CLI it started for the chat, which sends it what you typed
        // there, so it needs no click of its own. Any other main, and any other plugin's, is still refused below.
        let integration_main = self.role == Role::Main && self.shared.access.as_ref().is_some_and(Access::integration);
        let unprompted = match method {
            "processWrite" => integration_main || self.unprompted_write(&params),
            "processArm" => params["text"].is_null() || self.armed_already(&params) || self.shared.may_continue(&params),
            _ => false,
        };
        let web_click = calls::web_needs_click(method, &params) || calls::continue_needs_click(method, &params);
        if (web_click || matches!(method, "copyText" | "processWrite" | "processArm" | "pickFiles" | "openFile" | "showFile" | "openInEditor" | "openLocalFile" | "revealFile" | "writeTextFile" | "openLink" | "showProjectTab" | "undockProjectTab" | "closeProjectTab" | "placeTab" | "openPalette" | "setClaudeMcpBlocked")) && !unprompted {
            let handed = method == "processWrite" && self.role == Role::Page && self.shared.take_grant(self.id);
            let acted = handed
                || self
                    .acted
                    .lock()
                    .unwrap()
                    .take()
                    .is_some_and(|at| at.elapsed() < USER_ACTION);
            if self.role != Role::Page || !acted {
                let what = match method {
                    "copyText" => "copy",
                    "pickFiles" => "open the file picker",
                    "openFile" | "showFile" | "openLocalFile" => "open a file",
                    "openInEditor" => "open an editor",
                    "revealFile" => "show a file",
                    "writeTextFile" => "save a file",
                    "openLink" => "open a link",
                    "showProjectTab" => "switch tabs",
                    "undockProjectTab" => "undock a tab",
                    "closeProjectTab" => "close a tab",
                    "placeTab" => "move a tab",
                    "openPalette" => "open the palette",
                    "setClaudeMcpBlocked" => "change the blocked MCP servers",
                    "browserCookies" => "import cookies",
                    "webData" => "clear site data",
                    "webEngine" if params["action"].as_str() == Some("use") => "change the browser engine",
                    "webEngine" => "download or remove Chromium",
                    "webFolders" => "add a folder for agents' files",
                    "webSites" => "let agents use a site",
                    "autoContinue" => "let a chat continue by itself",
                    "webExtensions" if params["action"].as_str() == Some("remove") => "remove an extension",
                    "webExtensions" => "add an extension",
                    _ => "write to a program",
                };
                return reply.err(format!("A page can {what} only right after you click or type in it"));
            }
        }
        // A badge button's click goes to main, so only main answers it by closing the pane.
        if method == "closePane" && self.role != Role::Main {
            return reply.err("Only a plugin's main closes a pane, as it answers your click on the pane's badge".into());
        }
        if matches!(method, "openDiff" | "updateDiff") {
            return self.shared.diff_call(self.id, method, params, reply);
        }
        // A scan or a program is named by a token of the frame's, which only that frame can reach.
        let owner = match method {
            "diskFind" | "diskUsage" | "diskUsageCancel" => Some("A scan"),
            "spawn" | "processWrite" | "processArm" | "processStop" | "processNote" | "adopt" => Some("A program"),
            _ => None,
        };
        if let Some(owner) = owner {
            let Some(token) = params
                .get("token")
                .and_then(serde_json::Value::as_str)
                .filter(|s| (1..=64).contains(&s.encode_utf16().count()))
            else {
                return reply.err(format!("{owner} needs a token of 1 to 64 characters"));
            };
            let token = format!("{}:{token}", self.id);
            params["token"] = token.into();
        }
        if process::CALLS.contains(&method) {
            return self.shared.process_call(self.place(), method, params, reply);
        }
        if matches!(method, "openPane" | "openHistory" | "showTab" | "placeTab" | "showProjectTab" | "undockProjectTab" | "closeProjectTab" | "openPalette") {
            let tab = self.state.as_ref().filter(|state| state.is_tab()).map(|_| self.id);
            return self.shared.tab_call(method, params, tab, reply);
        }
        // A click on the notification comes back to this page's tab: only the frame knows which tab that is, so a page's own
        // `tabFrame` is dropped and the frame's put in its place.
        if method == "notify" {
            let tab = self.state.as_ref().filter(|state| state.is_tab()).map(|_| self.id);
            match (params.get("tab") == Some(&serde_json::Value::Bool(true)), tab) {
                (true, Some(frame)) => params["tabFrame"] = frame.into(),
                _ => {
                    if let Some(params) = params.as_object_mut() {
                        params.remove("tabFrame");
                    }
                }
            }
        }
        if method == "project"
            && let Some(project) = self.state.as_ref().and_then(|state| state.project())
        {
            return self.shared.project_of(project, reply);
        }
        if matches!(method, "followSession" | "unfollowSession") {
            return reply.done(follow::call(self, method, &params));
        }
        self.shared.call(method, params, reply)
    }
}

impl FrameLink {
    /// Whether a write may go to the frame's program without a click (`Shared::unprompted`).
    fn unprompted_write(&self, params: &serde_json::Value) -> bool {
        let (Some(token), Some(text)) = (params["token"].as_str(), params["text"].as_str()) else {
            return false;
        };
        self.shared.unprompted(&format!("{}:{token}", self.id), text)
    }

    fn armed_already(&self, params: &serde_json::Value) -> bool {
        params["token"].as_str().is_some_and(|token| self.shared.armed_already(&format!("{}:{token}", self.id), params))
    }

    /// Where the frame runs, which the programs it starts stay with through an update or restart of the plugin: main,
    /// or the tab or block that holds its state. A page without state has none, and its programs stop with it.
    fn place(&self) -> Option<process::Place> {
        match (self.role, &self.state) {
            (Role::Main, _) => Some(process::Place::Main),
            (Role::Page, Some(state)) if state.in_sidebar() => None,
            (Role::Page, Some(state)) => Some(process::Place::Page(state.clone())),
            (Role::Page, None) => None,
        }
    }
}

/// `setAgent`'s `{ state, name, summary? }`, checked: a state the sidebar knows, and a name and summary short enough for
/// its row.
pub(crate) fn tab_agent(agent: &serde_json::Value) -> Result<TabAgent, String> {
    let state = agent["state"].as_str().unwrap_or_default();
    if !matches!(state, "working" | "blocked" | "done" | "idle") {
        return Err(format!("An agent's state is working, blocked, done or idle, not {state:?}"));
    }
    let text = |key: &str, most: usize| -> Result<Option<String>, String> {
        match agent[key].as_str() {
            Some(text) if text.chars().count() > most => Err(format!("An agent's {key} is at most {most} characters")),
            text => Ok(text.map(str::to_owned).filter(|text| !text.trim().is_empty())),
        }
    };
    // Other sessions read both in `list_sessions`, so they are checked to be what they say.
    let session_id = match &agent["sessionId"] {
        serde_json::Value::Null => None,
        serde_json::Value::String(id) if (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') => Some(id.clone()),
        _ => return Err("An agent's sessionId is a Claude Code session id or null".into()),
    };
    let account = match agent.get("account") {
        None | Some(serde_json::Value::Null) => None,
        Some(account) => match &account["name"] {
            serde_json::Value::Null => Some(None),
            serde_json::Value::String(name) if wings_spaces::claude_accounts::valid_name(name) => Some(Some(name.clone())),
            _ => return Err("An agent's account is { name } with the name of a Claude Code account, or null for the default one".into()),
        },
    };
    Ok(TabAgent {
        state: state.to_owned(),
        name: text("name", 80)?.ok_or("An agent needs a name")?,
        summary: text("summary", 200)?,
        // A page that doesn't say may show a prompt whenever it needs the user.
        asking: agent["asking"].as_bool().unwrap_or(state == "blocked"),
        session_id,
        account,
        mark: text("mark", 32)?,
        opener: match &agent["opener"] {
            serde_json::Value::Null => None,
            serde_json::Value::String(id) if (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') => Some(id.clone()),
            _ => return Err("An agent's opener is a Claude Code session id or null".into()),
        },
    })
}

/// `setTabTitle`'s `title` (a sidebar's too), checked: one line of at most 80 characters, or none (null or blank) for the view's title.
fn tab_title(title: Option<&serde_json::Value>) -> Result<Option<String>, String> {
    let title = match title {
        None | Some(serde_json::Value::Null) => return Ok(None),
        Some(title) => title.as_str().ok_or("A tab's title is a string or null")?,
    };
    if title.chars().count() > 80 {
        return Err("A tab's title is at most 80 characters".into());
    }
    let words = title.split(|c: char| c.is_whitespace() || c.is_control());
    let line = words.filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" ");
    Ok((!line.is_empty()).then_some(line))
}

/// A frame's place among the plugin's frames, until the frame is let go of.
struct Membership {
    id: u64,
    shared: Arc<Shared>,
}

impl Drop for Membership {
    fn drop(&mut self) {
        self.shared.close_frame_diffs(self.id);
        self.shared.forget_page(self.id);
        let prefix = format!("{}:", self.id);
        for (token, flag) in self.shared.scans.lock().unwrap().iter() {
            if token.starts_with(&prefix) {
                flag.store(true, Ordering::Relaxed);
            }
        }
        self.shared.stop_processes(&prefix);
        self.shared
            .frames
            .lock()
            .unwrap()
            .retain(|frame| frame.id != self.id);
        // A session no page follows any more is the provider's to let go of: its tab closed. Its provider waits a while
        // before it stops the agent, as the page that opens in place of this one after an update follows it again.
        let released = self.shared.follows.forget(self.id);
        self.shared.release_sessions(released);
    }
}

/// How long after a main stops it starts again, the first time.
pub(crate) const RESTART_FIRST: Duration = Duration::from_secs(2);
/// The longest wait before a restart.
pub(crate) const RESTART_MOST: Duration = Duration::from_secs(10 * 60);
/// A main that ran this long before it stopped is restarted after `RESTART_FIRST` again.
pub(crate) const RESTART_RESET: Duration = Duration::from_secs(10 * 60);

/// `PluginHost::keep_main`, waiting `wait` before the next restart.
fn keep_main(
    host: Weak<PluginHost>,
    source: Arc<str>,
    report: Arc<dyn Fn(Event) + Send + Sync>,
    wait: Duration,
) -> std::io::Result<()> {
    let Some(this) = host.upgrade() else {
        return Ok(());
    };
    // What a main that stopped for good ran goes on, for this one to take over: a stopped Claude Code main ended the Claude
    // of every chat.
    this.shared.leave_main();
    let started = Instant::now();
    let (again, report_here) = ((host, source.clone(), report.clone()), report);
    this.start_main(&source, move |event| {
        let stopped = matches!(event, Event::Error { fatal: true, .. });
        report_here(event);
        if stopped {
            let next = if started.elapsed() >= RESTART_RESET {
                RESTART_FIRST
            } else {
                (wait * 2).min(RESTART_MOST)
            };
            let (host, source, report) = again.clone();
            // Not on this thread: it is the stopped main's, still unwinding it.
            std::thread::spawn(move || {
                std::thread::sleep(wait);
                if let Err(error) = keep_main(host, source, report.clone(), next) {
                    report(Event::Error { message: format!("main didn't start again: {error}"), fatal: true });
                }
            });
        }
    })
}

/// A plugin: its main script, and the pages opened from it. Frames hear and answer each other until they're dropped;
/// a frame that stops for good (it threw while starting, or ran too long) leaves the others going.
pub struct PluginHost {
    shared: Arc<Shared>,
    main: Mutex<Option<PageRuntime>>,
    /// Gone with the host: a `PageOpener` opens nothing after that.
    alive: Arc<()>,
}

/// How one of a plugin's pages is opened, for the view that shows it to keep: a page that stopped for good is opened
/// again with it, as `keep_main` starts a main again.
#[derive(Clone)]
pub struct PageOpener {
    alive: Weak<()>,
    shared: Arc<Shared>,
    visible: bool,
    window: u64,
    args: Option<String>,
    state: Option<FrameState>,
    source: Arc<str>,
}

impl PageOpener {
    /// What the page named its sidebar's header with `setTabTitle`, if it did.
    pub fn title(&self) -> Option<String> {
        self.state.as_ref().and_then(FrameState::title)
    }

    /// Whether the plugin was turned off or restarted since: its pages are not opened again.
    pub fn gone(&self) -> bool {
        self.alive.strong_count() == 0
    }

    pub fn plugin(&self) -> &str {
        &self.shared.config.id
    }

    /// Whether the page may run scripts in its web pages (`webScripts`).
    pub fn web_scripts(&self) -> bool {
        self.shared.access.as_ref().is_some_and(|access| wings_plugins::permissions::may_run_web_scripts(&access.plugin))
    }

    /// Where the page's web views keep their data, while its plugin's manifest lets it show web pages (`webView`).
    pub fn web_profile(&self) -> Option<crate::web::Profile> {
        let access = self.shared.access.as_ref()?;
        let config = &self.shared.config;
        wings_plugins::permissions::may_show_web_views(&access.plugin)
            .then(|| crate::web::Profile::of(&config.id, &config.scope, &config.root))
    }

    /// The page's file for a module, and "page" for a script, which has no name here.
    pub fn name(&self) -> &str {
        self.source
            .strip_prefix(super::runtime::wasm::MARKER)
            .and_then(|path| path.lines().next()?.rsplit('/').next())
            .unwrap_or("page")
    }

    /// Opens the page. It lives as long as what's returned.
    pub fn open(&self, on_event: impl FnMut(Event) + Send + 'static) -> std::io::Result<PageRuntime> {
        if self.gone() {
            return Err(std::io::Error::other("the plugin was turned off"));
        }
        open_frame(
            &self.shared,
            Role::Page,
            self.visible,
            self.window,
            self.args.clone(),
            self.state.clone(),
            &self.source,
            on_event,
        )
    }
}

impl PluginHost {
    pub fn new(config: PluginConfig) -> Self {
        Self::build(config, None)
    }

    /// A host that runs `access.plugin` in `access.env`: its frames can make the calls its manifest grants.
    pub fn with_access(config: PluginConfig, access: Access) -> Self {
        Self::build(config, Some(access))
    }

    /// What the plugin keeps in its storage under `key`, for a setting of its own the app follows.
    pub fn stored(&self, key: &str) -> Option<serde_json::Value> {
        self.shared.storage.get(&self.shared.config.id, &self.shared.config.scope, key).ok().flatten()
    }

    fn build(config: PluginConfig, access: Option<Access>) -> Self {
        let storage = Storage::new(config.root.clone());
        Self {
            shared: Arc::new(Shared {
                config,
                storage,
                access,
                next_frame: AtomicU64::new(0),
                frames: Mutex::default(),
                panes: Mutex::default(),
                agents: Mutex::default(),
                actions: Mutex::default(),
                tools: Mutex::default(),
                provider_calls: Mutex::default(),
                notified: Mutex::default(),
                projects: Mutex::default(),
                current: Mutex::default(),
                focused: Mutex::new(HashMap::from([(0, true)])),
                next_window: AtomicU64::new(1),
                diffs: Mutex::default(),
                next_diff: AtomicU64::new(1),
                scans: Mutex::default(),
                processes: Mutex::default(),
                orphans: Mutex::default(),
                next_orphan: AtomicU64::new(0),
                pages: Mutex::default(),
                follows: follow::Follows::default(),
                workers: Arc::default(),
            }),
            main: Mutex::default(),
            alive: Arc::new(()),
        }
    }

    /// Starts the plugin's main script, in place of the one that ran before, which is let go of. Its errors, and the
    /// last one when it stops, go to `on_event`, which is called from the frame's thread.
    pub fn start_main(
        &self,
        source: &str,
        on_event: impl FnMut(Event) + Send + 'static,
    ) -> std::io::Result<()> {
        let main = self.spawn(Role::Main, true, 0, None, source, on_event)?;
        // The old main leaves the list as it drops, after the new one joined: a message in between reaches the new one.
        let old = self.main.lock().unwrap().replace(main);
        if old.is_some() {
            // Whatever it was asked is lost with it.
            self.shared.fail_actions("The plugin was turned off");
            self.shared.fail_tools(&format!(
                "{} was turned off in Wings",
                self.shared.config.id
            ));
            self.shared.fail_provider_calls(&format!("{} was turned off in Wings", self.shared.config.id));
        }
        Ok(())
    }

    /// Starts the plugin's main as `start_main` does, and starts it again each time it stops for good, as it does when a
    /// turn runs past its limit: badges, tools and actions all go through main, so a stopped one leaves the plugin dead
    /// until Wings restarts. The first restart comes `RESTART_FIRST` after the stop, and each one that follows a short
    /// run waits twice as long, up to `RESTART_MOST`, so a main that stops again at once costs little. `report` hears
    /// every main's events. Nothing restarts once the host is dropped.
    pub fn keep_main(self: &Arc<Self>, source: Arc<str>, report: Arc<dyn Fn(Event) + Send + Sync>) -> std::io::Result<()> {
        keep_main(Arc::downgrade(self), source, report, RESTART_FIRST)
    }

    /// The panes the app has open now. Every frame hears the list with `onPanes`, now and as a frame starts, and nothing
    /// is sent when it is what the frames heard last.
    pub fn publish_panes(&self, panes: Vec<PaneEntry>) {
        let Ok(json) = serde_json::to_string(&panes) else {
            return;
        };
        {
            let mut state = self.shared.panes.lock().unwrap();
            if state.json.as_deref() == Some(json.as_str()) {
                return;
            }
            *state = Panes {
                list: panes,
                json: Some(json.clone()),
            };
        }
        self.shared.tell_all(Message::Panes, &json);
    }

    /// The agents of the tabs' pages the app has now. Every frame hears the list with `onAgents`, now and as a frame
    /// starts, and nothing is sent when it is what the frames heard last.
    pub fn publish_agents(&self, agents: &[AgentEntry]) {
        let Ok(json) = serde_json::to_string(agents) else {
            return;
        };
        {
            let mut told = self.shared.agents.lock().unwrap();
            if told.json.as_deref() == Some(json.as_str()) {
                return;
            }
            *told = Agents { list: agents.to_vec(), json: Some(json.clone()) };
        }
        self.shared.tell_all(Message::Agents, &json);
    }

    /// The tab agents the frames last heard, by tab id and what each does.
    #[cfg(test)]
    pub fn agents_told(&self) -> Vec<(String, Option<String>)> {
        self.shared.agents.lock().unwrap().list.iter().map(|agent| (agent.tab.clone(), agent.summary.clone())).collect()
    }

    pub fn publish_projects(&self, projects: Vec<Project>) {
        let mut old = self.shared.projects.lock().unwrap();
        if *old != projects {
            self.shared
                .tell_all(Message::Projects, &json(&projects).unwrap());
            *old = projects;
        }
    }

    /// The project on screen, by its folder: every frame hears it with `onProject` when it is not the one they heard
    /// last, which is when the user switched projects or that project was renamed. Call after `publish_projects`.
    pub fn publish_project(&self, path: Option<&std::path::Path>) {
        self.publish_project_in(path, None);
    }

    /// `publish_project`, with `folder`: where the tab on screen works when it is a page, not a terminal, as a Claude
    /// chat tab's folder, which no pane carries. It goes with the project as its `folder`, and frames hear it again
    /// when it changes, so the Changes sidebar follows a chat tab to its repo.
    pub fn publish_project_in(&self, path: Option<&std::path::Path>, folder: Option<&str>) {
        let json = {
            let projects = self.shared.projects.lock().unwrap();
            let project = path.and_then(|path| projects.iter().find(|project| std::path::Path::new(&project.path) == path));
            let mut value = serde_json::to_value(project).unwrap();
            if let (Some(fields), Some(folder)) = (value.as_object_mut(), folder) {
                fields.insert("folder".to_owned(), folder.into());
            }
            value.to_string()
        };
        let mut current = self.shared.current.lock().unwrap();
        if current.as_deref() != Some(json.as_str()) {
            self.shared.tell_all(Message::Project, &json);
            *current = Some(json);
        }
    }

    pub fn publish_focus(&self, focused: bool) {
        self.shared.window_focus(0, Some(focused));
    }

    pub fn publish_git(&self, project_ids: &[String]) {
        if self.shared.access.as_ref().is_some_and(|access| {
            access.plugin.manifest.permissions.exec.iter().any(|entry| {
                entry
                    .split('[')
                    .next()
                    .unwrap_or("")
                    .split_ascii_whitespace()
                    .next()
                    == Some("git")
            })
        }) {
            self.shared.tell_all(
                Message::Git,
                &serde_json::json!({ "projectIds": project_ids }).to_string(),
            );
        }
    }

    /// A transcript entry Claude wrote, as the JSON `{ sessionId, paneId, entry }`, for the frames' `onTranscript`. The
    /// app has checked the plugin's `permissions.transcript` names the entry's type.
    pub fn publish_transcript(&self, json: &str) {
        self.shared.tell_all(Message::Transcript, json);
    }

    /// An OpenCode session did something, for the frames' `onAgentActivity`: only a plugin whose manifest has
    /// `permissions.agentActivity` hears it.
    pub fn publish_agent_activity(&self, session_id: &str) {
        if self
            .shared
            .access
            .as_ref()
            .is_some_and(|access| may_read_agent_activity(&access.plugin))
        {
            self.shared.tell_all(
                Message::AgentActivity,
                &serde_json::json!({ "sessionId": session_id }).to_string(),
            );
        }
    }

    /// A badge button was clicked: the main frame's `onAction` listeners get it, and `done` is called when they have
    /// all settled, with the error of the first that threw. It fails at once if the plugin has no main running.
    pub fn send_action(
        &self,
        pane_id: &str,
        action_id: &str,
        done: impl FnOnce(Result<(), String>) + Send + 'static,
    ) {
        let text = serde_json::json!({ "paneId": pane_id, "actionId": action_id }).to_string();
        self.send_action_message(Message::Action, text, Some(pane_id), done);
    }

    /// A button of a plugin's card in the sidebar's plugin line was clicked: the main frame's `onAction` listeners get
    /// `{ source: "dock", projectId, actionId }` (`projectId` is null for the plugin's status for every project), and
    /// `done` is called as for `send_action`.
    pub fn send_dock_action(
        &self,
        project_id: Option<&str>,
        action_id: &str,
        done: impl FnOnce(Result<(), String>) + Send + 'static,
    ) {
        let text = serde_json::json!({ "source": "dock", "projectId": project_id, "actionId": action_id }).to_string();
        self.send_action_message(Message::Action, text, None, done);
    }

    /// Sends the main frame `message`, which it answers with `actionDone`, and calls `done` with the answer. A badge
    /// button's `pane` may be closed by the plugin until then.
    fn send_action_message(
        &self,
        message: Message,
        text: String,
        pane: Option<&str>,
        done: impl FnOnce(Result<(), String>) + Send + 'static,
    ) {
        let main = self
            .shared
            .frames
            .lock()
            .unwrap()
            .iter()
            .find(|frame| frame.role == Role::Main)
            .map(|frame| frame.inbox.clone());
        let Some(main) = main else {
            return done(Err(format!(
                "plugin {} is not running",
                self.shared.config.id
            )));
        };
        let token = {
            let mut actions = self.shared.actions.lock().unwrap();
            actions.last += 1;
            let token = actions.last;
            actions.waiting.insert(token, Box::new(done));
            if let Some(pane) = pane {
                actions.panes.insert(token, pane.to_owned());
            }
            token
        };
        if main.send(message, token, text) != Delivery::Queued {
            self.shared
                .settle_action(token, Some("The plugin didn't respond".into()));
        }
    }

    /// Another plugin calls this one's tool `name`: its main runs the handler `onTool` registered, and `reply` gets
    /// `{ text, isError }`. It fails at once if the plugin has no main running yet.
    pub fn run_tool(
        &self,
        name: &str,
        input: serde_json::Value,
        project: Option<&Project>,
        reply: Reply,
    ) {
        let call = serde_json::json!({ "name": name, "arguments": input, "project": project });
        self.send_tool(call, None, reply);
    }

    /// Claude Code calls this plugin's tool `name` (`hook` false), or one of its hooks answered with `onHook` (`hook`
    /// true), from the pane `caller` names, as the desktop's `mcp-call` does. `reply` gets `{ text, isError }`; a hook's
    /// text is the JSON `{ context?, deny? }`.
    pub fn run_for_claude(
        &self,
        name: &str,
        input: serde_json::Value,
        caller: &ClaudeCaller,
        hook: bool,
        reply: Reply,
    ) {
        let call = serde_json::json!({
            "name": name, "arguments": input, "hook": hook,
            "paneId": caller.pane_id, "project": caller.project, "session": caller.session,
        });
        self.send_tool(call, caller.pane_id.clone().filter(|_| !hook), reply);
    }

    /// `caller` is who the call comes from when the plugin may act for them while it answers (`Shared::answering`).
    fn send_tool(&self, call: serde_json::Value, caller: Option<String>, reply: Reply) {
        let main = self
            .shared
            .frames
            .lock()
            .unwrap()
            .iter()
            .find(|frame| frame.role == Role::Main)
            .map(|frame| frame.inbox.clone());
        let Some(main) = main else {
            return reply.err(format!(
                "{} is still starting in Wings. Try again in a moment.",
                self.shared.config.id
            ));
        };
        let token = {
            let mut tools = self.shared.tools.lock().unwrap();
            tools.last += 1;
            let token = tools.last;
            tools.waiting.insert(token, reply);
            if let Some(caller) = caller {
                tools.callers.insert(token, caller);
            }
            token
        };
        if main.send(Message::Tool, token, call.to_string()) != Delivery::Queued {
            let waiting = {
                let mut tools = self.shared.tools.lock().unwrap();
                tools.callers.remove(&token);
                tools.waiting.remove(&token)
            };
            if let Some(reply) = waiting {
                reply.err("The plugin didn't respond".into());
            }
        }
    }

    /// Another agent's `text` for the agent the page of the tab holding `state` runs, like a chat's Claude
    /// (`send_to_agent`). The page hears `agentMessage` `{ text, submit }` and answers with `toolDone`, so `reply` gets
    /// `{ text, isError }`, `text` being the page's JSON `{ submitted }`. With `submit`, which only the user's "Let agents
    /// message each other" gives, the page may make one write to its program in the next few seconds, as a write handed
    /// on by `tellPage`: a page never starts a turn of its own accord.
    pub fn send_agent_message(&self, state: &FrameState, text: &str, submit: bool, reply: Reply) {
        let inbox = state.frame().and_then(|frame| {
            let frames = self.shared.frames.lock().unwrap();
            frames.iter().find(|f| f.id == frame).map(|f| (frame, f.inbox.clone()))
        });
        let Some((frame, inbox)) = inbox else {
            return reply.err("The tab's page isn't running".into());
        };
        let token = {
            let mut tools = self.shared.tools.lock().unwrap();
            tools.last += 1;
            let token = tools.last;
            tools.waiting.insert(token, reply);
            token
        };
        if submit {
            self.shared.grant_write(frame);
        }
        let message = serde_json::json!({ "text": text, "submit": submit }).to_string();
        if inbox.send_ahead(Message::AgentMessage, token, message) != Delivery::Queued {
            if submit {
                self.shared.take_grant(frame);
            }
            let waiting = self.shared.tools.lock().unwrap().waiting.remove(&token);
            if let Some(reply) = waiting {
                reply.err("The tab's page didn't get the message".into());
            }
        }
    }

    /// The process ids of the programs `spawn` started for the page that holds `state`, while they run: a call from one
    /// of them comes from that page.
    pub fn pids(&self, state: &FrameState) -> Vec<u32> {
        self.shared.pids(state.frame(), &process::Place::Page(state.clone()))
    }

    /// The process ids of the Claude Code chat programs the plugin runs, with the session each goes on with.
    pub fn chat_sessions(&self) -> Vec<(u32, String)> {
        self.shared.chat_sessions()
    }

    /// The programs of the plugin's tabs and main, for its next run to take over (`take_handover`), as an update or a
    /// restart of the plugin hands them on. They no longer reach the frames that started them.
    pub fn hand_over(&self) -> Handover {
        self.shared.hand_over()
    }

    /// Takes the programs of the plugin's run before this one that this run's manifest allows: the frame that runs next
    /// where each one's frame ran may take it over (`processes`, `adopt`) in `process::GRACE`, after which it is stopped.
    /// The rest are stopped now.
    pub fn take_handover(&self, handover: Handover) {
        self.shared.take_handover(handover, process::GRACE);
    }

    /// `take_handover` with a shorter wait, for tests.
    #[cfg(test)]
    pub(crate) fn take_handover_within(&self, handover: Handover, grace: Duration) {
        self.shared.take_handover(handover, grace);
    }

    /// Takes over the programs of the plugin's tabs that the terminal server kept running from Wings' run before this
    /// one: the page that opens in each one's tab may take it over (`processes`, `adopt`) in `process::RESTART_GRACE`,
    /// after which it is stopped.
    pub fn take_left_jobs(&self) {
        self.take_left_jobs_within(process::RESTART_GRACE);
    }

    pub(crate) fn take_left_jobs_within(&self, grace: Duration) {
        if let Some(access) = &self.shared.access {
            let jobs = access.env.left_jobs(&self.shared.config.id);
            self.shared.take_jobs(jobs, grace);
        }
    }

    /// Wings quits: the programs the terminal server runs for the plugin's tabs run on, for the pages of those tabs in
    /// its next run, rather than stop as the plugin's frames close.
    pub fn app_quits(&self) {
        self.shared.let_go_of_jobs();
    }

    /// How many frames the plugin has open, its main included: a frame leaves when what holds it is let go of.
    #[cfg(all(test, feature = "test-support"))]
    pub(crate) fn frames(&self) -> usize {
        self.shared.frames.lock().unwrap().len()
    }

    /// Opens one of the plugin's pages. It lives as long as what's returned: the view that shows it holds that.
    pub fn open_page(
        &self,
        source: &str,
        on_event: impl FnMut(Event) + Send + 'static,
    ) -> std::io::Result<PageRuntime> {
        self.spawn(Role::Page, true, 0, None, source, on_event)
    }

    /// Starts unfocused even during bundle evaluation, until its view is shown.
    pub fn open_hidden_page(
        &self,
        source: &str,
        on_event: impl FnMut(Event) + Send + 'static,
    ) -> std::io::Result<PageRuntime> {
        self.spawn(Role::Page, false, 0, None, source, on_event)
    }

    /// Like `open_hidden_page`, for a tab `wings.openView` opened with `args`, which the page reads with `viewArgs`.
    pub fn open_hidden_page_with_args(
        &self,
        source: &str,
        args: Option<&serde_json::Value>,
        on_event: impl FnMut(Event) + Send + 'static,
    ) -> std::io::Result<PageRuntime> {
        self.spawn(
            Role::Page,
            false,
            0,
            args.map(|args| args.to_string()),
            source,
            on_event,
        )
    }

    /// The inbox of the plugin's main, if one runs.
    fn main_inbox(&self) -> Option<crate::page::runtime::Inbox> {
        let frames = self.shared.frames.lock().unwrap();
        frames.iter().find(|frame| frame.role == Role::Main).map(|frame| frame.inbox.clone())
    }

    /// A session consumer calls this plugin's provider `provider`'s `method`: its main runs the handler `onProviderCall`
    /// registered and `reply` gets the JSON it answers, or its error. It fails at once if no main runs yet, and with a
    /// message when the main hasn't answered within `timeout`.
    pub fn run_provider_call(
        &self,
        provider: &str,
        method: &str,
        params: serde_json::Value,
        timeout: std::time::Duration,
        reply: Reply,
    ) {
        let Some(main) = self.main_inbox() else {
            return reply.err(format!("{} is still starting in Wings. Try again in a moment.", self.shared.config.id));
        };
        let (alive, woken) = std::sync::mpsc::channel::<()>();
        let token = {
            let mut calls = self.shared.provider_calls.lock().unwrap();
            calls.last += 1;
            let token = calls.last;
            calls.waiting.insert(token, (reply, alive));
            token
        };
        let call = serde_json::json!({ "provider": provider, "method": method, "params": params });
        if main.send(Message::ProviderCall, token, call.to_string()) != Delivery::Queued {
            return self.shared.settle_provider_call(token, Err("The plugin didn't respond".into()));
        }
        let (shared, who) = (self.shared.clone(), format!("{}/{provider}", self.shared.config.id));
        // The call settling drops its sender, which ends the wait early.
        let waiter = std::thread::Builder::new().name("provider-call".into()).spawn(move || {
            if woken.recv_timeout(timeout) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
                let seconds = timeout.as_secs_f32();
                shared.settle_provider_call(token, Err(format!("{who} didn't answer in {seconds} seconds")));
            }
        });
        if waiter.is_err() {
            self.shared.settle_provider_call(token, Err("Wings couldn't start to wait for the plugin".into()));
        }
    }

    /// The session providers installed, as the JSON list `onProviders` listeners get, for the plugin's main.
    pub fn hear_providers(&self, json: &str) {
        if let Some(main) = self.main_inbox() {
            main.send_in_order(Message::Providers, 0, json.to_owned());
        }
    }

    /// A frame a session provider streamed, as the JSON `{ provider, frame }`, for the plugin's main, in the order it was
    /// streamed. False when the main is too far behind to take it.
    pub fn hear_frame(&self, json: &str) -> bool {
        self.main_inbox().is_none_or(|main| main.send_in_order(Message::ProviderFrame, 0, json.to_owned()) != Delivery::Full)
    }

    /// A frame of `session` that the session provider `provider` (`<plugin>/<id>`) streamed, as the JSON `{ provider,
    /// frame }`, for the pages of this plugin that follow that session, in their next batch (`follow`). False when one of
    /// them is too far behind to take it.
    pub fn hear_session_frame(&self, provider: &str, session: &str, json: &str) -> bool {
        self.shared.follows.hand(provider, session, json)
    }

    /// Another plugin's event, as the JSON `{ from, name, data }`, for the `onEvent` listeners of this plugin's main.
    pub fn hear_event(&self, json: &str) {
        let main = self
            .shared
            .frames
            .lock()
            .unwrap()
            .iter()
            .find(|frame| frame.role == Role::Main)
            .map(|frame| frame.inbox.clone());
        if let Some(main) = main {
            main.send(Message::PluginEvent, 0, json.to_owned());
        }
    }

    /// A sort the user picked in the plugin's project section menu, for the `onSectionSort` listeners of its main.
    pub fn hear_section_sort(&self, section: &str, sort: &str) {
        let main = self
            .shared
            .frames
            .lock()
            .unwrap()
            .iter()
            .find(|frame| frame.role == Role::Main)
            .map(|frame| frame.inbox.clone());
        if let Some(main) = main {
            let json = serde_json::json!({ "sectionId": section, "sort": sort });
            main.send(Message::SectionSort, 0, json.to_string());
        }
    }

    pub fn register_window(&self) -> PluginWindow {
        let id = self.shared.next_window.fetch_add(1, Ordering::Relaxed);
        self.shared.window_focus(id, Some(false));
        PluginWindow {
            id,
            shared: self.shared.clone(),
        }
    }

    pub fn open_window_page(
        &self,
        source: &str,
        window_id: u64,
        on_event: impl FnMut(Event) + Send + 'static,
    ) -> std::io::Result<PageRuntime> {
        self.spawn(Role::Page, true, window_id, None, source, on_event)
    }

    fn spawn(
        &self,
        role: Role,
        visible: bool,
        window: u64,
        args: Option<String>,
        source: &str,
        on_event: impl FnMut(Event) + Send + 'static,
    ) -> std::io::Result<PageRuntime> {
        self.spawn_with_state(role, visible, window, args, None, source, on_event)
    }

    pub fn open_hidden_page_with_state(
        &self,
        source: &str,
        args: Option<&serde_json::Value>,
        state: FrameState,
        on_event: impl FnMut(Event) + Send + 'static,
    ) -> std::io::Result<PageRuntime> {
        self.spawn_with_state(
            Role::Page,
            false,
            0,
            args.map(|args| args.to_string()),
            Some(state),
            source,
            on_event,
        )
    }

    /// How the page `source` is opened, with what `open_hidden_page_with_state` and `open_window_page` take.
    pub fn page(
        &self,
        visible: bool,
        window: u64,
        args: Option<&serde_json::Value>,
        state: Option<FrameState>,
        source: &str,
    ) -> PageOpener {
        PageOpener {
            alive: Arc::downgrade(&self.alive),
            shared: self.shared.clone(),
            visible,
            window,
            args: args.map(|args| args.to_string()),
            state,
            source: source.into(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_with_state(
        &self,
        role: Role,
        visible: bool,
        window: u64,
        args: Option<String>,
        state: Option<FrameState>,
        source: &str,
        on_event: impl FnMut(Event) + Send + 'static,
    ) -> std::io::Result<PageRuntime> {
        open_frame(&self.shared, role, visible, window, args, state, source, on_event)
    }
}

#[allow(clippy::too_many_arguments)]
fn open_frame(
    shared: &Arc<Shared>,
    role: Role,
    visible: bool,
    window: u64,
    args: Option<String>,
    state: Option<FrameState>,
    source: &str,
    on_event: impl FnMut(Event) + Send + 'static,
) -> std::io::Result<PageRuntime> {
    let id = shared.next_frame.fetch_add(1, Ordering::Relaxed);
    if let Some(state) = &state {
        state.set_frame(id);
    }
    let visible = Arc::new(AtomicBool::new(visible));
    let ready = Arc::new((Mutex::new(None), Condvar::new()));
    let link = Arc::new(FrameLink {
        id,
        shared: shared.clone(),
        visible: visible.clone(),
        role,
        window,
        ready: ready.clone(),
        args,
        state,
        acted: Mutex::new(None),
        refused: Arc::default(),
    });
    let weak = Arc::downgrade(shared);
    let mut on_event = on_event;
    let on_event = move |event| {
        if matches!(&event, Event::Error { fatal: true, .. })
            && let Some(shared) = weak.upgrade()
        {
            shared.close_frame_diffs(id);
        }
        on_event(event);
    };
    let runtime = PageRuntime::open_plugin(source, role, link, on_event)?;
    #[cfg(test)]
    std::thread::sleep(tests::JOIN_DELAY.get());
    let inbox = runtime.inbox();
    let focused = shared.focused.lock().unwrap();
    shared.frames.lock().unwrap().push(Open {
        id,
        role,
        inbox: inbox.clone(),
        visible: visible.clone(),
        window,
    });
    // The frame hears the panes once its bundle has run, which is when its listeners exist.
    let panes = shared.panes.lock().unwrap().json.clone();
    if let Some(json) = panes {
        inbox.send(Message::Panes, 0, json);
    }
    let agents = shared.agents.lock().unwrap().json.clone();
    if let Some(json) = agents {
        inbox.send(Message::Agents, 0, json);
    }
    inbox.send(
        Message::Projects,
        0,
        json(&*shared.projects.lock().unwrap()).unwrap(),
    );
    if let Some(current) = shared.current.lock().unwrap().clone() {
        inbox.send(Message::Project, 0, current);
    }
    let initial = effective_focus(&focused, role, window) && visible.load(Ordering::Relaxed);
    inbox.send(
        Message::Focus,
        0,
        serde_json::json!({ "focused": initial }).to_string(),
    );
    *ready.0.lock().unwrap() = Some(initial);
    ready.1.notify_all();
    Ok(runtime.attach(Membership {
        id,
        shared: shared.clone(),
    }))
}

impl Drop for PluginHost {
    fn drop(&mut self) {
        self.shared.close_all_diffs();
        for flag in self.shared.scans.lock().unwrap().values() {
            flag.store(true, Ordering::Relaxed);
        }
        self.shared.stop_processes("");
        self.shared.stop_left(true);
        self.shared.fail_actions("The plugin was turned off");
        self.shared.fail_tools(&format!(
            "{} was turned off in Wings",
            self.shared.config.id
        ));
        self.shared.fail_provider_calls(&format!("{} was turned off in Wings", self.shared.config.id));
    }
}

#[cfg(test)]
mod shipped;
#[cfg(test)]
mod testing;
#[cfg(test)]
pub(super) mod tests;
#[cfg(test)]
pub(crate) mod wasm_tests;

#[cfg(test)]
mod agent_report_tests {
    use super::tab_agent;
    use serde_json::json;

    #[test]
    fn a_report_names_its_opener_and_checks_it() {
        let agent = tab_agent(&json!({ "state": "idle", "name": "Chat", "sessionId": "s2", "opener": "s1" })).unwrap();
        assert_eq!(agent.opener.as_deref(), Some("s1"));
        let bare = tab_agent(&json!({ "state": "idle", "name": "Chat" })).unwrap();
        assert!(bare.opener.is_none());
        assert!(tab_agent(&json!({ "state": "idle", "name": "Chat", "opener": "../x" })).is_err());
    }
}

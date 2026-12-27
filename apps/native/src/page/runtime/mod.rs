//! Runs a plugin's frames: a page or a plugin's main, each a WebAssembly module (`wasm`) on a thread of its own. A frame
//! reaches the host through a `Link`: broadcast, storage and the calls the host answers (`Link::call`), which the host
//! may answer later from another thread through a `Reply`. What goes in is `dispatch`, a handler id and a payload, and
//! `Inbox::send`, what the host tells the frame (a broadcast from another frame, the panes, an answer); what comes out
//! is each new tree, parsed and checked, or the frame's error.
//!
//! A frame is code from the plugin, so a loop that never ends must not take the host, or another frame, with it: every
//! turn has a fuel budget (see `wasm`), and a frame that overruns it is stopped for good.

#[cfg(any(test, feature = "test-support"))]
pub mod fake;
pub mod wasm;
mod wings;

use super::tree::Tree;
use std::{
    any::Any,
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};
pub use wings::{Link, Store};

/// How much memory a plugin's main may grow to.
const HEAP_BYTES: usize = 64 * 1024 * 1024;
/// How much memory a page may grow to: it holds what it shows, and a long Claude chat with its screenshots (a 36 MB
/// transcript) ran out at 64 MB and stopped. Memory is only taken as a page grows; this is where a runaway one stops.
const PAGE_HEAP_BYTES: usize = 512 * 1024 * 1024;
/// How much memory the main of a plugin that provides sessions, an outside one too, may grow to (`Link::big_heap`): it
/// runs the chats' agent CLIs and keeps each session it streams, which outgrew a main's 64 MB as the chat's page did.
const PROVIDER_MAIN_HEAP_BYTES: usize = 512 * 1024 * 1024;
const THREAD_STACK_BYTES: usize = 4 * 1024 * 1024;
/// Clicks and messages waiting for a frame that is busy. More than this are dropped, as a stuck frame can't use them
/// anyway, and the sender never waits for it; a broadcast waits on a thread instead (`Inbox::deliver`).
const QUEUED_COMMANDS: usize = 256;
/// Broadcasts that wait for room in the queue of a frame that is behind. More are dropped, as a frame this far behind
/// misses what `Inbox::send` tells it: a frame broadcasting in a loop to a busy one grew the host's memory without bound.
pub(crate) const MAX_BROADCASTS_BEHIND: usize = 1024;
/// ... and the bytes of those broadcasts: a broadcast may be 1,000,000 characters, so 1,024 of them are far more than a
/// frame this far behind is worth. More than this waiting are dropped as well.
pub(crate) const MAX_BROADCAST_BYTES_BEHIND: usize = 64 * 1024 * 1024;
const MAX_MESSAGE_CHARS: usize = 500;

#[derive(Debug, PartialEq)]
pub enum Event {
    /// The page rendered: what it shows now.
    Tree(Tree),
    /// The frame threw, or sent a tree the host refused. A `fatal` one is the last event: the frame has stopped.
    Error { message: String, fatal: bool },
}

/// What a frame of a plugin is: a page draws a tree with `wings.render`, and main only runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Main,
    Page,
}

enum Command {
    Event {
        handler: String,
        payload: String,
    },
    /// Something the host tells the frame, for the frame's listeners or the call it waits on.
    Deliver {
        message: Message,
        id: u32,
        text: String,
    },
}

/// What the host can tell a frame of a plugin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    Projects,
    /// The JSON of the project on screen, or `null`, for `onProject`.
    Project,
    Focus,
    Git,
    DiffRefresh,
    DiffClosed,
    /// A reply typed in the diff viewer: `id` names it for `Link::call("actionDone")`, the text is the JSON of
    /// `{ diffId, replyTo, body }`.
    Reply,
    /// A comment started in the diff viewer on a line, or one of those deleted: `id` names it for
    /// `Link::call("actionDone")`, the text is the JSON of `{ diffId, path, side, line, endLine?, quote, body, id }`, or
    /// `{ diffId, delete: true, id }`.
    Comment,
    /// The JSON of another plugin's event, `{ from, name, data }`, for `onEvent`.
    PluginEvent,
    /// The JSON `{ sectionId, sort }` of a sort picked in a project section's menu, for `onSectionSort`.
    SectionSort,
    /// The JSON the clicked section row's `select` held, for the page of the tab it opened (`onSectionSelect`).
    SectionSelect,
    /// The JSON list of the session providers installed, for `onProviders`.
    Providers,
    /// A session provider's call of this plugin: `id` names it for `Link::call("providerDone")`, the text is the JSON of
    /// `{ provider, method, params }`.
    ProviderCall,
    /// A frame a session provider streamed, `{ provider, frame }`, for `onProviderFrame`.
    ProviderFrame,
    /// The frames of the sessions a page follows (`followSession`) that came since its last batch, as a JSON array of
    /// `{ provider, frame }` in the order they were streamed, for `onSessionFrames`.
    SessionFrames,
    /// JSON from another frame of the plugin, for `onBroadcast`.
    Broadcast,
    /// The JSON list of panes, for `onPanes`.
    Panes,
    /// The JSON list of the agents tabs' pages run, for `onAgents`.
    Agents,
    /// The JSON of a transcript entry, for `onTranscript`.
    Transcript,
    /// The JSON `{ sessionId }` of an OpenCode session that did something, for `onAgentActivity`.
    AgentActivity,
    /// The JSON list of the terminals a tab's agent opened, `{ paneId, title, running }`, which its page may draw.
    Terminals,
    /// The JSON list of the tabs the tab's page opened for its agent, `{ tab, plugin, view, title, icon }`, which its page may draw.
    Tabs,
    /// The JSON list of the tabs of the project that holds the tab's page, in the strip's order, each `{ tab, kind, plugin?,
    /// view?, title, icon?, state, running, current }`, for a page whose plugin may see them (`projectTabs`).
    ProjectTabs,
    /// The JSON `{ placed: "pane" | "page" }` of where a page opened for another tab is drawn.
    Placed,
    /// The JSON of the args a page that is open was opened with again, for `viewArgs` listeners.
    ViewArgs,
    /// The JSON list of the names the plugin's pages took, for `pages` listeners.
    Pages,
    /// The JSON `{ from, message, write }` another page of the plugin told this one (`tellPage`).
    PageMessage,
    /// Another agent's message for the agent this tab's page runs (`send_to_agent`): `id` names it for
    /// `Link::call("toolDone")`, the text is the JSON of `{ text, submit }`.
    AgentMessage,
    /// A badge action was clicked: `id` names it for `Link::call("actionDone")`, the text is the JSON of `{ paneId, actionId }`.
    Action,
    /// Another plugin calls one of this plugin's tools: `id` names the call for `Link::call("toolDone")`, the text is
    /// the JSON of `{ name, arguments, project }`.
    Tool,
    /// The call `id` succeeded; the text is its JSON result.
    Resolve,
    /// The call `id` failed; the text is the error.
    Reject,
    /// One line the running call `id` printed.
    Output,
}

impl Message {
    fn name(self) -> &'static str {
        match self {
            Message::Projects => "projects",
            Message::Project => "project",
            Message::Focus => "focus",
            Message::Git => "git",
            Message::DiffRefresh => "diffRefresh",
            Message::DiffClosed => "diffClosed",
            Message::Reply => "reply",
            Message::Comment => "comment",
            Message::PluginEvent => "pluginEvent",
            Message::SectionSort => "sectionSort",
            Message::SectionSelect => "sectionSelect",
            Message::Providers => "providers",
            Message::ProviderCall => "providerCall",
            Message::ProviderFrame => "providerFrame",
            Message::SessionFrames => "sessionFrames",
            Message::Broadcast => "broadcast",
            Message::Panes => "panes",
            Message::Agents => "agents",
            Message::Transcript => "transcript",
            Message::AgentActivity => "agentActivity",
            Message::Terminals => "terminals",
            Message::Tabs => "tabs",
            Message::ProjectTabs => "projectTabs",
            Message::Placed => "placed",
            Message::ViewArgs => "viewArgs",
            Message::Pages => "pages",
            Message::PageMessage => "pageMessage",
            Message::AgentMessage => "agentMessage",
            Message::Action => "action",
            Message::Tool => "tool",
            Message::Resolve => "resolve",
            Message::Reject => "reject",
            Message::Output => "output",
        }
    }
}

/// How a call of a frame is answered. The host holds it as long as it likes, on any thread, and answers once. It is
/// `Clone` so that a host that couldn't hand the work to a thread can still answer.
#[derive(Clone)]
pub struct Reply {
    call: u32,
    queue: Queue,
    /// Told the message of a refusal, so the host can keep it where it can be read (`noting`).
    note: Option<Arc<dyn Fn(&str) + Send + Sync>>,
}

/// The answer to a `Reply::channel`'s reply.
pub struct Answer(mpsc::Receiver<Job>);

impl Answer {
    /// Waits up to `timeout` for the answer: the JSON result, or the error. `None` when none came in time. A zero
    /// `timeout` still takes an answer already given, as the window's own calls do.
    pub fn wait(&self, timeout: std::time::Duration) -> Option<Result<String, String>> {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            match self.0.recv_timeout(left).ok()? {
                Job::Frame(Command::Deliver {
                        message: Message::Resolve,
                        text,
                        ..
                    },
                ) => return Some(Ok(text)),
                Job::Frame(Command::Deliver {
                        message: Message::Reject,
                        text,
                        ..
                    },
                ) => return Some(Err(text)),
                _ => {}
            }
        }
    }
}

impl Reply {
    /// A reply no frame waits for: whoever calls waits with the `Answer`, as a call from Claude Code over the socket does.
    pub fn channel() -> (Reply, Answer) {
        let (jobs, answers) = mpsc::sync_channel(8);
        (
            Reply {
                call: 0,
                queue: Queue::new(jobs),
                note: None,
            },
            Answer(answers),
        )
    }

    /// The call succeeded with the JSON `result`.
    pub fn ok(self, result: String) {
        self.send(Message::Resolve, result);
    }

    /// This reply with `note` told the message if the call fails.
    pub fn noting(mut self, note: Arc<dyn Fn(&str) + Send + Sync>) -> Self {
        self.note = Some(note);
        self
    }

    /// The call failed: the frame's promise rejects with an `Error` of `message`.
    pub fn err(self, message: String) {
        if let Some(note) = &self.note {
            note(&message);
        }
        self.send(Message::Reject, message);
    }

    /// Answers with `result`, which is JSON on success and the message on failure.
    pub fn done(self, result: Result<String, String>) {
        match result {
            Ok(json) => self.ok(json),
            Err(message) => self.err(message),
        }
    }

    /// Where the lines the call prints while it runs go, for the `onOutput` the frame passed. A line is lost when the
    /// frame is behind.
    pub fn lines(&self) -> Arc<dyn Fn(&str) + Send + Sync> {
        let (queue, call) = (self.queue.clone(), self.call);
        Arc::new(move |line| {
            let _ = queue.try_send(Command::Deliver {
                message: Message::Output,
                id: call,
                text: line.to_owned(),
            });
        })
    }

    /// `lines` for a program whose every line matters, like an agent's messages: each line waits for room in the
    /// frame's queue instead of being lost, which holds the program up while the frame is behind. False once the frame
    /// has stopped.
    pub fn lines_in_order(&self) -> impl Fn(&str) -> bool + Send + 'static {
        let (jobs, call) = (self.queue.jobs.clone(), self.call);
        move |line| {
            let deliver = Command::Deliver {
                message: Message::Output,
                id: call,
                text: line.to_owned(),
            };
            jobs.send(Job::Frame(deliver)).is_ok()
        }
    }

    fn send(self, message: Message, text: String) {
        let command = Command::Deliver {
            message,
            id: self.call,
            text,
        };
        // An answer is never dropped. A call answered on the frame's own thread, with its queue full, must not wait
        // for itself, so that one waits behind the queue. It had a thread of its own, and a frame making calls in a
        // loop that were answered at once started one for each.
        self.queue.hand(command, false);
    }
}

/// How a frame's queue took a broadcast.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    Queued,
    /// The frame is too far behind: the message is dropped.
    Full,
    /// The frame has stopped, or been let go of.
    Stopped,
}

/// What a frame's thread is asked to do.
enum Job {
    Frame(Command),
    /// Nothing: ends a wait, so a frame that was let go of notices.
    Wake,
}

/// A frame's way into its thread: the thread's queue, and what waits for room in it.
#[derive(Clone)]
pub(crate) struct Queue {
    jobs: mpsc::SyncSender<Job>,
    behind: Arc<Mutex<Behind>>,
}

/// What found the frame's queue full, in the order it came, each with the bytes of it when it is a broadcast, and
/// whether a thread is handing it on.
#[derive(Default)]
struct Behind {
    waiting: VecDeque<(Job, Option<usize>)>,
    broadcasts: usize,
    broadcast_bytes: usize,
    handing: bool,
}

impl Queue {
    fn new(jobs: mpsc::SyncSender<Job>) -> Self {
        Self { jobs, behind: Arc::default() }
    }

    fn try_send(&self, command: Command) -> Result<(), mpsc::TrySendError<Job>> {
        self.jobs.try_send(Job::Frame(command))
    }

    /// Puts `command` in the frame's queue, or behind it when it is full or others wait already: one thread hands
    /// what waits on in order as the frame makes room. Never waits. A `broadcast` is dropped (`Full`) when
    /// `MAX_BROADCASTS_BEHIND` broadcasts, or `MAX_BROADCAST_BYTES_BEHIND` bytes of them, wait already; anything else always waits.
    fn hand(&self, command: Command, broadcast: bool) -> Delivery {
        let bytes = broadcast.then(|| match &command {
            Command::Deliver { text, .. } => text.len(),
            Command::Event { .. } => 0,
        });
        let mut behind = self.behind.lock().unwrap();
        let job = if behind.handing {
            Job::Frame(command)
        } else {
            match self.try_send(command) {
                Ok(()) => return Delivery::Queued,
                Err(mpsc::TrySendError::Disconnected(_)) => return Delivery::Stopped,
                Err(mpsc::TrySendError::Full(job)) => job,
            }
        };
        if let Some(bytes) = bytes {
            if behind.broadcasts >= MAX_BROADCASTS_BEHIND
                || behind.broadcast_bytes + bytes > MAX_BROADCAST_BYTES_BEHIND
            {
                return Delivery::Full;
            }
            behind.broadcasts += 1;
            behind.broadcast_bytes += bytes;
        }
        behind.waiting.push_back((job, bytes));
        if !behind.handing {
            let (jobs, waiting) = (self.jobs.clone(), self.behind.clone());
            // Without a thread, what waits goes with the next one handed on.
            behind.handing = thread::Builder::new()
                .name("frame-behind".into())
                .spawn(move || hand_on(&jobs, &waiting))
                .is_ok();
        }
        Delivery::Queued
    }
}

/// Hands what waits behind a frame's queue on, in order, until nothing does.
fn hand_on(jobs: &mpsc::SyncSender<Job>, behind: &Mutex<Behind>) {
    loop {
        let job = {
            let mut behind = behind.lock().unwrap();
            let Some((job, bytes)) = behind.waiting.pop_front() else {
                behind.handing = false;
                return;
            };
            if let Some(bytes) = bytes {
                behind.broadcasts -= 1;
                behind.broadcast_bytes -= bytes;
            }
            job
        };
        if jobs.send(job).is_err() {
            // The frame has stopped: what waited goes with it.
            let mut behind = behind.lock().unwrap();
            behind.waiting.clear();
            behind.broadcasts = 0;
            behind.broadcast_bytes = 0;
            behind.handing = false;
            return;
        }
    }
}

/// Where what the host tells a frame goes. Cloneable, so a host can keep one for each frame it runs.
#[derive(Clone)]
pub struct Inbox {
    queue: Queue,
    /// What you do on the page, and what must not wait behind what the frame streams (`send_ahead`): its own queue, which
    /// the frame takes from before `queue`.
    inputs: mpsc::SyncSender<Command>,
    stopped: Arc<AtomicBool>,
}

impl Inbox {
    /// Hands the frame the JSON of a broadcast, which it parses for its `onBroadcast` listeners. Never waits, and is not
    /// lost while the frame runs and isn't far behind: a frame behind the agent it streams has a full queue for as long
    /// as it is behind (`Reply::lines_in_order`), so a broadcast that finds it full, like a change of a setting, waits on
    /// a thread for room, after any that waited before it, up to `MAX_BROADCASTS_BEHIND` of them and `MAX_BROADCAST_BYTES_BEHIND` bytes.
    pub fn deliver(&self, json: String) -> Delivery {
        if self.stopped.load(Ordering::Relaxed) {
            return Delivery::Stopped;
        }
        let command = Command::Deliver {
            message: Message::Broadcast,
            id: 0,
            text: json,
        };
        self.queue.hand(command, true)
    }

    /// `send` for a message that must not be lost or overtaken, like a session provider's frames: when the frame's queue
    /// is full it waits on a thread for room, after what waited before it, as a broadcast does (`deliver`), so it
    /// is dropped (`Full`) only past `MAX_BROADCASTS_BEHIND` messages or `MAX_BROADCAST_BYTES_BEHIND` bytes waiting.
    pub fn send_in_order(&self, message: Message, id: u32, text: String) -> Delivery {
        if self.stopped.load(Ordering::Relaxed) {
            return Delivery::Stopped;
        }
        self.queue.hand(Command::Deliver { message, id, text }, true)
    }

    /// Tells the frame `message`, with the text its listeners parse. Never waits.
    pub fn send(&self, message: Message, id: u32, text: String) -> Delivery {
        if self.stopped.load(Ordering::Relaxed) {
            return Delivery::Stopped;
        }
        match self.queue.try_send(Command::Deliver { message, id, text }) {
            Ok(()) => Delivery::Queued,
            Err(mpsc::TrySendError::Full(_)) => Delivery::Full,
            Err(mpsc::TrySendError::Disconnected(_)) => Delivery::Stopped,
        }
    }

    /// `send`, ahead of what the frame has queued, as a click goes. For a message from outside what the frame streams, that
    /// someone waits on: a chat behind its agent has a full queue for as long as it is behind, and lost each one.
    pub fn send_ahead(&self, message: Message, id: u32, text: String) -> Delivery {
        self.ahead(Command::Deliver { message, id, text })
    }

    fn ahead(&self, command: Command) -> Delivery {
        if self.stopped.load(Ordering::Relaxed) {
            return Delivery::Stopped;
        }
        match self.inputs.try_send(command) {
            Ok(()) => {}
            Err(mpsc::TrySendError::Full(_)) => return Delivery::Full,
            Err(mpsc::TrySendError::Disconnected(_)) => return Delivery::Stopped,
        }
        // Wakes a frame that waits on its queue. A full queue needs no wake: the frame is busy, and looks at its
        // inputs before the next job.
        let _ = self.queue.jobs.try_send(Job::Wake);
        Delivery::Queued
    }
}

pub struct PageRuntime {
    link: Option<Arc<dyn Link>>,
    inbox: Inbox,
    /// Set when the frame is let go of: its thread ends then.
    closed: Arc<AtomicBool>,
    /// What the host keeps alive for as long as the frame is, like its place among a plugin's frames.
    _attached: Option<Box<dyn Any + Send>>,
    jobs: mpsc::SyncSender<Job>,
}

impl Drop for PageRuntime {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Relaxed);
        let _ = self.jobs.try_send(Job::Wake);
    }
}

impl PageRuntime {
    /// Starts a frame of a plugin on a thread of its own: its main, or one of its pages. It talks to the plugin's
    /// other frames and to its storage through `link`. `source` names the module (see `wasm::MARKER`); anything else
    /// is not a frame this runs.
    pub fn open_plugin(
        source: impl Into<String>,
        role: Role,
        link: Arc<dyn Link>,
        on_event: impl FnMut(Event) + Send + 'static,
    ) -> std::io::Result<Self> {
        let source = source.into();
        match source.strip_prefix(wasm::MARKER) {
            Some(path) => Ok(wasm::open(path, role, link, on_event)),
            None => Err(std::io::Error::other("a frame is a WebAssembly module")),
        }
    }

    /// Keeps `held` alive until the frame is let go of, which is when its thread ends.
    pub fn attach(mut self, held: impl Any + Send) -> Self {
        self._attached = Some(Box::new(held));
        self
    }

    pub fn inbox(&self) -> Inbox {
        self.inbox.clone()
    }

    /// A hidden plugin page pauses focused work without stopping its frame.
    pub fn set_visible(&self, visible: bool) {
        if let Some(link) = &self.link {
            link.set_visible(visible);
        }
    }

    /// Sends the frame an event for the handler it named in its tree. False when it can't take it: it has stopped, or
    /// is too far behind. It goes ahead of the lines and answers the frame has queued, which a streaming agent keeps
    /// coming and each answer builds the whole page for: a click waits for the turn that runs, not for all of them.
    pub fn dispatch(&self, handler: &str, payload: Option<&serde_json::Value>) -> bool {
        let event = Command::Event {
            handler: handler.to_owned(),
            payload: payload.map(ToString::to_string).unwrap_or_default(),
        };
        self.inbox.ahead(event) == Delivery::Queued
    }

    /// Uses up the click or key of yours the page was last handed, if it was just now (`Link::take_user_event`), for
    /// something the page asks of the app in its tree rather than by a call.
    pub fn take_gesture(&self) -> bool {
        self.link.as_ref().is_some_and(|link| link.take_user_event())
    }

    /// `dispatch` for a click, a key press or a pick of yours, which lets the page copy for a moment after, as a
    /// browser's user activation does. Hovers, blurs, typing and scrolling are plain `dispatch`es.
    pub fn dispatch_gesture(&self, handler: &str, payload: Option<&serde_json::Value>) -> bool {
        if let Some(link) = &self.link {
            link.user_event();
        }
        self.dispatch(handler, payload)
    }
}

/// An error as one short text.
fn message(error: impl ToString) -> String {
    error.to_string().chars().take(MAX_MESSAGE_CHARS).collect()
}

fn overran() -> String {
    "the page ran for too long and was stopped".into()
}

#[cfg(test)]
pub(crate) mod tests;

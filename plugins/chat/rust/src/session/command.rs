//! What the chat asks an agent to do, in words no provider owns: a `Command` is one write, and `claude_out` turns it
//! into the line Claude Code reads. A provider that isn't Claude Code reads the same commands another way.

use serde_json::Value;

use crate::usage::Panel;

/// When the agent reads a message of yours.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Delivery {
    /// As a turn of its own, the agent being idle.
    Turn,
    /// At the agent's next step, while it works.
    Next,
    /// At once, the work it is doing put aside.
    Now,
}

/// A question the chat puts to the agent, whose answer fills a part of the page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ask {
    Context,
    Usage,
    Settings,
    /// The models Claude Code offers now, for the model menu as it opens.
    Models,
    /// The usage or context dialog's own read.
    View(Panel),
}

/// A flag of the session that the chat turns on or off.
#[derive(Clone, Debug, PartialEq)]
pub enum Flag {
    /// Which plugins are on: a map of their ids to on or off, whole.
    Plugins(Value),
    Ultracode(bool),
    Fast(bool),
    OutputStyle(String),
}

/// What the chat does to an MCP server.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mcp {
    Toggle(bool),
    Reconnect,
    SignIn,
    SignOut,
}

/// A request the chat makes of the agent, whose answer comes under the request's `id`: a read of its state, a change to
/// it, or a dialog's own request.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    Settings,
    ContextUsage,
    McpStatus,
    SkillsDialog,
    ReloadSkills,
    /// Applies what was turned on or off; not while the agent works.
    ReloadPlugins,
    PermissionRules,
    HooksListing,
    MemoryDialog,
    Status,
    Export,
    /// The plan file.
    Plan,
    /// Moves the call `call` to the background.
    Background { call: String },
    /// A name for the session from `about`, which names nothing.
    SuggestTitle { about: String },
    /// Names the session `title`, the one the chat is in or `session`.
    Rename { title: String, session: Option<String> },
    /// A question beside the conversation, with the earlier ones of the thread as `history` when there are.
    Side { question: String, history: Option<Vec<Value>> },
    Flag(Flag),
    Server { name: String, act: Mcp },
    /// From now on a held message comes with the sender's words.
    PeerDelivery,
    /// Answers the held message `hold`: delivered or dropped, with a rule that does it again (`always`).
    DecideHeld { hold: String, deliver: bool, always: Option<Value> },
    /// Turns remote control on, under `name` when given, or off.
    Remote { on: bool, name: Option<String> },
    /// Has the agent ask the chat before each call it makes, under this callback id, or stop asking (`pass.rs`).
    AskBeforeCalls(Option<&'static str>),
    /// Puts the code back to before your message `uuid`, under an id of the caller's.
    UndoFiles { uuid: String },
}

/// A request to the surface a plugin draws on (the mods): what the chat attaches as, asks to be drawn, and tells of
/// your presses.
#[derive(Clone, Debug, PartialEq)]
pub enum Ui {
    Attach,
    /// Draws `component` for `instance` with `props`.
    Render { component: String, instance: String, props: Value },
    /// What you typed in a field of a plugin's tree, submitted, with the component and instance as in `Change`.
    Submit { plugin: String, handle: u64, value: String, key: String, again: Option<(String, String)> },
    /// What is in a field as you type, with the component and instance to find the field again by when a redraw retires its
    /// handle.
    Change { plugin: String, handle: u64, value: String, key: String, again: Option<(String, String)> },
    Select { plugin: String, handle: u64, value: String, key: String },
    /// A press of a button, or of a link (`href`), numbered `n`.
    Press { plugin: String, handle: u64, key: Option<String>, href: Option<String>, n: u32 },
    Close { pane: String },
    PaneShow { pane: String },
    PaneFocus { pane: Option<String> },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// Your message, stamped `uuid`. `shell` is what a `!` command printed since your last message, which goes along.
    Send { uuid: String, text: String, images: Vec<(String, String)>, shell: String, relayed: bool, delivery: Delivery },
    /// Takes the queued message `uuid` back; `n` numbers the write.
    Cancel { uuid: String, n: u32 },
    /// Stops the turn it is on; `n` numbers the write.
    Interrupt { n: u32 },
    SetModel { model: String, n: u32 },
    SetEffort { effort: String, n: u32 },
    SetMode { mode: String, n: u32 },
    Ask(Ask),
    /// Lets what the question `request` asks go on, with `input` (the one asked, perhaps edited), and rules so it stops asking.
    Allow { request: String, input: Value, rules: Vec<Value> },
    /// Refuses what the question `request` asks, with a `message` the agent reads.
    Deny { request: String, message: String },
    /// Asks which files restoring the code to before your message `uuid` would change; changes none.
    RewindCheck { uuid: String },
    /// Puts the code back to before your message `uuid`.
    RewindCode { uuid: String },
    /// Cuts the conversation back to before your message `uuid`; `seen` is the last message of yours it knows.
    RewindConversation { uuid: String, seen: String },
    ReadTask { id: String },
    StopTask { id: String },
    /// A request of the chat's, answered under `id`.
    Request { id: String, request: Request },
    /// A request to the plugins' surface, answered under `id`.
    Ui { id: String, ui: Ui },
    /// The answer to a question the agent put (`request`): `response` is what that kind of question takes, in the agent's
    /// own shape. `Allow` and `Deny` answer a permission.
    Answer { request: String, response: Value },
    /// Has the agent run `command` in the chat's folder, as a terminal's `!` does.
    Shell { command: String },
    /// What the chat sends as it starts: `mode` to start in, the folder you `trusted`, the `tools` setting and the checklist.
    Open { mode: Option<String>, trusted: Option<String>, tools: Option<String>, checklist: bool },
}

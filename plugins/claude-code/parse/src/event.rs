//! What an agent tells the chat, in words no provider owns, after the `wings.session.v1` board of the Chat view's SDK
//! surface. A provider reads its own lines into `Event`s (`lines::events` for Claude Code) and `Session::apply`
//! shows them. A line no kind here stands for is not an event: the chat ignores it.
//!
//! Where the chat reads Claude Code's own shape of something that has no neutral one yet, the event carries it as a
//! field and says so: `usage` (the token counts of Claude's API), a tool call's `input`, the structured `result` Claude
//! Code adds beside a tool's answer, and `Extension`, the answer to a request only Claude Code has.
//!
//! Each event that makes an item of the conversation names it by an id that stays the same however the provider's lines
//! came: a block of the agent's message is `<message id>/<block index>` (`item`), a tool call is its call id, a message of
//! yours its `uuid`. Claude Code prints each block of a message as a line of its own, live and in a transcript alike, so
//! the index counts the message's blocks across its lines (`lines::Blocks`).
//!
//! The rest, as `frames.rs` sends them as `wings.session.v1` items: a message relayed from elsewhere and one a transcript
//! keeps as an attachment are their line's `uuid`; a subagent's hand-back is `<call>/report`, after the call that handed
//! it back, so its live line and the transcript's entry are one item. Text streamed before its message comes whole is
//! the block it becomes, `<message_start's id>/<blocks started since>` (the count `Blocks` keeps), with its offset in
//! UTF-8 bytes. What the chat adds on its own (a notice, an error, a turn's end, a stop, a divider) is no item: it goes
//! out as a `notice` or `turn.done` frame, which has no id. A source with no id at all (a line written by hand, a user
//! line without a `uuid`) is named after the last item before it that has one, `<that id>+<n>` for the nth since it, or
//! `start+<n>` before any; an item sent again doesn't move that anchor. All of these depend only on the lines and their
//! order, so a session read back names its items as the live one did.

use std::borrow::Cow;

use serde_json::Value;

use crate::{
    Check, Model, SlashCommand,
    dialogs::{AutoFallback, Consent},
    elicitation::Elicitation,
    refusal::Refusal,
    spend::AgentProgress,
    usage::{ContextDetail, Usage},
};

/// A limit's window: its label (`5h`, `week`), the percent used, and when it resets (milliseconds).
#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub label: &'static str,
    pub used: f64,
    pub resets: Option<f64>,
}

/// A background task of the live set.
#[derive(Clone, Debug, PartialEq)]
pub struct LiveTask {
    pub id: String,
    pub kind: String,
    pub description: String,
    /// When it started (ms).
    pub started: Option<u64>,
    pub ambient: bool,
}

/// A tool call the agent waits for you to allow.
#[derive(Clone, Debug, PartialEq)]
pub struct Permission {
    pub request: String,
    pub call: Option<String>,
    /// The subagent the call is in, when it is in one: Claude Code's `agent_id` on the request.
    pub agent: Option<String>,
    pub tool: String,
    pub input: Value,
    /// Rules that would let it go on without asking again; none when one would be broader than the ask itself.
    pub rules: Vec<Value>,
    pub reason: Option<String>,
    pub caution: bool,
    /// Claude Code waits for the answer. Not for a call auto mode blocked in a turn that has ended (`non_blocking`).
    pub waits: bool,
}

/// What a block of a message is as it starts to arrive.
#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Text,
    Thinking,
    /// A tool call, by name.
    Tool(String),
    Other,
}

/// What a rewind restores.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Revert {
    Files,
    Conversation,
}

#[derive(Debug)]
pub enum Event<'a> {
    /// `session.started`: the session's id, the model and permission mode it runs in, and how it is billed.
    Started { id: Option<String>, model: Option<String>, mode: Option<String>, per_token: bool, effort_rewrites_cache: Option<bool> },
    /// The session's name. `chosen` when you gave it, which wins over the one the agent made up.
    Title { text: String, chosen: bool },
    /// What the agent thinks you might say next, or none.
    Suggestion(Option<String>),
    /// `usage`: how much of the plan's windows is used.
    Limits(Vec<Window>),
    /// `thinking`: how many tokens the agent has spent thinking this turn.
    Thinking { tokens: u64 },
    /// The agent's own word on whether it works (`idle`, `running`, `requires_action`).
    State(String),
    /// A message of yours moved on (`queued`, `started`, `completed`, `cancelled`). `scheduled`: it starts a round of a
    /// loop or a scheduled task, with no message of yours.
    Lifecycle { uuid: String, state: String, scheduled: bool },
    /// `tasks`: the live set of background tasks, whole.
    Tasks(Vec<LiveTask>),
    /// The agent no longer needs the answer to `request`.
    Cancelled { request: String },
    /// `permission`.
    Permission(Permission),
    /// An MCP server asks you for details or to open a link.
    Elicitation(Elicitation),
    /// A refusal the agent can try again on another model asks what to do.
    Refusal(Refusal),
    /// The agent asks you to consent to something, such as spending credits on a model.
    Consent(Consent),
    /// The agent asks what to do when auto mode can't go on.
    Fallback(AutoFallback),
    /// `turn.done`: the turn ended. `failed` with what the agent `said` of it (the chat words a plain error when it said
    /// none). `answered` are the uuids of your messages the turn read. `usage` is Claude's own shape of the turn's token
    /// counts, `cost_total` the session's running cost so far, `took_ms` how long the turn took, none for a turn that did
    /// no work of its own.
    TurnDone {
        failed: bool,
        said: Option<String>,
        retryable: bool,
        credential_ends: Option<f64>,
        answered: Vec<String>,
        usage: &'a Value,
        cost_total: Option<f64>,
        took_ms: Option<f64>,
    },
    /// `models`: the models the agent offers.
    Models(Vec<Model>),
    /// `commands`: the slash commands the agent has, whole.
    Commands(Vec<SlashCommand>),
    /// The answer to the request for usage: how much of the plan's windows is used, which may be none.
    LimitsRead(Vec<Window>),
    /// The answer to the Usage dialog's request: what it shows (none when the answer had no usage in it) and the windows,
    /// or what the agent said when it failed.
    UsageView(Result<(Option<Usage>, Vec<Window>), String>),
    /// The answer to the request for how full the context window is: the tokens in it and how many it holds.
    ContextRead { used: u64, most: u64 },
    /// The answer to the Context dialog's request: what it shows (none when the answer had no context in it), or what the
    /// agent said when it failed.
    ContextView(Result<Option<ContextDetail>, String>),
    /// What restoring the code before your message `uuid` would change, from the dry run, or why it can't.
    RevertCheck { uuid: String, check: Result<Check, String> },
    /// The rewind dialog's request to restore `what` came back: `failed` with why, or it worked. `target` is the message
    /// the conversation was cut before and `prefill` its text to send again, when the agent says. `busy` when it failed only
    /// because the turn isn't over yet, so asking again soon can work.
    Reverted { what: Revert, failed: Option<String>, busy: bool, target: Option<String>, prefill: Option<String> },
    /// The agent took or refused (`failed`, with why) the name asked for by the rename request `request`.
    Renamed { request: u32, failed: Option<String> },
    /// The answer to a request only Claude Code has, which the parts of the chat that made it read for themselves: its
    /// `control_response`, whole.
    Extension { id: String, response: &'a Value },
    /// A block of a message starts to arrive.
    BlockStarted(Block),
    /// The block that was arriving is complete.
    BlockStopped,
    /// `text.delta`: more of the text that is being written.
    TextDelta(String),
    /// More of the input of the tool call that is being written (a part of its JSON).
    ToolInput(String),
    /// The agent's request went out, which restarts the prompt cache's clock. `usage` is Claude's own shape.
    RequestSent { id: Option<String>, usage: &'a Value },
    /// More of the message's token counts (`usage` in Claude's own shape).
    UsageUpdate(&'a Value),
    /// A message of the agent's, whole: the model that wrote it, its id and `usage` (Claude's own shape), and `at` when it
    /// was written when a transcript says. Its blocks follow as `Said`, `Thought`, `ToolStarted` and `Pictures`.
    Assistant { id: Option<String>, model: Option<String>, usage: &'a Value, at: Option<f64> },
    /// A block of text the agent wrote, the item `item`.
    Said { item: String, text: String, at: Option<f64> },
    /// A block of the agent's thinking, the item `item`, and how long it took (ms) when the line says.
    Thought { item: String, text: String, took: Option<u64> },
    /// `tool.started`: a call, by its id and tool name; the id is its item's. `input` is the tool's arguments as Claude
    /// Code names them: the tool pictures and the checklist read it.
    ToolStarted { id: String, name: String, input: &'a Value, at: Option<f64> },
    /// Pictures the agent's message holds, the item `item`.
    Pictures { item: String, pictures: Vec<String> },
    /// `tool.output` and `tool.done`: what the call `id` printed, its `images` (up to the most the chat shows) and whether it
    /// `failed`; `at` is when, when a transcript says.
    ToolOutput { id: String, output: String, images: Vec<String>, failed: bool, at: Option<f64> },
    /// `user.message`: a message of yours as the conversation holds it. `uuid` names it (its item) and `parent` what it
    /// followed. When it answers tool calls (its `tool_result` blocks), `result` is the structured result Claude Code adds
    /// beside them in its own shape, read by the chat's readers of particular tools; `replayed` when it came from a
    /// transcript (`toolUseResult` there, `tool_use_result` on the stream), which a session started again has no live
    /// state behind.
    UserMessage { content: Cow<'a, Value>, uuid: Option<String>, parent: Option<String>, result: &'a Value, replayed: bool },
    /// A message of yours or a task's notice that a session read back holds as an attachment of the turn that read it;
    /// `uuid` names the attachment's entry (its item).
    Attached { content: &'a Value, uuid: Option<String> },
    /// The agent read one of your messages again (`uuid`), with its `content` (a string, or blocks when it has pictures);
    /// `yours` unless a scheduled task or a channel made it. What a `!` command printed comes this way too.
    Echo { uuid: String, content: &'a Value, yours: bool },
    /// Text another session or a channel sent, from `from`; `uuid` names the line that carried it (its item).
    Relayed { from: String, said: String, uuid: Option<String> },
    /// A subagent's report to this chat, once per call.
    HandedBack { from: String, name: String, text: String, note: Option<String>, call: String, at: Option<f64> },
    /// A command that failed.
    Failure(String),
    /// The conversation was compacted here, as a transcript's entry `uuid` with the summary says it.
    Compacted { uuid: Option<String> },
    /// The conversation was rewound to before your message `uuid`; the rest of the transcript is what was cut.
    Rewound { uuid: String },
    /// A background task started, under the call `call` when it says.
    TaskStarted { task: String, call: Option<String> },
    /// How far the subagent of the call `call` (or of the task `task`'s first call) has got.
    TaskProgress { task: Option<String>, call: Option<String>, progress: AgentProgress },
    /// The background task `task` ended with `status`.
    TaskEnded { task: String, status: String },
    /// The notice that the background task `task` ended with `status`: its `summary`, whether that is `report` of its
    /// work, and the call it was started under when it says.
    TaskNotice { task: String, status: String, summary: String, report: bool, call: Option<String> },
}

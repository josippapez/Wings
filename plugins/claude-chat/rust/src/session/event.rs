//! What an agent tells the chat, in words no provider owns, after the `wings.session.v1` board of the Chat view's SDK
//! surface. A provider reads its own lines into `Event`s (`claude_in::events` for Claude Code) and `Session::apply`
//! shows them. A line no kind here stands for is not an event: the chat ignores it.
//!
//! Where the chat reads Claude Code's own shape of something that has no neutral one yet, the event carries it as a
//! field and says so: `usage` (the token counts of Claude's API), a tool call's `input`, the `line` of a user message
//! (read for a tool result's structured data), and `Reply`, the answer to one of the chat's own requests.

use std::borrow::Cow;

use serde_json::Value;

use crate::{
    dialogs::{AutoFallback, Consent},
    elicitation::Elicitation,
    refusal::Refusal,
    spend::AgentProgress,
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
    pub ambient: bool,
}

/// A tool call the agent waits for you to allow.
#[derive(Clone, Debug, PartialEq)]
pub struct Permission {
    pub request: String,
    pub call: Option<String>,
    pub tool: String,
    pub input: Value,
    /// Rules that would let it go on without asking again; none when one would be broader than the ask itself.
    pub rules: Vec<Value>,
    pub reason: Option<String>,
    pub caution: bool,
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
    /// The reply to one of the chat's own requests (`Command`s that ask something): Claude Code's `control_response`,
    /// whole, which each of the chat's parts reads for the request it made.
    Reply(&'a Value),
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
    /// A block of text the agent wrote.
    Said { text: String, at: Option<f64> },
    /// A block of the agent's thinking.
    Thought { text: String },
    /// `tool.started`: a call, by its id and tool name. `input` is the tool's arguments as Claude Code names them: the
    /// tool pictures and the checklist read it.
    ToolStarted { id: String, name: String, input: &'a Value, at: Option<f64> },
    /// Pictures the agent's message holds.
    Pictures(Vec<String>),
    /// `tool.output` and `tool.done`: what the call `id` printed, its `images` (up to the most the chat shows) and whether it
    /// `failed`; `at` is when, when a transcript says.
    ToolOutput { id: String, output: String, images: Vec<String>, failed: bool, at: Option<f64> },
    /// `user.message`: a message of yours as the conversation holds it. `uuid` and `parent` name it and what it followed. `line` is Claude Code's whole line, which the readers of a tool call's `tool_use_result` take.
    UserMessage { content: Cow<'a, Value>, uuid: Option<String>, parent: Option<String>, line: &'a Value },
    /// A message of yours or a task's notice that a session read back holds as an attachment of the turn that read it.
    Attached { content: &'a Value },
    /// The agent read one of your messages again (`uuid`); `text` when it is what a `!` command printed.
    Echo { uuid: String, text: Option<String> },
    /// Text another session or a channel sent, from `from`.
    Relayed { from: String, said: String },
    /// A subagent's report to this chat, once per call.
    HandedBack { from: String, name: String, text: String, note: Option<String>, call: String, at: Option<f64> },
    /// A command that failed.
    Failure(String),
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

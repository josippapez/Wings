//! What an agent tells the chat, in words no provider owns, after the `wings.session.v1` board of the Chat view's SDK
//! surface. A provider reads its own lines into `Event`s (`claude_in::events` for Claude Code) and `Session::apply`
//! shows them. A line no kind here stands for yet comes through as `Line`, which the Claude Code reader still takes whole.

use serde_json::Value;

use crate::{elicitation::Elicitation, refusal::Refusal};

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
    /// A Claude Code line the chat reads whole, for the kinds above that stand for it (messages, tool calls, results,
    /// replies to the chat's own requests, dialogs, hand-backs, notices).
    Line(&'a Value),
}

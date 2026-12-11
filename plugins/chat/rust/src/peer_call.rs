//! What a call that messages another agent or opens a chat for one says (`peers.rs` draws it).

use serde_json::Value;

/// The tool that sends another agent a message, and the one that opens a chat for one, by Claude Code's names.
pub const SEND: &str = "mcp__wings__send_to_agent";
pub const OPEN: &str = "mcp__wings__chat__open_chat";
/// Claude Code's own tool for a follow-up to a helper (or another session).
pub const HELPER: &str = "SendMessage";

/// What a `send_to_agent` or `open_chat` call said, from its input.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Call {
    /// An `open_chat` call, which starts the chat, and not a `send_to_agent`.
    pub opens: bool,
    /// The pane or tab it was sent to. For an `open_chat`, the tab it opened comes from its result.
    pub target: String,
    pub message: String,
    pub project: String,
    pub agent: String,
    /// A `SendMessage` to a helper: `target` is its `to`, a name or an agent id.
    pub helper: bool,
}

impl Call {
    pub fn parse(tool: &str, input: &Value) -> Call {
        let text = |key: &str| input[key].as_str().unwrap_or_default().to_owned();
        if tool == OPEN {
            Call { opens: true, target: String::new(), message: text("prompt"), project: text("project"), agent: text("agent"), helper: false }
        } else if tool == HELPER {
            Call { helper: true, target: text("to"), message: text("message"), ..Call::default() }
        } else {
            Call { opens: false, target: text("pane_id"), message: text("message"), ..Call::default() }
        }
    }
}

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
    /// The usage or context dialog's own read.
    View(Panel),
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
    /// What the chat sends as it starts: `mode` to start in, the folder you `trusted`, the `tools` setting and the checklist.
    Open { mode: Option<String>, trusted: Option<String>, tools: Option<String>, checklist: bool },
}

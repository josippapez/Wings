//! What the page asks of whatever runs the session: the message box's send and queue, Stop, and the mode and model menus.
//! Each answers the commands to write (`Command`), and keeps in the session what the page shows of it at once (the message
//! sent, the model picked). The page calls this and never writes a line itself; `ClaudeCode` is the one provider here, and
//! writes its commands as the lines `claude -p --input-format stream-json` reads (`claude_out::encode`). Another provider
//! (WIN-505, WIN-506) answers the same calls with its own.

use super::command::Command;
use super::*;

/// A message the chat sends: its words, the pictures sent with it (media type and base64) and `relayed`, that it is another
/// agent's text and not what you typed.
#[derive(Clone, Debug, Default)]
pub struct Outgoing {
    pub text: String,
    pub images: Vec<(String, String)>,
    pub relayed: bool,
}

impl Outgoing {
    /// A message of plain words, as you typed them.
    pub fn text(text: impl Into<String>) -> Self {
        Self { text: text.into(), ..Self::default() }
    }
}

/// What a write to the agent is known by: when it was made (`stamp`, the time in milliseconds) and the chat's count of
/// writes (`n`). The plugin has no randomness, so a message's uuid is made from these, and must differ from the ones of this
/// session's earlier starts, which share its transcript.
#[derive(Clone, Copy, Debug)]
pub struct WriteId {
    pub stamp: u64,
    pub n: u32,
}

/// The page's calls on the agent behind a session. An empty answer is nothing to write: a message not queued, a model
/// already in use.
pub trait Provider {
    /// Whether the agent works on a turn, so a message sent now waits for its end.
    fn working(&self) -> bool;
    /// Sends `message` as yours, shown at once.
    fn send(&mut self, message: Outgoing, id: WriteId) -> Vec<Command>;
    /// Queues a message while the agent works: it goes in at the agent's next step, as one typed in a terminal does.
    fn queue(&mut self, message: Outgoing, id: WriteId) -> Vec<Command>;
    /// Sends `message` at once when the agent is idle, else queues it, as a click on a button does what typing it would.
    fn say(&mut self, message: Outgoing, id: WriteId) -> Vec<Command> {
        match self.working() {
            true => self.queue(message, id),
            false => self.send(message, id),
        }
    }
    /// Takes the queued message `uuid` back.
    fn unqueue(&mut self, uuid: &str, n: u32) -> Vec<Command>;
    /// Has the agent read the queued message `uuid` at once.
    fn send_now(&mut self, uuid: &str, stamp: u64, n: u32) -> Vec<Command>;
    /// Stops the turn it is on.
    fn interrupt(&mut self, n: u32) -> Vec<Command>;
    /// Switches to `model`, from the menu's Model group.
    fn pick_model(&mut self, model: &str, n: u32) -> Vec<Command>;
    /// Sets how hard it thinks, from the menu's Effort group.
    fn pick_effort(&mut self, effort: &str, n: u32) -> Vec<Command>;
    /// Switches the permission mode.
    fn set_mode(&mut self, mode: &str, n: u32) -> Vec<Command>;
    /// Starts a chat on the model and effort last picked under its account.
    fn restore_choice(&mut self, model: Option<&str>, effort: Option<&str>, n: u32) -> Vec<Command>;
}

/// Claude Code, which the chat runs itself: the session's own state and commands.
pub struct ClaudeCode<'a>(pub &'a mut Session);

impl Provider for ClaudeCode<'_> {
    fn working(&self) -> bool {
        self.0.working
    }

    fn send(&mut self, message: Outgoing, id: WriteId) -> Vec<Command> {
        self.0.send_commands(&message.text, &message.images, id.stamp, id.n, message.relayed)
    }

    fn queue(&mut self, message: Outgoing, id: WriteId) -> Vec<Command> {
        self.0.queue_commands(&message.text, message.images, id.stamp, id.n, message.relayed)
    }

    fn unqueue(&mut self, uuid: &str, n: u32) -> Vec<Command> {
        self.0.unqueue_commands(uuid, n)
    }

    fn send_now(&mut self, uuid: &str, stamp: u64, n: u32) -> Vec<Command> {
        self.0.send_now_commands(uuid, stamp, n)
    }

    fn interrupt(&mut self, n: u32) -> Vec<Command> {
        self.0.interrupt_commands(n)
    }

    fn pick_model(&mut self, model: &str, n: u32) -> Vec<Command> {
        self.0.pick_model_commands(model, n)
    }

    fn pick_effort(&mut self, effort: &str, n: u32) -> Vec<Command> {
        self.0.pick_effort_commands(effort, n)
    }

    fn set_mode(&mut self, mode: &str, n: u32) -> Vec<Command> {
        self.0.set_mode_commands(mode, n)
    }

    fn restore_choice(&mut self, model: Option<&str>, effort: Option<&str>, n: u32) -> Vec<Command> {
        self.0.restore_choice_commands(model, effort, n)
    }
}

impl Session {
    /// The agent behind this session, for the calls the page makes of it.
    pub fn provider(&mut self) -> ClaudeCode<'_> {
        ClaudeCode(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::command::{Ask, Delivery};

    /// The page's calls answer commands, which `encode` writes as the lines the same calls on the session always did.
    #[test]
    fn the_providers_calls_answer_the_commands_the_session_writes() {
        let mut session = Session::default();
        let sent = session.provider().send(Outgoing::text("hello"), WriteId { stamp: 7, n: 1 });
        assert!(matches!(&sent[..], [Command::Send { text, delivery: Delivery::Turn, .. }, Command::Ask(Ask::Usage), Command::Ask(Ask::Context)] if text == "hello"));
        let mut other = Session::default();
        assert_eq!(super::super::claude_out::encode_all(sent), other.send("hello", &[], 7, 1));
        assert!(session.provider().unqueue("nobody", 2).is_empty(), "nothing queued, nothing to write");
        assert!(session.provider().pick_model("not-listed", 3).is_empty());
        assert!(matches!(&session.provider().interrupt(4)[..], [Command::Interrupt { n: 4 }]));
        assert!(session.stopping, "and the session shows it stops");
    }

    /// `say` sends while the agent is idle and queues while it works.
    #[test]
    fn say_sends_when_idle_and_queues_while_the_agent_works() {
        let mut session = Session::default();
        let first = session.provider().say(Outgoing::text("one"), WriteId { stamp: 1, n: 1 });
        assert!(matches!(&first[..], [Command::Send { delivery: Delivery::Turn, .. }, ..]));
        assert!(session.working && session.queued.is_empty());
        let second = session.provider().say(Outgoing::text("two"), WriteId { stamp: 2, n: 2 });
        assert!(matches!(&second[..], [Command::Send { delivery: Delivery::Next, .. }]));
        assert_eq!(session.queued.len(), 1);
    }
}

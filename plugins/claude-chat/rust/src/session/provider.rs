//! What the page asks of whatever runs the session: the message box's send and queue, Stop, and the mode and model menus.
//! Each answers the commands to write (`Command`), and keeps in the session what the page shows of it at once (the message
//! sent, the model picked). The page calls this and never writes a line itself; `ClaudeCode` is the one provider here, and
//! writes its commands as the lines `claude -p --input-format stream-json` reads (`claude_out::encode`). Another provider
//! (WIN-505, WIN-506) answers the same calls with its own.

use super::command::Command;
use super::*;

/// The page's calls on the agent behind a session. An empty answer is nothing to write: a message not queued, a model
/// already in use.
pub trait Provider {
    /// Sends `text` and the pictures `images` (media type and base64) as your message, shown at once. `relayed`: it is
    /// another agent's text, not what you typed.
    fn send(&mut self, text: &str, images: &[(String, String)], stamp: u64, n: u32, relayed: bool) -> Vec<Command>;
    /// Queues a message while the agent works.
    fn queue(&mut self, text: &str, images: Vec<(String, String)>, stamp: u64, n: u32, relayed: bool) -> Vec<Command>;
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
    fn send(&mut self, text: &str, images: &[(String, String)], stamp: u64, n: u32, relayed: bool) -> Vec<Command> {
        self.0.send_commands(text, images, stamp, n, relayed)
    }

    fn queue(&mut self, text: &str, images: Vec<(String, String)>, stamp: u64, n: u32, relayed: bool) -> Vec<Command> {
        self.0.queue_commands(text, images, stamp, n, relayed)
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
        let sent = session.provider().send("hello", &[], 7, 1, false);
        assert!(matches!(&sent[..], [Command::Send { text, delivery: Delivery::Turn, .. }, Command::Ask(Ask::Usage), Command::Ask(Ask::Context)] if text == "hello"));
        let mut other = Session::default();
        assert_eq!(super::super::claude_out::encode_all(sent), other.send("hello", &[], 7, 1));
        assert!(session.provider().unqueue("nobody", 2).is_empty(), "nothing queued, nothing to write");
        assert!(session.provider().pick_model("not-listed", 3).is_empty());
        assert!(matches!(&session.provider().interrupt(4)[..], [Command::Interrupt { n: 4 }]));
        assert!(session.stopping, "and the session shows it stops");
    }
}

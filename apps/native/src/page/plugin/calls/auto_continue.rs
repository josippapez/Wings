//! `autoContinue`: whether a Claude chat goes on by itself once its usage limit resets, for every chat or for one session.
//! The person turns it on with a click, and Wings keeps it in its own data, where no plugin writes: with it on, a chat may
//! arm one fixed message without a click (`processArm`).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Shared, to_json};
use crate::page::{plugin::env::Access, runtime::Reply};

const FILE: &str = "auto-continue.json";

/// The one message a chat may arm by itself, what Claude Code's terminal sends once a usage limit has reset.
pub(super) const CONTINUE: &str = "Your claude.ai usage limit has reset. Continue the task you were working on when the limit was reached; do not repeat work that is already complete.";

/// The most sessions with a choice of their own: the oldest choice goes.
const SESSIONS_MOST: usize = 500;

#[derive(Default, Serialize, Deserialize)]
struct Record {
    all: bool,
    /// The sessions set apart from `all`, the newest choice last.
    sessions: Vec<(String, bool)>,
}

impl Record {
    fn of(&self, session: &str) -> Option<bool> {
        self.sessions.iter().find(|(id, _)| id == session).map(|(_, on)| *on)
    }
}

/// Whether the call changes the choice to anything but off, which waits for your click.
pub(in crate::page::plugin) fn needs_click(method: &str, params: &Value) -> bool {
    method == "autoContinue" && params["action"] == "set" && params["on"] != false
}

impl Shared {
    fn auto_continue_file(&self) -> PathBuf {
        self.config.root.parent().unwrap_or(&self.config.root).join(FILE)
    }

    fn auto_continue_record(&self) -> Record {
        std::fs::read(self.auto_continue_file()).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
    }

    /// Wings' own chat, the built-in plugin that asks for `sessionChat`, which is all that continues by itself.
    fn is_chat(&self, access: &Access) -> bool {
        access.builtin && wings_plugins::permissions::may_use_session_chat(&access.plugin)
    }

    /// Whether `processArm`'s params arm the one message a chat continues with, in a session the person lets go on by
    /// itself.
    pub(in crate::page::plugin) fn may_continue(&self, params: &Value) -> bool {
        let Some(session) = params["session"].as_str() else { return false };
        if params["text"] != CONTINUE || !self.access.as_ref().is_some_and(|access| self.is_chat(access)) {
            return false;
        }
        self.continues(session)
    }

    /// Whether the person lets `session` go on by itself.
    pub(in crate::page::plugin) fn continues(&self, session: &str) -> bool {
        let record = self.auto_continue_record();
        record.of(session).unwrap_or(record.all)
    }

    /// `get` answers `{ all, session }`, `session` null for one with no choice of its own; `set` takes `on` for `session`,
    /// or for every chat without one, where null takes a session's own choice away.
    pub(super) fn auto_continue_call(&self, access: &Access, params: &Value, reply: Reply) {
        if !self.is_chat(access) {
            return reply.err(format!("{} may not continue chats by itself", self.config.id));
        }
        let session = match &params["session"] {
            Value::Null => None,
            Value::String(id) if (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') => Some(id.as_str()),
            _ => return reply.err("autoContinue's session is a Claude Code session id or null".into()),
        };
        let mut record = self.auto_continue_record();
        if params["action"] == "set" {
            match (session, &params["on"]) {
                (None, Value::Bool(on)) => record.all = *on,
                (Some(id), on @ (Value::Bool(_) | Value::Null)) => {
                    record.sessions.retain(|(known, _)| known != id);
                    record.sessions.extend(on.as_bool().map(|on| (id.to_owned(), on)));
                    let over = record.sessions.len().saturating_sub(SESSIONS_MOST);
                    record.sessions.drain(..over);
                }
                _ => return reply.err("autoContinue set takes on, true or false, or null for a session".into()),
            }
            if let Err(error) = write(&self.auto_continue_file(), &record) {
                return reply.err(format!("Couldn't save the choice: {error}"));
            }
        }
        reply.done(to_json(&json!({ "all": record.all, "session": session.and_then(|id| record.of(id)) })));
    }
}

/// Written whole beside the file and renamed over it, so a crash leaves the old choice or the new.
fn write(file: &std::path::Path, record: &Record) -> std::io::Result<()> {
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let part = file.with_extension("json.part");
    std::fs::write(&part, serde_json::to_vec(record)?)?;
    std::fs::rename(&part, file)
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::CONTINUE;
    use crate::page::plugin::testing::{Caller, Heard, Rig, plugin};

    fn chat(id: &str, builtin: bool) -> Rig {
        chat_asking(id, builtin, true)
    }

    fn chat_asking(id: &str, builtin: bool, session_chat: bool) -> Rig {
        let rig = Rig::with(plugin(json!({ "id": id, "permissions": { "processes": ["cat []"], "sessionChat": session_chat } })), builtin, vec![]);
        *rig.env.projects.lock().unwrap() = vec![tmp()];
        rig
    }

    fn tmp() -> std::path::PathBuf {
        std::env::temp_dir().canonicalize().unwrap()
    }

    const CLICK: &str = "A page can let a chat continue by itself only right after you click or type in it";

    #[test]
    fn only_wings_own_chat_is_let_continue_by_itself_and_only_after_a_click() {
        let all = json!({ "action": "set", "on": true });
        for rig in [chat("claude-chat", false), chat_asking("claude-chat", true, false), chat_asking("probe", true, false)] {
            assert!(Caller::start(&rig.host).call_after_click("autoContinue", all.clone()).unwrap_err().contains("may not continue chats"));
        }
        // The chat is found by `sessionChat`, not by its id.
        let other = chat("session-chat", true);
        assert_eq!(Caller::start(&other.host).call_after_click("autoContinue", all.clone()), Ok(json!({ "all": true, "session": null })));
        let rig = chat("claude-chat", true);
        let page = Caller::start(&rig.host);
        let get = json!({ "action": "get", "session": "s-1" });
        assert_eq!(page.call("autoContinue", get.clone()), Ok(json!({ "all": false, "session": null })));
        assert_eq!(page.call("autoContinue", all.clone()), Err(CLICK.into()));
        assert_eq!(page.call("autoContinue", json!({ "action": "set", "session": "s-1", "on": null })), Err(CLICK.into()), "back to every chat's choice may turn it on");
        assert_eq!(page.call_after_click("autoContinue", all), Ok(json!({ "all": true, "session": null })));
        // Off only narrows, so it needs no click, and a session's choice wins.
        assert_eq!(page.call("autoContinue", json!({ "action": "set", "session": "s-1", "on": false })), Ok(json!({ "all": true, "session": false })));
        assert_eq!(page.call("autoContinue", get), Ok(json!({ "all": true, "session": false })));
        assert!(page.call("autoContinue", json!({ "action": "get", "session": "../x" })).is_err());
    }

    /// The card at a hit limit waited for a click on "Continue when it resets" each time.
    #[test]
    fn a_chat_let_continue_arms_only_the_one_message_without_a_click() {
        let rig = chat("claude-chat", true);
        let page = Caller::start(&rig.host);
        page.send("spawn", json!({ "token": "chat", "program": "cat", "args": [], "cwd": tmp() }));
        let refused = Err("A page can write to a program only right after you click or type in it".to_owned());
        let arm = |text: &str, session: Value| json!({ "token": "chat", "text": text, "at": 1_000.0, "session": session });
        assert_eq!(page.call("processArm", arm(CONTINUE, json!("s-1"))), refused, "off");
        page.call_after_click("autoContinue", json!({ "action": "set", "session": "s-1", "on": true })).unwrap();
        assert_eq!(page.call("processArm", arm("Delete everything", json!("s-1"))), refused, "another message");
        for other in [json!("s-2"), Value::Null] {
            assert_eq!(page.call("processArm", arm(CONTINUE, other)), refused, "another session");
        }
        assert_eq!(page.call("processArm", arm(CONTINUE, json!("s-1"))), Ok(Value::Null));
        // Taken back, so what is armed already isn't what lets the next through.
        page.call("processArm", json!({ "token": "chat", "text": null })).unwrap();
        // What it armed goes only while it is on.
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as f64;
        let due = json!({ "token": "chat", "text": CONTINUE, "at": now - 1_000.0, "session": "s-1" });
        assert_eq!(page.call("processArm", due), Ok(Value::Null));
        page.call("autoContinue", json!({ "action": "set", "session": "s-1", "on": false })).unwrap();
        let message = json!({ "type": "user", "message": { "role": "user", "content": CONTINUE } }).to_string();
        assert_eq!(page.call("processWrite", json!({ "token": "chat", "text": format!("{message}\n") })), refused, "armed, then turned off");
        page.call("processArm", json!({ "token": "chat", "text": null })).unwrap();
        assert_eq!(page.call("processArm", arm(CONTINUE, json!("s-1"))), refused, "off again");
        page.call_after_click("autoContinue", json!({ "action": "set", "on": true })).unwrap();
        assert_eq!(page.call("processArm", arm(CONTINUE, json!("s-1"))), refused, "the session's own choice wins");
        assert_eq!(page.call("processArm", arm(CONTINUE, json!("s-2"))), Ok(Value::Null));
        page.send("processStop", json!({ "token": "chat" }));
        let _: Heard = page.next();
    }

    /// What the chat sends is the message Wings lets it arm.
    #[test]
    fn the_chat_continues_with_the_message_wings_lets_it_arm() {
        assert!(include_str!("../../../../../../plugins/claude-chat/rust/src/limit_wait.rs").contains(CONTINUE));
    }
}

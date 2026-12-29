//! Your message straight to a subagent, with no turn of the main agent. Claude Code (2.1.358) refuses `send_task_message` in
//! a chat, but a mod may send to a subagent, one that runs or one that has finished, which the message wakes. The Claude Code
//! plugin ships that mod (`claude-code/mod`) and has Claude Code load it. The chat asks for the mod's pane, which it never
//! shows, and submits its field with the message (`ui_input`), which Claude Code takes while the main agent works. A
//! session without the mod has the main agent pass the message on instead (`subagents::relay_write`). Your approval of a call
//! auto mode blocked goes the same way (`pass.rs`).

use serde_json::{Value, json};

use crate::{
    mods::{INPUT, Mods},
    session::{Ui, ui},
};

/// The mod's name and its pane's.
pub const PANE: &str = "wings-direct";

/// A message on its way to a subagent.
#[derive(Clone, Debug, PartialEq)]
pub struct Told {
    request: String,
    pub agent: String,
    pub name: String,
    pub text: String,
    /// The blocked call it allows, by its id, when it is that and not a message of yours.
    pub allows: Option<String>,
}

#[derive(Debug, Default)]
pub struct Direct {
    waiting: Vec<Told>,
    /// The messages Claude Code has answered: that the subagent has it, or why not.
    pub settled: Vec<(Told, Result<(), String>)>,
}

impl Mods {
    /// The mod's field, once Claude Code has drawn its pane.
    fn direct_field(&self) -> Option<&Value> {
        self.trees.get(PANE)?["children"].as_array()?.iter().find(|node| node["type"] == "Input" && node["press"]["plugin"] == PANE)
    }

    /// Whether your message goes straight to a subagent here.
    pub fn is_direct(&self) -> bool {
        self.direct_field().is_some()
    }

    /// The request that sends `text` to the subagent `agent`, which `name` says what it is for, numbered `n`. None without
    /// the mod.
    pub fn tell(&mut self, agent: &str, name: &str, text: &str, n: u32) -> Option<String> {
        self.hand_over(json!({ "to": agent, "name": name, "text": text }), None, n)
    }

    /// `tell`, for `text` that allows a call auto mode blocked: its id, and the `tool` and `input` that must be allowed by now,
    /// which the mod asks Claude Code first. An error, sending nothing, when they aren't.
    pub fn tell_allowed(&mut self, agent: &str, name: &str, text: &str, (id, call): (&str, Value), n: u32) -> Option<String> {
        self.hand_over(json!({ "to": agent, "name": name, "text": text, "call": call }), Some(id.to_owned()), n)
    }

    fn hand_over(&mut self, message: Value, allows: Option<String>, n: u32) -> Option<String> {
        let field = self.direct_field()?;
        let (handle, key) = (field["press"]["handle"].as_u64()?, field["props"]["key"].as_str()?.to_owned());
        let request = format!("{INPUT}{PANE}-{n}");
        let said = |key: &str| message[key].as_str().unwrap_or_default().to_owned();
        let again = Some(("Pane".to_owned(), PANE.to_owned()));
        self.direct.waiting.push(Told { request: request.clone(), agent: said("to"), name: said("name"), text: said("text"), allows });
        Some(ui(&request, Ui::Submit { plugin: PANE.to_owned(), handle, value: message.to_string(), key, again }))
    }

    /// Takes in Claude Code's answer to the request `id` of `tell`: an error is why the mod couldn't send.
    pub fn told(&mut self, id: &str, response: &Value) {
        let Some(at) = self.direct.waiting.iter().position(|told| told.request == id) else {
            return;
        };
        let sent = match response["subtype"] == "success" && response["response"]["handled"] == true {
            true => Ok(()),
            false => Err(response["error"].as_str().unwrap_or("Claude Code didn't take the message.").to_owned()),
        };
        self.direct.settled.push((self.direct.waiting.remove(at), sent));
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::session::Session;

    /// The mod's pane as Claude Code 2.1.358 answered it.
    pub fn loaded(session: &mut Session) {
        let tree = json!({ "type": "Box", "children": [{ "type": "Input", "props": { "key": "message", "value": "" }, "press": { "plugin": PANE, "handle": 116512550 } }], "part": { "plugin": PANE } });
        assert!(session.mods.answered("ui-render-wings-direct-1", &json!({ "subtype": "success", "response": { "tree": tree, "hooked": true } })));
    }

    #[test]
    fn a_message_goes_through_the_mods_field_and_settles_with_claude_codes_answer() {
        let mut session = Session::default();
        assert_eq!(session.mods.tell("a1", "count lines", "hi", 1), None, "no mod, no direct way");
        // Without the mod Claude Code draws the pane itself.
        session.mods.answered("ui-render-wings-direct-1", &json!({ "subtype": "success", "response": { "tree": { "type": "engine", "ref": 0 } } }));
        assert!(!session.mods.is_direct());
        loaded(&mut session);
        let sent: Value = serde_json::from_str(session.mods.tell("a1", "count lines", "hi", 7).unwrap().trim()).unwrap();
        assert_eq!(sent["request_id"], "ui-input-wings-direct-7");
        let request = &sent["request"];
        assert_eq!((&request["subtype"], &request["kind"], &request["key"], &request["component"], &request["instance_id"]), (&json!("ui_input"), &json!("submit"), &json!("message"), &json!("Pane"), &json!(PANE)));
        assert_eq!(serde_json::from_str::<Value>(request["value"].as_str().unwrap()).unwrap(), json!({ "to": "a1", "name": "count lines", "text": "hi" }));
        session.mods.tell("a2", "gone", "ho", 8).unwrap();
        session.mods.answered("ui-input-wings-direct-8", &json!({ "subtype": "error", "error": "Agent \"a2\" could not be resumed" }));
        session.mods.answered("ui-input-wings-direct-7", &json!({ "subtype": "success", "response": { "handled": true, "element": "message" } }));
        let settled: Vec<_> = session.mods.direct.settled.iter().map(|(told, how)| (told.agent.as_str(), how.clone())).collect();
        assert_eq!(settled, [("a2", Err("Agent \"a2\" could not be resumed".into())), ("a1", Ok(()))]);
    }
}

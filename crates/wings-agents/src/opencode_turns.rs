//! The turns of an OpenCode session, told the way Claude Code's hooks tell them, so a plugin that records a turn from
//! `UserPromptSubmit`, `PreToolUse` and `Stop` records an OpenCode one without knowing OpenCode.
//!
//! OpenCode's event stream says when a session's execution starts and ends and which tools it ran, but not the
//! folder, the prompt or the closing words. `Tracker` turns the events into `Raw` signals (work per event, nothing
//! more), and `Resolver` fills each in from the service's REST api, off the thread that reads the stream.

use std::collections::HashMap;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::opencode::{Api, parse_session, plausible_id};

/// The tools whose input Claude's hooks have a shape for. Any other tool is nothing to a plugin.
const TOOLS: [&str; 4] = ["edit", "write", "patch", "shell"];
/// Tool calls that began and have not been called yet. Normally a handful; a stream that loses the `called` of many
/// calls (a lost connection) starts over rather than grows.
const MAX_PENDING: usize = 256;

/// What the stream said about a session's turn, before the service is asked for the rest.
#[derive(Debug, Clone, PartialEq)]
pub enum Raw {
    Started(String),
    /// A tool call whose input is known: its OpenCode name (`edit`, `write`, `patch`, `shell`) and input.
    Tool { session: String, name: String, input: Value },
    Ended(String),
}

impl Raw {
    fn session(&self) -> &str {
        match self {
            Raw::Started(s) | Raw::Ended(s) | Raw::Tool { session: s, .. } => s,
        }
    }
}

/// Follows the event stream of one connection: `session.tool.called` has the input but not the tool's name, which
/// only `session.tool.input.started` of the same call id has.
#[derive(Default)]
pub struct Tracker {
    /// Call id to (session, tool name).
    pending: HashMap<String, (String, String)>,
}

impl Tracker {
    pub fn event(&mut self, data: &str) -> Option<Raw> {
        #[derive(Deserialize)]
        struct Head {
            #[serde(rename = "type")]
            kind: String,
        }
        let head: Head = serde_json::from_str(data).ok()?;
        if !(head.kind.starts_with("session.execution.") || head.kind.starts_with("session.tool.")) {
            return None;
        }
        let event: Value = serde_json::from_str(data).ok()?;
        let body = &event["data"];
        let session = body["sessionID"].as_str()?;
        match head.kind.as_str() {
            "session.execution.started" => Some(Raw::Started(session.to_owned())),
            "session.execution.succeeded" | "session.execution.failed" => self.end(session),
            // A shutdown pauses the execution, which resumes when the service is back: not the end of the turn.
            "session.execution.interrupted" => (body["reason"] != "shutdown").then(|| self.end(session)).flatten(),
            "session.tool.input.started" => {
                let name = body["name"].as_str().filter(|n| TOOLS.contains(n))?;
                if self.pending.len() >= MAX_PENDING {
                    self.pending.clear();
                }
                self.pending.insert(body["id"].as_str()?.to_owned(), (session.to_owned(), name.to_owned()));
                None
            }
            "session.tool.called" => {
                let (_, name) = self.pending.remove(body["id"].as_str()?)?;
                Some(Raw::Tool { session: session.to_owned(), name, input: body["input"].clone() })
            }
            _ => None,
        }
    }

    fn end(&mut self, session: &str) -> Option<Raw> {
        self.pending.retain(|_, (owner, _)| owner != session);
        Some(Raw::Ended(session.to_owned()))
    }
}

/// A turn's step, ready to be told to plugins.
#[derive(Debug, Clone, PartialEq)]
pub enum Turn {
    Started { session: String, cwd: String },
    /// A tool use, with Claude Code's name for the tool and its input's shape.
    Tool { session: String, cwd: String, tool_name: String, tool_input: Value },
    Ended { session: String, cwd: String, said: String },
}

impl Turn {
    /// The Claude Code hook this is, and the input a plugin gets for it.
    pub fn hook(&self) -> (&'static str, Value) {
        match self {
            Turn::Started { session, cwd } => ("UserPromptSubmit", json!({ "hook_event_name": "UserPromptSubmit", "session_id": session, "cwd": cwd, "prompt": "" })),
            Turn::Tool { session, cwd, tool_name, tool_input } => {
                ("PreToolUse", json!({ "hook_event_name": "PreToolUse", "session_id": session, "cwd": cwd, "tool_name": tool_name, "tool_input": tool_input }))
            }
            Turn::Ended { session, cwd, said } => ("Stop", json!({ "hook_event_name": "Stop", "session_id": session, "cwd": cwd, "last_assistant_message": said })),
        }
    }

    pub fn session(&self) -> &str {
        match self {
            Turn::Started { session, .. } | Turn::Tool { session, .. } | Turn::Ended { session, .. } => session,
        }
    }
}

/// `path` as an absolute path: OpenCode gives paths relative to the session's folder or absolute.
fn absolute(directory: &str, path: &str) -> String {
    if crate::is_absolute(path) || directory.is_empty() {
        return path.to_owned();
    }
    format!("{}/{}", directory.trim_end_matches(['/', '\\']), path.trim_start_matches("./"))
}

/// The files a patch names. Only these lines carry paths; the rest is the changes.
fn patch_files(patch: &str) -> Vec<&str> {
    const MARKS: [&str; 4] = ["*** Add File: ", "*** Update File: ", "*** Delete File: ", "*** Move to: "];
    patch.lines().filter_map(|line| MARKS.iter().find_map(|mark| line.strip_prefix(mark))).map(str::trim).filter(|path| !path.is_empty()).collect()
}

/// What OpenCode's tool `name` with `input` is to Claude Code's hooks: its tool names and inputs, one per file for a patch.
pub fn claude_tools(name: &str, input: &Value, directory: &str) -> Vec<(String, Value)> {
    let file = |path: &str| ("Edit".to_owned(), json!({ "file_path": absolute(directory, path) }));
    match name {
        "edit" => input["path"].as_str().map(|path| vec![file(path)]).unwrap_or_default(),
        "write" => input["path"].as_str().map(|path| vec![("Write".to_owned(), json!({ "file_path": absolute(directory, path) }))]).unwrap_or_default(),
        "patch" => patch_files(input["patchText"].as_str().unwrap_or_default()).into_iter().map(file).collect(),
        "shell" => input["command"].as_str().map(|command| vec![("Bash".to_owned(), json!({ "command": command }))]).unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// `GET /api/session/:id/message?type=assistant&order=desc` -> the text of the newest reply that has any.
pub fn closing_words(messages: &Value) -> String {
    messages["data"]
        .as_array()
        .into_iter()
        .flatten()
        .find_map(|message| {
            let texts: Vec<&str> = message["content"].as_array()?.iter().filter(|part| part["type"] == "text").filter_map(|part| part["text"].as_str()).collect();
            (!texts.is_empty()).then(|| texts.join("\n"))
        })
        .unwrap_or_default()
}

/// Fills in `Raw` signals, remembering what each session's folder is until its turn ends.
#[derive(Default)]
pub struct Resolver {
    /// A session's folder; `None` for a child (subagent) session, which has turns of its own that aren't the user's.
    known: HashMap<String, Option<String>>,
}

impl Resolver {
    fn directory(&mut self, api: &dyn Api, session: &str) -> Option<Option<String>> {
        if !plausible_id(session) {
            return None;
        }
        if let Some(known) = self.known.get(session) {
            return Some(known.clone());
        }
        let info = parse_session(&api.get(&format!("/api/session/{session}"), &[]).ok()?)?;
        let known = info.parent.is_none().then(|| info.directory.unwrap_or_default());
        self.known.insert(session.to_owned(), known.clone());
        Some(known)
    }

    /// What `raw` is as a turn step: nothing for a child session, or one the service doesn't answer for. `api` looks the
    /// session up, `closing` fetches the closing words, which can be much bigger and slower.
    pub fn resolve(&mut self, api: &dyn Api, closing: &dyn Api, raw: Raw) -> Vec<Turn> {
        let session = raw.session().to_owned();
        if matches!(raw, Raw::Started(_)) {
            // A new turn may be in another folder than the last one was.
            self.known.remove(&session);
        }
        let directory = self.directory(api, &session);
        if matches!(raw, Raw::Ended(_)) {
            self.known.remove(&session);
        }
        let Some(Some(cwd)) = directory else { return Vec::new() };
        match raw {
            Raw::Started(session) => vec![Turn::Started { session, cwd }],
            Raw::Tool { session, name, input } => {
                claude_tools(&name, &input, &cwd).into_iter().map(|(tool_name, tool_input)| Turn::Tool { session: session.clone(), cwd: cwd.clone(), tool_name, tool_input }).collect()
            }
            Raw::Ended(session) => {
                let messages = closing.get(&format!("/api/session/{session}/message"), &[("limit", "5"), ("order", "desc"), ("type", "assistant")]);
                vec![Turn::Ended { said: messages.map(|m| closing_words(&m)).unwrap_or_default(), session, cwd }]
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::opencode::Error;

    fn event(kind: &str, data: Value) -> String {
        json!({ "id": "evt_1", "created": 1791810000123u64, "type": kind, "data": data }).to_string()
    }

    /// Answers from a table of path to body; any other path is a 404.
    struct Fake(HashMap<String, Value>);

    impl Api for Fake {
        fn get(&self, path: &str, _: &[(&str, &str)]) -> Result<Value, Error> {
            self.0.get(path).cloned().ok_or(Error::Status(404))
        }
    }

    fn service() -> Fake {
        Fake(HashMap::from([
            ("/api/session/ses_a".to_owned(), json!({ "data": { "id": "ses_a", "location": { "directory": "/work/web" } } })),
            ("/api/session/ses_child".to_owned(), json!({ "data": { "id": "ses_child", "parentID": "ses_a", "location": { "directory": "/work/web" } } })),
            (
                "/api/session/ses_a/message".to_owned(),
                json!({ "data": [
                    { "type": "assistant", "content": [{ "type": "tool" }] },
                    { "type": "assistant", "content": [{ "type": "reasoning", "text": "hmm" }, { "type": "text", "text": "Fixed it." }, { "type": "text", "text": "Tests pass." }] },
                    { "type": "assistant", "content": [{ "type": "text", "text": "older" }] },
                ] }),
            ),
        ]))
    }

    /// A tool call as the stream says it: the name first, then the input.
    fn call(session: &str, id: &str, name: &str, input: Value) -> [String; 2] {
        [
            event("session.tool.input.started", json!({ "sessionID": session, "assistantMessageID": "msg_1", "id": id, "name": name })),
            event("session.tool.called", json!({ "sessionID": session, "assistantMessageID": "msg_1", "id": id, "input": input, "executed": true })),
        ]
    }

    #[test]
    fn a_turn_in_the_stream_becomes_the_inputs_claude_code_hooks_get() {
        let patch = "*** Begin Patch\n*** Add File: docs/new.md\n+hi\n*** Update File: src/lib.rs\n@@\n-a\n+b\n*** Delete File: old.txt\n*** Move to: moved.txt\n*** End Patch";
        let stream: Vec<String> = [
            vec![event("session.execution.started", json!({ "sessionID": "ses_a" }))],
            call("ses_a", "call_1", "edit", json!({ "path": "src/main.rs", "oldString": "a", "newString": "b" })).into(),
            call("ses_a", "call_2", "patch", json!({ "patchText": patch })).into(),
            call("ses_a", "call_3", "shell", json!({ "command": "git commit -m x" })).into(),
            call("ses_a", "call_4", "read", json!({ "path": "src/main.rs" })).into(),
            call("ses_a", "call_5", "write", json!({ "path": "/abs/out.txt", "content": "c" })).into(),
            // The child has turns of its own, which are not the user's.
            vec![event("session.execution.started", json!({ "sessionID": "ses_child" }))],
            call("ses_child", "call_6", "edit", json!({ "path": "child.rs" })).into(),
            vec![event("session.execution.succeeded", json!({ "sessionID": "ses_child" }))],
            // A service shutting down pauses the turn; it doesn't end it.
            vec![event("session.execution.interrupted", json!({ "sessionID": "ses_a", "reason": "shutdown" }))],
            vec![event("session.execution.succeeded", json!({ "sessionID": "ses_a" }))],
        ]
        .concat();
        let (mut tracker, mut resolver, api) = (Tracker::default(), Resolver::default(), service());
        let turns: Vec<Turn> = stream.iter().filter_map(|data| tracker.event(data)).flat_map(|raw| resolver.resolve(&api, &api, raw)).collect();
        let hooks: Vec<(&str, Value)> = turns.iter().map(Turn::hook).collect();
        let at = |event: &str, extra: Value| {
            let mut input = json!({ "hook_event_name": event, "session_id": "ses_a", "cwd": "/work/web" });
            input.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            (event.to_owned(), input)
        };
        let tool = |name: &str, input: Value| at("PreToolUse", json!({ "tool_name": name, "tool_input": input }));
        let expected = [
            at("UserPromptSubmit", json!({ "prompt": "" })),
            tool("Edit", json!({ "file_path": "/work/web/src/main.rs" })),
            tool("Edit", json!({ "file_path": "/work/web/docs/new.md" })),
            tool("Edit", json!({ "file_path": "/work/web/src/lib.rs" })),
            tool("Edit", json!({ "file_path": "/work/web/old.txt" })),
            tool("Edit", json!({ "file_path": "/work/web/moved.txt" })),
            tool("Bash", json!({ "command": "git commit -m x" })),
            tool("Write", json!({ "file_path": "/abs/out.txt" })),
            at("Stop", json!({ "last_assistant_message": "Fixed it.\nTests pass." })),
        ];
        let hooks: Vec<(String, Value)> = hooks.into_iter().map(|(event, input)| (event.to_owned(), input)).collect();
        assert_eq!(hooks, expected);
    }

    #[test]
    fn a_tools_name_is_kept_only_until_its_call_arrives_or_its_turn_ends() {
        let mut tracker = Tracker::default();
        let [started, called] = call("ses_a", "call_1", "edit", json!({ "path": "a" }));
        assert_eq!(tracker.event(&started), None);
        assert_eq!(tracker.pending.len(), 1);
        assert!(tracker.event(&called).is_some());
        assert!(tracker.pending.is_empty());
        // A second `called` for the same id has no name left, and a tool nobody maps is never kept.
        assert_eq!(tracker.event(&called), None);
        let [read, _] = call("ses_a", "call_2", "read", json!({}));
        tracker.event(&read);
        assert!(tracker.pending.is_empty());
        // A call that never arrives goes with its turn, and only with its own session's.
        for (session, id) in [("ses_a", "call_3"), ("ses_b", "call_4")] {
            tracker.event(&call(session, id, "shell", json!({}))[0]);
        }
        tracker.event(&event("session.execution.failed", json!({ "sessionID": "ses_a", "error": {} })));
        assert_eq!(tracker.pending.keys().collect::<Vec<_>>(), ["call_4"]);
        for n in 0..MAX_PENDING + 10 {
            tracker.event(&call("ses_c", &format!("c{n}"), "shell", json!({}))[0]);
        }
        assert!(tracker.pending.len() <= MAX_PENDING);
    }

    #[test]
    fn a_session_the_service_cannot_place_or_a_dead_one_gives_no_turn_steps() {
        let (mut resolver, api) = (Resolver::default(), service());
        assert_eq!(resolver.resolve(&api, &api, Raw::Started("ses_unknown".into())), []);
        assert_eq!(resolver.resolve(&api, &api, Raw::Started("../x".into())), []);
        assert_eq!(resolver.resolve(&api, &api, Raw::Started("ses_child".into())), []);
        // The words of a reply that can't be fetched are empty; the turn still ends.
        let no_messages = Fake(HashMap::new());
        assert_eq!(
            resolver.resolve(&api, &no_messages, Raw::Ended("ses_a".into())),
            [Turn::Ended { session: "ses_a".into(), cwd: "/work/web".into(), said: String::new() }]
        );
    }
}

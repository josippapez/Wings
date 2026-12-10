//! What Claude Code prints and what the chat writes to it, as the provider-neutral `wings.session.v1` frames
//! (docs/session-providers.md): `claude_code_parse` reads the lines, and the writes say what the lines can't, a message the
//! chat sent, Stop, and the answer to a card. One `Neutral` per program; its frames go beside the `x.claude.line` frames.

use std::collections::HashMap;

use claude_code_parse::{
    ext::{Extras, ext},
    frames::Frames,
    images,
    lines::{self, Blocks},
};
use serde_json::{Value, json};
use wings_plugin::session_provider::Frame;

pub struct Neutral {
    folder: String,
    frames: Frames,
    blocks: Blocks,
    extras: Extras,
    /// The subagents' own sessions, by the call that started each.
    subagents: HashMap<String, Frames>,
}

impl Neutral {
    /// The frames of a program that runs in `folder`.
    pub fn new(folder: &str) -> Self {
        Neutral { folder: folder.to_owned(), frames: Frames::new(folder), blocks: Blocks::default(), extras: Extras::default(), subagents: HashMap::new() }
    }

    /// The frames one line the program printed makes, as the JSON they are sent as (without `session` and `seq`): the
    /// neutral ones, then Claude Code's own (`claude_code_parse::ext`). A line Wings dropped for room says nothing.
    pub fn line(&mut self, line: &Value, now: u64) -> Vec<Value> {
        if line.get("wingsDropped").is_some() {
            return Vec::new();
        }
        // A subagent's own lines are frames of its own session, under the call that started it.
        if let Some(call) = line["parent_tool_use_id"].as_str() {
            let folder = &self.folder;
            let sub = self.subagents.entry(call.to_owned()).or_insert_with(|| Frames::new(folder));
            return sub.own_line(line, now).iter().map(|frame| ext("subagent", json!({ "call": call, "frame": frame.to_json() }))).collect();
        }
        let events = lines::events(line, &mut self.blocks);
        let mut made = self.frames.heard(line, &events, now);
        let beside = self.extras.line(&mut self.frames, line, &events, &mut made, now);
        let mut said = jsons(&made);
        said.extend(beside);
        said
    }

    /// The program ended, with `error` when it failed.
    pub fn ended(&mut self, error: Option<String>) -> Vec<Value> {
        jsons(&self.frames.ended(error))
    }

    /// The frames of what the chat wrote (`text`, one JSON line each): a message of the person's, Stop, an answer to a card.
    pub fn written(&mut self, text: &str, now: u64) -> Vec<Value> {
        let lines: Vec<Value> = text.lines().filter_map(|line| serde_json::from_str(line).ok()).collect();
        // An approved plan names the mode it goes on in with the request that follows its answer, in the same write.
        let mode = lines.iter().find(|line| line["request"]["subtype"] == "set_permission_mode").and_then(|line| line["request"]["mode"].as_str());
        let mut said: Vec<Frame> = Vec::new();
        for line in &lines {
            match line["type"].as_str() {
                Some("user") => {
                    let Some(uuid) = line["uuid"].as_str() else { continue };
                    let (text, pictures) = of_content(&line["message"]["content"]);
                    said.extend(self.frames.sent(uuid, &text, pictures, true, now));
                }
                Some("control_request") if line["request"]["subtype"] == "interrupt" => self.frames.interrupt(),
                Some("control_response") => {
                    let (Some(id), answer) = (line["response"]["request_id"].as_str(), &line["response"]["response"]) else { continue };
                    match (answer["behavior"].as_str(), answer["action"].as_str()) {
                        (Some(behavior @ ("allow" | "deny")), _) => {
                            let always = answer["updatedPermissions"].as_array().is_some_and(|rules| !rules.is_empty());
                            said.extend(self.frames.answered_by(id, behavior == "allow", always, mode));
                        }
                        // An MCP server's form: its options are named by the action.
                        (_, Some(action)) => said.extend(self.frames.answered(id, Some(action.to_owned()))),
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        self.extras.sent(&said);
        jsons(&said)
    }
}

fn jsons(frames: &[Frame]) -> Vec<Value> {
    frames.iter().map(Frame::to_json).collect()
}

/// The text and the pictures' ids of a message's `content`.
fn of_content(content: &Value) -> (String, Vec<String>) {
    match content {
        Value::String(text) => (text.clone(), Vec::new()),
        _ => {
            let blocks = content.as_array().map(Vec::as_slice).unwrap_or_default();
            let text: Vec<&str> = blocks.iter().filter(|block| block["type"] == "text").filter_map(|block| block["text"].as_str()).collect();
            (text.join("\n"), blocks.iter().filter(|block| block["type"] == "image").filter_map(images::of_block).collect())
        }
    }
}

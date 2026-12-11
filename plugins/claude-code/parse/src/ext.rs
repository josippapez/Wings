//! What Claude Code's lines say that the neutral frames of `frames.rs` don't: the rest of what the chat draws of a Claude Code
//! session, as `wings.session.v1` frames where the contract has a kind for it (a compaction, a notice, a job that ended, a
//! cut) and as `x.claude.*` frames of Claude Code's own where it doesn't (docs/session-providers.md, Claude Code's own).
//! The Claude Code plugin's `Neutral` sends both beside each line; the chat's own session doesn't use this, it reads the
//! lines.
//!
//! Every frame names what it carries as the chat would draw it, so a chat that reads no line has what it needs:
//!
//! | frame | what it says |
//! |---|---|
//! | `x.claude.session` | what `session.started` leaves out: how the session is billed, whether effort rewrites the cache |
//! | `x.claude.turn` | what `turn.done` leaves out: whether a second try can get past the error, when the login ends, the messages it read |
//! | `x.claude.stream` | a block of the message starts or stops, the input of the call being written, thinking tokens |
//! | `x.claude.lifecycle` | a message of yours queued, started, completed or cancelled |
//! | `x.claude.echo` | Claude Code read a message of yours again |
//! | `x.claude.reply` | its answer to one of the chat's own requests, as it gave it |
//! | `x.claude.dialog` | a refusal, a consent or an auto mode fallback that asks what to do, and its end |
//! | `x.claude.blocked` | auto mode refused a call |
//! | `x.claude.task` | the background tasks: the live set, one started, its progress, its end |
//! | `x.claude.subagent` | a neutral frame of a subagent's own session, under the call that started it |
//! | `x.claude.held` | a message another session sent that Claude Code holds until you answer |
//! | `x.claude.ui` | what a Claude Code plugin shows or asks (`ui_*`) |
//! | `x.claude.reset` | `/clear`: the conversation starts over as a new session |

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value, json};
use wings_plugin::{
    format::tokens,
    session_provider::{self as wire, Event as Wire, ItemBody, ItemStatus, NoticeLevel, SessionState, TurnSpend},
};

use crate::{
    event::{Block, Event},
    frames::{Frames, Place},
};

/// The most of a note's text, and of a hook's output.
const NOTE_KEPT: usize = 400;
const HOOK_KEPT: usize = 200;
/// What `per_turn_effort_changed` means for you.
const EFFORT_NOTE: &str = "Effort is no longer sent with each message, so changing it now restarts the prompt cache";

/// What the frames of one program need to remember beyond what `Frames` keeps.
#[derive(Debug, Default)]
pub struct Extras {
    /// The ids of the items sent, in the order they first came, which a rewind names the place to cut by.
    order: Vec<String>,
    known: HashSet<String>,
    /// What the status line says now (`compacting`, `retrying`, a hook), so the end of it says so too.
    status: Option<Status>,
    /// The last note, which a repeat of is left out.
    last_note: Option<String>,
    effort_noted: bool,
    /// The background tasks of the live set: kind, description, when the chat first heard of them (ms).
    tasks: HashMap<String, (String, String, u64)>,
    dialogs: HashSet<String>,
    /// What the session has cost so far, in US dollars.
    cost: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Status {
    Compacting,
    Retrying,
    Hook,
}

/// An `x.claude.*` frame whose body is `body`, without its session and `seq`, which the program's key and numbering give.
pub fn ext(name: &str, body: Value) -> Value {
    let mut out = match body {
        Value::Object(fields) => fields,
        other => Map::from_iter([("value".to_owned(), other)]),
    };
    out.insert("type".into(), format!("x.claude.{name}").into());
    Value::Object(out)
}

fn plain(frames: Vec<wire::Frame>) -> Vec<Value> {
    frames.iter().map(wire::Frame::to_json).collect()
}

/// `said` cut to `most` characters.
fn cut(said: &str, most: usize) -> String {
    let said = said.trim();
    if said.chars().count() > most { format!("{}…", said.chars().take(most).collect::<String>().trim_end()) } else { said.to_owned() }
}

/// What a line holds besides what says what it is.
fn data(line: &Value) -> Value {
    let mut fields = line.as_object().cloned().unwrap_or_default();
    for key in ["type", "subtype", "session_id", "uuid"] {
        fields.remove(key);
    }
    Value::Object(fields)
}

/// The divider for a compaction: "Compacted · 120k → 18k tokens", with "automatically" when Claude Code did it itself.
pub fn compacted(trigger: Option<&str>, before: Option<u64>, after: Option<u64>) -> String {
    let what = if trigger == Some("auto") { "Compacted automatically" } else { "Compacted" };
    match (before, after) {
        (Some(before), Some(after)) => format!("{what} · {} → {} tokens", tokens(before as f64), tokens(after as f64)),
        (Some(before), None) => format!("{what} · from {} tokens", tokens(before as f64)),
        _ => what.to_owned(),
    }
}

impl Extras {
    /// Notes the items `frames` send, so a rewind can name the place to cut by.
    pub fn sent(&mut self, frames: &[wire::Frame]) {
        for frame in frames {
            if let Wire::ItemUpdated(item) = &frame.event
                && self.known.insert(item.id.clone())
            {
                self.order.push(item.id.clone());
            }
        }
    }

    /// The frames one line of the session's own makes beyond `out`, the frames `Frames` made of it from `events`: `out`
    /// is changed where the line says more of what it holds (a turn's spend).
    pub fn line(&mut self, frames: &mut Frames, line: &Value, events: &[Event], out: &mut [wire::Frame], now: u64) -> Vec<Value> {
        self.sent(out);
        let mut said = Vec::new();
        if line["type"] == "conversation_reset" {
            if let Some(id) = line["new_conversation_id"].as_str() {
                (self.order, self.known, self.status, self.tasks) = (Vec::new(), HashSet::new(), None, HashMap::new());
                said.extend(plain(frames.cut(None)));
                said.push(ext("reset", json!({ "conversation": id })));
            }
            return said;
        }
        if line["type"] == "control_response" {
            // The answer as Claude Code gave it, under the id of the request it answers: what asked reads it.
            said.push(ext("reply", json!({ "id": line["response"]["request_id"], "response": line["response"] })));
        } else if line["type"] == "system" {
            said.extend(self.system(frames, line, now));
        } else if line["type"] == "control_request" && line["request"]["subtype"] == "request_user_dialog" && events.iter().any(|event| matches!(event, Event::Refusal(_) | Event::Consent(_) | Event::Fallback(_))) {
            // The dialog as Claude Code asks it: the card's words come from its kind and payload.
            let request = line["request_id"].as_str().unwrap_or_default();
            self.dialogs.insert(request.to_owned());
            said.push(ext("dialog", json!({ "state": "asked", "request": request, "dialog_kind": line["request"]["dialog_kind"], "payload": line["request"]["payload"] })));
        } else if line["type"] == "control_request" && matches!(line["request"]["subtype"].as_str(), Some("ui_prompt_read" | "ui_prompt_fill")) {
            said.push(ext("ui", json!({ "event": line["request"]["subtype"], "request": line["request_id"], "data": line["request"] })));
        }
        for event in events {
            said.extend(self.event(frames, event, out, now));
        }
        said
    }

    /// What the events of a line say beyond the neutral frames.
    fn event(&mut self, frames: &mut Frames, event: &Event, out: &mut [wire::Frame], now: u64) -> Vec<Value> {
        match event {
            Event::Started { per_token, effort_rewrites_cache, .. } => vec![ext("session", json!({ "per_token": per_token, "effort_rewrites_cache": effort_rewrites_cache }))],
            Event::TurnDone { retryable, credential_ends, answered, usage, cost_total, .. } => {
                // The turn's own spend: what its result says it used, and its share of what the session has cost so far.
                let number = |key: &str| usage[key].as_u64().unwrap_or(0);
                let spend = TurnSpend {
                    input: number("input_tokens"),
                    output: number("output_tokens"),
                    cache_read: number("cache_read_input_tokens"),
                    cache_write: number("cache_creation_input_tokens"),
                    cost: cost_total.map(|total| total - self.cost).filter(|cost| *cost > 0.0),
                };
                self.cost = cost_total.unwrap_or(self.cost);
                for frame in out.iter_mut() {
                    if let Wire::TurnDone { spend: slot, .. } = &mut frame.event {
                        *slot = Some(spend).filter(|spend| spend.output > 0);
                    }
                }
                self.status = None;
                vec![ext("turn", json!({ "retryable": retryable, "credential_ends": credential_ends, "answered": answered, "cost_total": cost_total }))]
            }
            Event::Thinking { tokens } => vec![ext("stream", json!({ "kind": "thinking_tokens", "tokens": tokens }))],
            Event::BlockStarted(block) => {
                let mut said = self.working(frames);
                said.push(ext("stream", match block {
                    Block::Text => json!({ "kind": "block", "block": "text" }),
                    Block::Thinking => json!({ "kind": "block", "block": "thinking" }),
                    Block::Tool(name) => json!({ "kind": "block", "block": "tool", "tool": name }),
                    Block::Other => json!({ "kind": "block", "block": "other" }),
                }));
                said
            }
            Event::BlockStopped => vec![ext("stream", json!({ "kind": "stop" }))],
            Event::ToolInput(chunk) => vec![ext("stream", json!({ "kind": "tool_input", "chunk": chunk }))],
            Event::Lifecycle { uuid, state, scheduled } => {
                let mut said = Vec::new();
                // A round of a /loop or a scheduled task starts with no message of yours.
                if state == "started" && *scheduled {
                    let text = format!("Scheduled run · {}", wings_plugin::format::clock(now as f64));
                    said.extend(plain(frames.row_as(ItemBody::Divider { text }, Place::End, now).1));
                }
                said.push(ext("lifecycle", json!({ "uuid": uuid, "state": state, "scheduled": scheduled })));
                said
            }
            Event::Echo { uuid, content, .. } => vec![ext("echo", json!({ "uuid": uuid, "text": content.as_str() }))],
            Event::Assistant { .. } => self.working(frames),
            // The transcript says what a rewind cut after: the conversation goes back to before that message.
            Event::Rewound { uuid } => self.rewound(frames, uuid),
            Event::Reverted { target: Some(uuid), failed: None, .. } => self.rewound(frames, uuid),
            Event::Cancelled { request } if self.dialogs.remove(request) => vec![ext("dialog", json!({ "state": "cancelled", "request": request }))],
            _ => Vec::new(),
        }
    }

    /// Ends what the status line said (a retry, once the message that follows comes).
    fn working(&mut self, frames: &mut Frames) -> Vec<Value> {
        if self.status.take() == Some(Status::Retrying) {
            return plain(frames.made(vec![Wire::SessionStatus { state: SessionState::Working, detail: None, retry_at: None }]));
        }
        Vec::new()
    }

    /// The conversation is cut back to before the message `uuid`: after the item before it.
    fn rewound(&mut self, frames: &mut Frames, uuid: &str) -> Vec<Value> {
        let Some(at) = self.order.iter().position(|id| id == uuid) else { return Vec::new() };
        let after = at.checked_sub(1).map(|before| self.order[before].clone());
        for gone in self.order.drain(at..) {
            self.known.remove(&gone);
        }
        plain(frames.cut(after))
    }

    /// A one-line notice, left out when it repeats the one before it.
    fn note(&mut self, frames: &mut Frames, level: NoticeLevel, said: String, after: Option<String>) -> Vec<Value> {
        let said = if said.len() > NOTE_KEPT { format!("{}…", said.chars().take(NOTE_KEPT).collect::<String>()) } else { said };
        if self.last_note.as_deref() == Some(said.as_str()) && after.is_none() {
            return Vec::new();
        }
        self.last_note = Some(said.clone());
        let id = format!("notice-{}", frames.next_seq());
        plain(frames.made(vec![Wire::Notice { level, text: said, retry_at: None, id: Some(id), after }]))
    }

    fn info(&mut self, frames: &mut Frames, said: Option<String>) -> Vec<Value> {
        said.map(|said| self.note(frames, NoticeLevel::Info, said, None)).unwrap_or_default()
    }

    fn status(&mut self, frames: &mut Frames, status: Option<(Status, String)>, retry_at: Option<u64>) -> Vec<Value> {
        let (state, detail) = match &status {
            Some((Status::Retrying, said)) => (SessionState::Retrying, Some(said.clone())),
            Some((_, said)) => (SessionState::Working, Some(said.clone())),
            None => (SessionState::Working, None),
        };
        self.status = status.map(|(status, _)| status);
        plain(frames.made(vec![Wire::SessionStatus { state, detail, retry_at }]))
    }

    /// What a `system` line of the session itself says: compacting, a retry, the notes Claude Code adds, a hook, a
    /// background task, what a plugin shows.
    fn system(&mut self, frames: &mut Frames, line: &Value, now: u64) -> Vec<Value> {
        let text = |key: &str| line[key].as_str().map(str::trim).filter(|said| !said.is_empty());
        match line["subtype"].as_str().unwrap_or_default() {
            // `status` is null once what it named is over.
            "status" => match (line["status"] == "compacting", self.status) {
                (true, _) => self.status(frames, Some((Status::Compacting, "Compacting the conversation".into())), None),
                (false, Some(Status::Compacting)) => self.status(frames, None, None),
                _ => Vec::new(),
            },
            "compact_boundary" => {
                let mut said = if self.status == Some(Status::Compacting) { self.status(frames, None, None) } else { Vec::new() };
                let meta = &line["compact_metadata"];
                let (trigger, before, after) = (meta["trigger"].as_str(), meta["pre_tokens"].as_u64(), meta["post_tokens"].as_u64());
                let body = ItemBody::Compaction { summary: None, trigger: trigger.map(str::to_owned), tokens_before: before, tokens_after: after };
                let (id, made) = frames.row_as(body, Place::End, now);
                self.sent(&made);
                said.extend(plain(made));
                let _ = id;
                said
            }
            "api_retry" => {
                let delay = line["retry_delay_ms"].as_f64().unwrap_or(0.0);
                let seconds = (delay / 1000.0).ceil() as u64;
                let attempt = line["attempt"].as_u64().unwrap_or(1);
                let said = match line["max_retries"].as_u64() {
                    Some(most) => format!("Retrying in {seconds}s, attempt {attempt} of {most}"),
                    None => format!("Retrying in {seconds}s, attempt {attempt}"),
                };
                self.status(frames, Some((Status::Retrying, said)), Some(now + delay as u64))
            }
            "api_error" => self.info(frames, line["error"]["formatted"].as_str().map(str::trim).filter(|said| !said.is_empty()).map(str::to_owned)),
            "model_fallback" => {
                let said = text("content").map(str::to_owned).or_else(|| match (text("original_model"), text("fallback_model")) {
                    (Some(from), Some(to)) => Some(format!("Switched from {from} to {to}")),
                    _ => None,
                });
                self.info(frames, said)
            }
            // The model ended the stream with a refusal: the turn runs again on another model, or it does not run again.
            "model_refusal_fallback" => {
                let said = match (text("original_model"), text("fallback_model")) {
                    (Some(from), Some(to)) => format!("{from} declined this request, so Claude retried it on {to}"),
                    _ => "The model declined this request, so Claude retried it on another model".to_owned(),
                };
                self.info(frames, Some(said))
            }
            "model_refusal_no_fallback" => {
                let said = match text("original_model") {
                    Some(from) => format!("{from} declined this request and no other model was tried"),
                    None => "The model declined this request and no other model was tried".to_owned(),
                };
                self.info(frames, Some(said))
            }
            // Skills and MCP prompts that load mid-chat: the whole list as it is now.
            "commands_changed" if line["commands"].is_array() => vec![ext("reply", json!({ "id": "commands_changed", "response": { "subtype": "success", "response": { "commands": line["commands"] } } }))],
            "notification" => self.info(frames, text("text").map(str::to_owned)),
            "informational" => self.info(frames, text("content").map(str::to_owned)),
            // A summary of what happened while you were away, which can run to a paragraph.
            "away_summary" => match text("content") {
                Some(said) => {
                    let (_, made) = frames.row_as(ItemBody::Note { title: "While you were away".into(), text: said.to_owned() }, Place::End, now);
                    self.sent(&made);
                    plain(made)
                }
                None => Vec::new(),
            },
            "session_title_changed" => text("title").map(|title| plain(frames.made(vec![Wire::SessionTitle { title: title.to_owned(), chosen: false }]))).unwrap_or_default(),
            // The server refused effort sent with each turn. It can repeat a change the chat already holds.
            "per_turn_effort_changed" => {
                if std::mem::replace(&mut self.effort_noted, true) {
                    return Vec::new();
                }
                self.info(frames, Some(EFFORT_NOTE.to_owned()))
            }
            // Auto mode, `dontAsk` or a deny rule refused a call.
            "permission_denied" => self.denied(frames, line),
            // A hook starts: `hook_progress` repeats its output as it runs and says nothing the end does not.
            "hook_started" => {
                let said = format!("Running {} hook", text("hook_name").or_else(|| text("hook_event")).unwrap_or("a"));
                self.status(frames, Some((Status::Hook, said)), None)
            }
            "hook_response" => {
                let mut said = if self.status == Some(Status::Hook) { self.status(frames, None, None) } else { Vec::new() };
                // A stop hook that fails is in the summary that follows it.
                let stop = matches!(text("hook_event"), Some("Stop" | "SubagentStop"));
                if text("outcome") == Some("error") && !stop {
                    let name = text("hook_name").or_else(|| text("hook_event")).unwrap_or("A");
                    let output = text("stderr").or_else(|| text("output")).or_else(|| text("stdout"));
                    let failed = match (output, line["exit_code"].as_i64()) {
                        (Some(output), _) => format!("{name} hook failed: {}", cut(output, HOOK_KEPT)),
                        (None, Some(code)) => format!("{name} hook failed with exit code {code}"),
                        (None, None) => format!("{name} hook failed"),
                    };
                    said.extend(self.info(frames, Some(failed)));
                }
                said
            }
            // Stop hooks at the end of a turn: only when a hook stopped Claude or failed.
            "stop_hook_summary" => {
                let errors: Vec<&str> = line["hook_errors"].as_array().map(|all| all.iter().filter_map(Value::as_str).map(str::trim).filter(|said| !said.is_empty()).collect()).unwrap_or_default();
                let said = if line["prevented_continuation"] == true {
                    Some(match text("stop_reason").or(errors.first().copied()) {
                        Some(reason) => format!("A stop hook kept Claude from finishing: {}", cut(reason, HOOK_KEPT)),
                        None => "A stop hook kept Claude from finishing".to_owned(),
                    })
                } else {
                    errors.first().map(|first| format!("A stop hook failed: {}", cut(first, HOOK_KEPT)))
                };
                self.info(frames, said)
            }
            "memory_saved" => {
                let count = line["written_paths"].as_array().map_or(0, Vec::len);
                self.info(frames, (count > 0).then(|| format!("{} {count} {}", text("verb").unwrap_or("Saved"), if count == 1 { "memory" } else { "memories" })))
            }
            "instruction_size_warning" => {
                let chars = |key: &str| line[key].as_u64().map(|n| tokens(n as f64));
                let said = match (chars("total_chars"), chars("total_limit_chars")) {
                    (Some(total), Some(limit)) => Some(match (line["file_count"].as_u64(), chars("largest_chars")) {
                        (Some(1), _) => format!("Your instruction file is {total} characters, over the recommended {limit}, so it costs context on every turn"),
                        (_, Some(largest)) => format!("Your instruction files add up to {total} characters, over the recommended {limit}; the largest is {largest}"),
                        _ => format!("Your instruction files add up to {total} characters, over the recommended {limit}"),
                    }),
                    _ => None,
                };
                self.info(frames, said)
            }
            "file_attachments_missing" => {
                let missing = line["missing"].as_array().map_or(0, Vec::len);
                if missing == 0 {
                    return Vec::new();
                }
                let sent = line["sent_count"].as_u64().unwrap_or(missing as u64).max(missing as u64);
                let why = match line["missing"][0]["reason"].as_str() {
                    Some("too_large") => ": too large",
                    Some("not_found") => ": the file was deleted or is not yours to read",
                    Some("no_space") => ": the disk is full",
                    Some("download" | "no_token") => ": it could not be downloaded",
                    Some("write") => ": it could not be saved",
                    _ => "",
                };
                let which = if sent == 1 { "The attached file".to_owned() } else { format!("{missing} of {sent} attached files") };
                self.info(frames, Some(format!("{which} did not reach Claude{why}")))
            }
            // Data loss, so an error and not a note.
            "session_writes_lost" => {
                let why = if text("error_code") == Some("EDQUOT") { "the disk quota is used up" } else { "the disk is full" };
                let lost: Vec<&str> = line["lost"].as_array().map(|all| all.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
                let what = match (lost.contains(&"transcript"), lost.contains(&"global_config")) {
                    (true, true) => "Part of this conversation and some of your Claude settings were not saved",
                    (false, true) => "Some changes to your Claude settings were not saved",
                    _ => "Part of this conversation was not saved, so resuming it later may be missing messages",
                };
                self.note(frames, NoticeLevel::Error, format!("{what} because {why}. Free up space on the disk."), None)
            }
            "agents_killed" => self.info(frames, Some("Background agents were stopped".to_owned())),
            "peer_message_hold" => vec![ext("held", data(line))],
            "background_tasks_changed" => self.live(line, now),
            "task_started" | "task_progress" | "task_updated" | "task_notification" => self.task(frames, line, now),
            subtype if subtype.starts_with("ui_") => vec![ext("ui", json!({ "event": subtype, "data": data(line) }))],
            _ => Vec::new(),
        }
    }

    /// A call a guard refused: a notice right after it, and, for auto mode's classifier, what "Allow and retry" needs.
    fn denied(&mut self, frames: &mut Frames, line: &Value) -> Vec<Value> {
        let text = |key: &str| line[key].as_str().map(str::trim).filter(|said| !said.is_empty());
        let tool = text("tool_name").unwrap_or("A tool");
        let reason = text("decision_reason").or_else(|| text("message")).map(|said| cut(said, HOOK_KEPT));
        let classifier = text("decision_reason_type") == Some("classifier");
        let who = if classifier { format!("Auto mode blocked {tool}") } else { format!("{tool} was denied") };
        let said = match reason {
            Some(reason) => format!("{who}: {reason}"),
            None => who,
        };
        let mut out = Vec::new();
        if classifier {
            out.push(ext("blocked", json!({ "call": text("tool_use_id"), "tool": tool, "agent": text("agent_id"), "said": said })));
        }
        // Under the call's row, where the call was; a subagent's call is not among this session's own.
        let after = text("tool_use_id").filter(|id| self.known.contains(*id)).map(str::to_owned);
        out.extend(self.note(frames, NoticeLevel::Warning, said, after));
        out
    }

    /// The live set of background tasks, whole.
    fn live(&mut self, line: &Value, now: u64) -> Vec<Value> {
        let tasks: Vec<Value> = line["tasks"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|task| {
                let id = task["task_id"].as_str()?;
                let (kind, description) = (task["task_type"].as_str().unwrap_or_default(), task["description"].as_str().unwrap_or_default());
                self.tasks.entry(id.to_owned()).or_insert_with(|| (kind.to_owned(), description.to_owned(), now));
                Some(json!({ "id": id, "kind": kind, "description": description, "ambient": task["ambient"] == true, "parent": task["parent_task_id"].as_str().filter(|parent| !parent.is_empty()) }))
            })
            .collect();
        vec![ext("task", json!({ "kind": "live", "tasks": tasks }))]
    }

    /// A task's start, its progress, its end and the notice of its end.
    fn task(&mut self, frames: &mut Frames, line: &Value, now: u64) -> Vec<Value> {
        let (task, call) = (line["task_id"].as_str(), line["tool_use_id"].as_str());
        match line["subtype"].as_str().unwrap_or_default() {
            "task_started" => vec![ext("task", json!({ "kind": "started", "task": task, "call": call, "parent": line["parent_task_id"].as_str().filter(|parent| !parent.is_empty()) }))],
            "task_progress" => {
                let usage = &line["usage"];
                let said = |key: &str| line[key].as_str().map(str::trim).filter(|said| !said.is_empty());
                vec![ext("task", json!({
                    "kind": "progress", "task": task, "call": call,
                    "tokens": usage["total_tokens"].as_u64().unwrap_or(0), "tool_uses": usage["tool_uses"].as_u64().unwrap_or(0), "duration_ms": usage["duration_ms"].as_u64().unwrap_or(0),
                    "agent": said("subagent_type"), "last_tool": said("last_tool_name"), "summary": said("summary"),
                    "workflow": line.get("workflow_progress").filter(|flow| flow.is_array()),
                }))]
            }
            subtype => {
                let mut said = Vec::new();
                let ended = line["patch"]["status"].as_str().or(line["status"].as_str()).filter(|status| ["completed", "failed", "stopped", "killed"].contains(status));
                if let (Some(task), Some(status)) = (task, ended) {
                    said.push(ext("task", json!({ "kind": "ended", "task": task, "status": status })));
                }
                if let (true, Some(task), Some(status)) = (subtype == "task_notification", task, line["status"].as_str()) {
                    said.push(ext("task", json!({
                        "kind": "notice", "task": task, "status": status, "call": call,
                        "summary": line["summary"].as_str().unwrap_or_default(), "report": line["summary_is_report"] == true,
                    })));
                    // Only tasks heard of in the live set count: a command that ran in the foreground sends a notice too.
                    if let Some((kind, description, started)) = self.tasks.get(task).cloned() {
                        let job = match kind.as_str() {
                            "local_agent" => "agent",
                            "local_bash" => "command",
                            _ if kind.starts_with("monitor") => "monitor",
                            _ => "task",
                        };
                        let summary = line["summary"].as_str().unwrap_or_default();
                        let report = (line["summary_is_report"] == true || status != "completed").then(|| summary.to_owned()).filter(|report| !report.is_empty());
                        let body = ItemBody::Job {
                            job: job.into(),
                            title: description,
                            outcome: status.to_owned(),
                            duration_ms: Some(now.saturating_sub(started)).filter(|_| started > 0),
                            report,
                            call: call.map(str::to_owned),
                            task: Some(task.to_owned()),
                        };
                        let (_, made) = frames.placed(None, if status == "failed" { ItemStatus::Failed } else { ItemStatus::Done }, now, body, Vec::new(), Place::End);
                        self.sent(&made);
                        said.extend(plain(made));
                    }
                }
                said
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::lines::{self, Blocks};

    /// What a program's lines come to, as the frames a main sends: `Frames`, then what is Claude Code's own.
    struct Program {
        frames: Frames,
        blocks: Blocks,
        extras: Extras,
    }

    impl Program {
        fn new() -> Self {
            Self { frames: Frames::new("/work"), blocks: Blocks::default(), extras: Extras::default() }
        }

        fn hear(&mut self, line: Value, now: u64) -> Vec<Value> {
            let events = lines::events(&line, &mut self.blocks);
            let mut made = self.frames.heard(&line, &events, now);
            let beside = self.extras.line(&mut self.frames, &line, &events, &mut made, now);
            let mut said: Vec<Value> = made.iter().map(wire::Frame::to_json).collect();
            said.extend(beside);
            said
        }
    }

    fn types(frames: &[Value]) -> Vec<&str> {
        frames.iter().map(|frame| frame["type"].as_str().unwrap()).collect()
    }

    #[test]
    fn a_turn_says_what_it_spent_and_what_a_second_try_depends_on() {
        let mut program = Program::new();
        let said = program.hear(json!({ "type": "result", "subtype": "error_during_execution", "is_error": true, "result": "overloaded", "api_error_status": 529, "total_cost_usd": 0.5, "duration_ms": 900, "num_turns": 1, "usage": { "input_tokens": 10, "output_tokens": 20, "cache_read_input_tokens": 30, "cache_creation_input_tokens": 40 } }), 1);
        assert_eq!(types(&said), ["turn.done", "x.claude.turn"]);
        assert_eq!(said[0]["spend"], json!({ "input": 10, "output": 20, "cache_read": 30, "cache_write": 40, "cost": 0.5 }));
        assert_eq!((&said[1]["retryable"], &said[1]["cost_total"]), (&json!(true), &json!(0.5)));
        // Its share of the cost is what came since the turn before.
        let said = program.hear(json!({ "type": "result", "subtype": "success", "result": "ok", "total_cost_usd": 0.75, "duration_ms": 10, "num_turns": 1, "usage": { "output_tokens": 5 } }), 2);
        assert_eq!(said[0]["spend"]["cost"], json!(0.25));
    }

    #[test]
    fn a_compaction_is_an_item_and_its_status_ends_with_it() {
        let mut program = Program::new();
        let said = program.hear(json!({ "type": "system", "subtype": "status", "status": "compacting" }), 1);
        assert_eq!((&said[0]["type"], &said[0]["state"], &said[0]["detail"]), (&json!("session.status"), &json!("working"), &json!("Compacting the conversation")));
        let said = program.hear(json!({ "type": "system", "subtype": "compact_boundary", "compact_metadata": { "trigger": "auto", "pre_tokens": 120000, "post_tokens": 18000 } }), 2);
        assert_eq!(types(&said), ["session.status", "item.updated"]);
        assert_eq!((&said[1]["item"]["kind"], &said[1]["item"]["trigger"], &said[1]["item"]["tokens_before"]), (&json!("compaction"), &json!("auto"), &json!(120000)));
    }

    #[test]
    fn a_retry_is_a_status_with_when_it_goes_on_and_ends_with_the_next_message() {
        let mut program = Program::new();
        let said = program.hear(json!({ "type": "system", "subtype": "api_retry", "retry_delay_ms": 2500, "attempt": 2, "max_retries": 5 }), 1_000);
        assert_eq!((&said[0]["state"], &said[0]["detail"], &said[0]["retry_at"]), (&json!("retrying"), &json!("Retrying in 3s, attempt 2 of 5"), &json!(3_500)));
        let said = program.hear(json!({ "type": "stream_event", "event": { "type": "content_block_start", "content_block": { "type": "text" } } }), 2);
        assert_eq!((&said[0]["type"], &said[0]["state"]), (&json!("session.status"), &json!("working")));
    }

    #[test]
    fn a_denied_call_is_a_warning_under_its_row_and_an_auto_mode_block_says_what_to_retry() {
        let mut program = Program::new();
        program.hear(json!({ "type": "assistant", "message": { "id": "m1", "content": [{ "type": "tool_use", "id": "c1", "name": "Bash", "input": { "command": "rm -rf /" } }] } }), 1);
        let said = program.hear(json!({ "type": "system", "subtype": "permission_denied", "tool_name": "Bash", "tool_use_id": "c1", "decision_reason_type": "classifier", "decision_reason": "it deletes everything" }), 2);
        assert_eq!(types(&said), ["x.claude.blocked", "notice"]);
        assert_eq!((&said[0]["call"], &said[0]["tool"]), (&json!("c1"), &json!("Bash")));
        assert_eq!((&said[1]["level"], &said[1]["text"], &said[1]["after"]), (&json!("warning"), &json!("Auto mode blocked Bash: it deletes everything"), &json!("c1")));
        // A note that repeats the one before it is left out.
        let again = program.hear(json!({ "type": "system", "subtype": "notification", "text": "Same" }), 3);
        assert_eq!(types(&again), ["notice"]);
        assert_eq!(program.hear(json!({ "type": "system", "subtype": "notification", "text": "Same" }), 4), Vec::<Value>::new());
    }

    #[test]
    fn a_rewind_cuts_back_to_before_its_message_and_a_clear_starts_over() {
        let mut program = Program::new();
        for (uuid, text) in [("u1", "one"), ("u2", "two")] {
            let made = program.frames.sent(uuid, text, Vec::new(), true, 1);
            program.extras.sent(&made);
        }
        let said = program.hear(json!({ "type": "last-prompt", "rewound": true, "cutUuid": "u2" }), 2);
        assert_eq!((&said[0]["type"], &said[0]["after"]), (&json!("items.cut"), &json!("u1")));
        let said = program.hear(json!({ "type": "conversation_reset", "new_conversation_id": "s2" }), 3);
        assert_eq!(types(&said), ["tasks", "items.cut", "x.claude.reset"]);
        assert_eq!(said[2]["conversation"], json!("s2"));
    }

    #[test]
    fn a_background_task_that_ended_is_a_job_for_the_tasks_heard_of() {
        let mut program = Program::new();
        program.hear(json!({ "type": "system", "subtype": "background_tasks_changed", "tasks": [{ "task_id": "t1", "task_type": "local_bash", "description": "Build", "parent_task_id": "" }] }), 1_000);
        let said = program.hear(json!({ "type": "system", "subtype": "task_notification", "task_id": "t1", "status": "failed", "summary": "exit 1", "tool_use_id": "c9" }), 4_000);
        assert_eq!(types(&said), ["x.claude.task", "x.claude.task", "item.updated"]);
        assert_eq!((&said[0]["kind"], &said[0]["status"]), (&json!("ended"), &json!("failed")));
        let job = &said[2]["item"];
        assert_eq!((&job["kind"], &job["job"], &job["title"], &job["outcome"], &job["duration_ms"], &job["report"], &job["call"]), (&json!("job"), &json!("command"), &json!("Build"), &json!("failed"), &json!(3000), &json!("exit 1"), &json!("c9")));
        // A command that ran in the foreground sends a notice too: no job for it.
        let said = program.hear(json!({ "type": "system", "subtype": "task_notification", "task_id": "other", "status": "completed" }), 5_000);
        assert_eq!(types(&said), ["x.claude.task", "x.claude.task"]);
    }

    #[test]
    fn a_hook_is_a_status_while_it_runs_and_a_notice_when_it_fails() {
        let mut program = Program::new();
        let said = program.hear(json!({ "type": "system", "subtype": "hook_started", "hook_name": "lint" }), 1);
        assert_eq!(said[0]["detail"], json!("Running lint hook"));
        let said = program.hear(json!({ "type": "system", "subtype": "hook_response", "hook_name": "lint", "outcome": "error", "stderr": "bad", "exit_code": 2 }), 2);
        assert_eq!((types(&said), &said[1]["text"]), (vec!["session.status", "notice"], &json!("lint hook failed: bad")));
    }
}

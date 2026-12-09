//! Claude Code's session as `wings.session.v1` frames (`wings_plugin::session_provider`), the words the chat will draw any
//! provider's sessions from: what its lines say (`claude_in::events`) as the frames a provider streams, and `describe`.
//! The conversation folds these (`conversation.rs`); the item ids they carry are the ones `event.rs` describes.
//!
//! What has no frame stays the chat's own: Claude Code's dialogs (a refusal, a consent, auto mode's fallback), its
//! background tasks, a rewind, and the models and commands (`models` and `commands` answer those). An answer to a request
//! closes it (`answered`); a message the chat sends is an item as it is sent (`sent`).

use std::collections::{HashMap, HashSet};

use serde_json::Value;
use wings_plugin::session_provider::{
    self as wire, Capabilities, DeltaField, Delivery, Describe, Effect, FieldInput, ItemBody, ItemStatus, NoticeLevel, RequestKind, RequestOption, SessionState,
    TaskStatus, ToolAction, TurnIds, TurnStatus,
};

use super::claude_in::{self, Blocks};
use super::event::{Block, Event, Permission, Window};
use super::{Item, PLAN_APPROVALS, Progress, ask_detail, edit_key, exit_code, option_preview, progress, said_or_finished, summary};
use crate::elicitation::{Elicitation, Field, Input, Kind as ElicitKind};

/// Where a new entry goes: the wire says it as `after` ("" for the very start, an id for right after that entry, nothing
/// for the end), which stays at the edge (`of_wire`, `wire`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Place {
    Start,
    After(String),
    End,
}

impl Place {
    pub fn of_wire(after: Option<&str>) -> Self {
        match after {
            Some("") => Self::Start,
            Some(id) => Self::After(id.to_owned()),
            None => Self::End,
        }
    }

    pub fn wire(self) -> Option<String> {
        match self {
            Self::Start => Some(String::new()),
            Self::After(id) => Some(id),
            Self::End => None,
        }
    }
}

/// Who Claude Code is to the chat, and what it can do. `version` is the Claude Code the chats run.
pub fn describe(version: &str) -> Describe {
    Describe {
        id: "claude".into(),
        name: "Claude Code".into(),
        icon: "claude".into(),
        version: version.into(),
        capabilities: Capabilities {
            fork: true,
            // A message sent while it works is read at its next step.
            steer: true,
            resume: true,
            compact: true,
            revert: true,
            questions: true,
            plans: true,
            edit_before_allow: true,
            limits: true,
            cost: true,
            transcript: true,
            // A call's output comes whole, with its result.
            streams_tool_output: false,
            turn_ids: TurnIds::None,
        },
    }
}

/// Turns a Claude Code session's lines into frames, in order. One per session: it counts `seq`, names the items with no
/// id of their own, and keeps what an item sent again whole needs (a call's input, the checklist).
#[derive(Debug, Default)]
pub struct Frames {
    folder: String,
    /// The session's id, once Claude Code says it.
    session: String,
    seq: u64,
    blocks: Blocks,
    /// The last item that had an id of its own, which one with none is named after, and how many came since it.
    anchor: Option<String>,
    unnamed: u64,
    named: HashSet<String>,
    /// The calls waiting for their output, whole, to send again with it.
    calls: HashMap<String, wire::Item>,
    /// The message streaming now, and how many of its blocks have started.
    streaming: Option<(String, usize)>,
    /// The text block streaming now, and how many bytes of it came.
    writing: Option<(String, u64)>,
    checklist: Vec<wire::Task>,
    /// TaskCreate calls waiting for the number their output gives: (call, text, what it reads as while it runs).
    creating: Vec<(String, String, Option<String>)>,
    /// The requests open, and whether each is an MCP server's form.
    open: Vec<(String, bool)>,
    /// A turn is open: from its first request to its end.
    turn_open: bool,
    /// The person asked to stop the turn, which then ends as interrupted, not failed.
    stopping: bool,
    /// The prompt cache's clock, which the requests restart.
    cache: crate::spend::CacheClock,
    /// How many tokens the context window holds, once Claude Code has said it: each message then says how full it is.
    window: Option<u64>,
    /// The context and the cache's end last sent, so a message that changes neither sends no `usage`.
    context: Option<wire::ContextUsage>,
    cache_until: Option<u64>,
    /// When the thinking block streaming now began (ms), for how long the thought took; 0 when none is.
    thought_since: u64,
}

impl Frames {
    /// The frames of a session that runs in `folder`.
    pub fn new(folder: &str) -> Self {
        Self { folder: folder.to_owned(), ..Self::default() }
    }

    /// The frames one line Claude Code printed, or one transcript entry, makes; `now` is when it came (ms), for an item a
    /// transcript gives no time. A subagent's own lines belong to its session, not this one.
    pub fn line(&mut self, line: &Value, now: u64) -> Vec<wire::Frame> {
        if !line["parent_tool_use_id"].is_null() {
            return Vec::new();
        }
        let mut blocks = std::mem::take(&mut self.blocks);
        let events = claude_in::events(line, &mut blocks);
        self.blocks = blocks;
        self.heard(line, &events, now)
    }

    /// The frames one of the session's own lines makes, from the `events` read from it (`claude_in::events`), as the
    /// session that reads them both shares them.
    pub fn heard(&mut self, line: &Value, events: &[Event], now: u64) -> Vec<wire::Frame> {
        let (mut said, done) = self.opening(line);
        if !done {
            said.extend(events.iter().flat_map(|event| self.event(event, now)));
        }
        said
    }

    /// The frames `line` makes as a whole, before its events, and whether it makes no others.
    pub fn opening(&mut self, line: &Value) -> (Vec<wire::Frame>, bool) {
        // `/clear`, `/new` and `/reset` start the conversation over as a new session: its checklist is gone.
        if line["type"] == "conversation_reset" {
            let Some(id) = line["new_conversation_id"].as_str() else {
                return (Vec::new(), true);
            };
            self.session = id.to_owned();
            (self.checklist, self.creating) = (Vec::new(), Vec::new());
            // The calls it asked to allow are gone with it; what an MCP server asks waits on.
            let (forms, asks): (Vec<_>, Vec<_>) = std::mem::take(&mut self.open).into_iter().partition(|(_, form)| *form);
            self.open = forms;
            let closed = asks.into_iter().map(|(id, _)| wire::Event::RequestClosed { id, outcome: wire::Outcome::Cancelled, option: None });
            return (self.frames(closed.chain([wire::Event::Tasks(Vec::new())]).collect()), true);
        }
        // Every turn starts with this status, also one a finished background task starts by itself (as `Session` reads it).
        let mut said = Vec::new();
        if line["type"] == "system" && line["subtype"] == "status" && line["status"] == "requesting" && !std::mem::replace(&mut self.turn_open, true) {
            said.extend(self.frames(vec![wire::Event::TurnStarted]));
        }
        (said, false)
    }

    /// A row the session made of its own, as `item` (`id` when it has one already, as a row it changed), placed at `place`,
    /// with its id. Nothing for a row no frame says (a card, a turn's
    /// end, which `turn.done` says).
    pub fn row(&mut self, item: &Item, id: Option<String>, place: Place, now: u64) -> Option<(String, Vec<wire::Frame>)> {
        let done = |failed: bool| if failed { ItemStatus::Failed } else { ItemStatus::Done };
        // A call, and a command of yours, is the item its own id names.
        let id = id.or_else(|| if let Item::Tool(tool) | Item::Shell(tool) = item { Some(tool.id.clone()) } else { None });
        let (status, body, pictures) = match item {
            Item::Error(text) | Item::Notice(text) => {
                let level = if matches!(item, Item::Error(_)) { NoticeLevel::Error } else { NoticeLevel::Info };
                let id = id.unwrap_or_else(|| format!("notice-{}", self.seq + 1));
                let frames = self.frames(vec![wire::Event::Notice { level, text: text.clone(), retry_at: None, id: Some(id.clone()), after: place.wire() }]);
                return Some((id, frames));
            }
            Item::User(text) => (ItemStatus::Done, user_body(text), Vec::new()),
            Item::UserImages(text, pictures) => (ItemStatus::Done, user_body(text), pictures.clone()),
            Item::Text(text) => (ItemStatus::Done, ItemBody::AssistantMessage { text: text.clone(), phase: None }, Vec::new()),
            Item::Images(pictures) => (ItemStatus::Done, ItemBody::AssistantMessage { text: String::new(), phase: None }, pictures.clone()),
            Item::Thought(text, ms) => (ItemStatus::Done, ItemBody::Reasoning { text: Some(text.clone()), summary: None, tokens: None, duration_ms: (*ms > 0).then_some(*ms) }, Vec::new()),
            Item::Report(report) => (
                ItemStatus::Done,
                ItemBody::Subagent { name: report.name.clone(), session: report.from.clone(), summary: Some(report.text.clone()), note: report.note.clone() },
                Vec::new(),
            ),
            Item::Tool(tool) | Item::Shell(tool) => (
                tool.output.as_ref().map_or(ItemStatus::Running, |(_, failed)| done(*failed)),
                ItemBody::Tool {
                    name: tool.name.clone(),
                    action: if matches!(item, Item::Shell(_)) { ToolAction::Run } else { action(&tool.name) },
                    title: tool.summary.clone(),
                    // The session's row keeps the input only as what it shows (`Tool::input`), not as the JSON Claude sent, so
                    // the conversation's input is what the line that made the call said (`said`): a row told again leaves it.
                    input: Value::Null,
                    output: tool.output.as_ref().map(|(output, _)| output.clone()),
                    exit_code: None,
                    summary: None,
                    by_person: matches!(item, Item::Shell(_)),
                },
                tool.images.clone(),
            ),
            Item::Note(title, text) => (ItemStatus::Done, ItemBody::Note { title: title.clone(), text: text.clone() }, Vec::new()),
            Item::Divider(text) => (ItemStatus::Done, ItemBody::Divider { text: text.clone() }, Vec::new()),
            Item::Finished(job) => (
                done(job.failed()),
                ItemBody::Job {
                    job: job.kind.to_lowercase(),
                    title: job.description.clone(),
                    outcome: job.status.clone(),
                    duration_ms: job.took,
                    report: Some(job.report.clone()).filter(|report| !report.is_empty()),
                    call: Some(job.call.clone()).filter(|call| !call.is_empty()),
                    task: Some(job.task.clone()).filter(|task| !task.is_empty()),
                },
                Vec::new(),
            ),
            Item::Allowed(what, detail) => (ItemStatus::Done, ItemBody::Allowed { what: what.clone(), detail: detail.clone() }, Vec::new()),
            Item::Ask(_) | Item::Stopped | Item::Worked(..) => return None,
        };
        Some(self.placed(id, status, now, body, pictures, place))
    }

    /// A row the session made of its own that the frames give as an item of their own kind, like a compaction: placed
    /// at `place`.
    pub fn row_as(&mut self, body: ItemBody, place: Place, now: u64) -> (String, Vec<wire::Frame>) {
        self.placed(None, ItemStatus::Done, now, body, Vec::new(), place)
    }

    fn placed(&mut self, id: Option<String>, status: ItemStatus, now: u64, body: ItemBody, pictures: Vec<String>, place: Place) -> (String, Vec<wire::Frame>) {
        let mut said = self.item(id.as_ref(), status, now, body);
        let mut id = String::new();
        if let Some(wire::Event::ItemUpdated(item)) = said.first_mut() {
            (item.pictures, item.after, id) = (pictures, place.wire(), item.id.clone());
        }
        (id, self.frames(said))
    }

    /// The conversation was cut back to the item `after`, or to nothing.
    pub fn cut(&mut self, after: Option<String>) -> Vec<wire::Frame> {
        self.frames(vec![wire::Event::ItemsCut { after }])
    }

    /// The chat asked Claude Code to stop the turn: its end is an interrupted turn.
    pub fn interrupt(&mut self) {
        self.stopping = true;
    }

    /// A message of yours the chat sent (`uuid`, with the pictures `pictures` given to Wings), shown before Claude Code
    /// reads it; `starts` when it starts a turn. Claude Code's own line for it, in a transcript read back, is the same item.
    pub fn sent(&mut self, uuid: &str, text: &str, pictures: Vec<String>, starts: bool, now: u64) -> Vec<wire::Frame> {
        let body = ItemBody::UserMessage { text: text.to_owned(), files: Vec::new(), delivery: Delivery::Queue, from_elsewhere: false, from: None };
        let mut said = self.item(Some(&uuid.to_owned()), ItemStatus::Done, now, body);
        pictured(&mut said, pictures);
        if starts && !std::mem::replace(&mut self.turn_open, true) {
            said.insert(0, wire::Event::TurnStarted);
        }
        self.frames(said)
    }

    /// You answered the request `id` with the option `option`: it closes. Nothing for one that isn't open.
    pub fn answered(&mut self, id: &str, option: Option<String>) -> Vec<wire::Frame> {
        self.close(id, wire::Outcome::Answered, option)
    }

    /// The request `id` went with the part of the conversation that was cut (a rewind): it closes, unanswered.
    pub fn withdrawn(&mut self, id: &str) -> Vec<wire::Frame> {
        self.close(id, wire::Outcome::Cancelled, None)
    }

    fn close(&mut self, id: &str, outcome: wire::Outcome, option: Option<String>) -> Vec<wire::Frame> {
        let Some(at) = self.open.iter().position(|(open, _)| open == id) else {
            return Vec::new();
        };
        self.open.remove(at);
        self.frames(vec![wire::Event::RequestClosed { id: id.to_owned(), outcome, option }])
    }

    /// The frames one event makes.
    pub fn event(&mut self, event: &Event, now: u64) -> Vec<wire::Frame> {
        let said = self.said(event, now);
        self.frames(said)
    }

    /// Frames of `said`, numbered from the last sent: what an event said (`said`) once the session took it in.
    pub(crate) fn made(&mut self, said: Vec<wire::Event>) -> Vec<wire::Frame> {
        self.frames(said)
    }

    fn frames(&mut self, said: Vec<wire::Event>) -> Vec<wire::Frame> {
        said.into_iter()
            .map(|event| {
                self.seq += 1;
                wire::Frame { session: self.session.clone(), seq: self.seq, turn: None, event }
            })
            .collect()
    }

    /// What one event says, unnumbered.
    pub(crate) fn said(&mut self, event: &Event, now: u64) -> Vec<wire::Event> {
        let at = |at: &Option<f64>| at.map_or(now, |at| at as u64);
        match event {
            Event::Started { id, model, mode, .. } => {
                if let Some(id) = id {
                    self.session = id.clone();
                }
                vec![wire::Event::SessionStarted {
                    folder: self.folder.clone(),
                    branch: None,
                    model: model.clone().unwrap_or_default(),
                    mode: mode.clone().unwrap_or_else(|| "default".into()),
                    account: None,
                    parent: None,
                }]
            }
            Event::Title { text, chosen } => vec![wire::Event::SessionTitle { title: text.clone(), chosen: *chosen }],
            Event::Suggestion(text) => vec![wire::Event::Suggestion { text: text.clone() }],
            Event::State(state) => {
                let state = match state.as_str() {
                    "idle" => {
                        self.turn_open = false;
                        SessionState::Idle
                    }
                    "running" => SessionState::Working,
                    "requires_action" => SessionState::WaitingApproval,
                    _ => return Vec::new(),
                };
                vec![wire::Event::SessionStatus { state, detail: None, retry_at: None }]
            }
            Event::Limits(windows) | Event::LimitsRead(windows) | Event::UsageView(Ok((_, windows))) => limits(windows),
            Event::ContextView(Ok(Some(detail))) => {
                self.window = Some(detail.most);
                self.usage(Some(wire::ContextUsage { used: detail.used, window: detail.most }))
            }
            Event::ContextRead { used, most } => {
                self.window = Some(*most);
                self.usage(Some(wire::ContextUsage { used: *used, window: *most }))
            }
            Event::Assistant { usage, at: when, .. } => {
                // A transcript says when each message was; a live line is the request being heard, which `RequestSent`
                // already timed.
                match when {
                    Some(when) => self.cache.requested_at(*when as u64, usage),
                    None if self.cache.requested == 0 => self.cache.requested_at(now, usage),
                    None => self.cache.note_cache(usage),
                }
                // What the window holds now: everything sent in, cached or not, and what came out.
                let used: u64 = ["input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens", "output_tokens"].iter().filter_map(|key| usage[*key].as_u64()).sum();
                let context = self.window.filter(|_| used > 0).map(|window| wire::ContextUsage { used, window });
                self.usage(context)
            }
            Event::Permission(asked) => {
                self.open.push((asked.request.clone(), false));
                vec![wire::Event::RequestOpened(request(asked, now))]
            }
            Event::Elicitation(asked) => {
                self.open.push((asked.request.clone(), true));
                vec![wire::Event::RequestOpened(form(asked, now))]
            }
            Event::Cancelled { request } => match self.open.iter().position(|(open, _)| open == request) {
                Some(at) => {
                    self.open.remove(at);
                    vec![wire::Event::RequestClosed { id: request.clone(), outcome: wire::Outcome::Cancelled, option: None }]
                }
                None => Vec::new(),
            },
            Event::TurnDone { failed, said, took_ms, cost_total, .. } => {
                (self.streaming, self.writing, self.turn_open) = (None, None, false);
                // A stopped turn ends as an error, with Claude Code's diagnostics as its text, which say nothing to you.
                let stopped = std::mem::take(&mut self.stopping);
                let error = (*failed && !stopped).then(|| said.clone().filter(|said| !said.is_empty()).unwrap_or_else(|| "The turn ended with an error.".into()));
                vec![wire::Event::TurnDone {
                    status: if stopped { TurnStatus::Interrupted } else if *failed { TurnStatus::Failed } else { TurnStatus::Completed },
                    error,
                    duration_ms: took_ms.unwrap_or(0.0) as u64,
                    usage: cost_total.map(|cost| wire::Usage { cost: Some(cost), ..Default::default() }),
                    spend: None,
                }]
            }
            // The request has gone out, which restarts the prompt cache's clock.
            Event::RequestSent { id, usage } => {
                (self.streaming, self.writing) = (id.clone().map(|id| (id, 0)), None);
                self.cache.requested_at(now, usage);
                self.usage(None)
            }
            Event::BlockStarted(block) => {
                if *block == Block::Thinking {
                    self.thought_since = now;
                }
                let Some((message, started)) = &mut self.streaming else {
                    return Vec::new();
                };
                let item = format!("{message}/{started}");
                *started += 1;
                self.writing = (*block == Block::Text).then_some((item, 0));
                Vec::new()
            }
            Event::BlockStopped => {
                self.writing = None;
                Vec::new()
            }
            Event::TextDelta(chunk) => match &mut self.writing {
                Some((item, offset)) => {
                    let delta = wire::Event::ItemDelta { id: item.clone(), field: DeltaField::Text, offset: *offset, chunk: chunk.clone() };
                    *offset += chunk.len() as u64;
                    vec![delta]
                }
                None => Vec::new(),
            },
            Event::Said { item, text, at: when } if !text.is_empty() => {
                self.item(Some(item), ItemStatus::Done, at(when), ItemBody::AssistantMessage { text: text.clone(), phase: None })
            }
            Event::Thought { item, text } => {
                // How long it took, from its block's start, as the chat times it: unknown for one read whole.
                let took = if self.thought_since > 0 { now.saturating_sub(self.thought_since) } else { 0 };
                self.thought_since = 0;
                if text.is_empty() {
                    return Vec::new();
                }
                self.item(Some(item), ItemStatus::Done, now, ItemBody::Reasoning { text: Some(text.clone()), summary: None, tokens: None, duration_ms: (took > 0).then_some(took) })
            }
            // A reply's pictures, as a reply of its own with no words.
            Event::Pictures { item, pictures } => {
                let mut said = self.item(Some(item), ItemStatus::Done, now, ItemBody::AssistantMessage { text: String::new(), phase: None });
                pictured(&mut said, pictures.clone());
                said
            }
            // A subagent's report to its caller is its last word: a reply, whole, not a call.
            Event::ToolStarted { id, name, input, at: when } if name == super::HANDBACK && input["message"].as_str().is_some_and(|report| !report.trim().is_empty()) => {
                let report = input["message"].as_str().unwrap_or_default().trim().to_owned();
                self.item(Some(id).filter(|id| !id.is_empty()), ItemStatus::Done, at(when), ItemBody::AssistantMessage { text: report, phase: None })
            }
            Event::ToolStarted { id, name, input, at: when } => {
                let tool = ItemBody::Tool {
                    name: name.clone(),
                    action: action(name),
                    title: summary(name, input),
                    input: (*input).clone(),
                    output: None,
                    exit_code: None,
                    summary: None,
                    by_person: false,
                };
                let mut said = self.item(Some(id).filter(|id| !id.is_empty()), ItemStatus::Running, at(when), tool);
                if let Some(wire::Event::ItemUpdated(item)) = said.first() {
                    self.calls.insert(item.id.clone(), item.clone());
                }
                said.extend(self.track(name, id, input));
                said
            }
            Event::ToolOutput { id, output, images, failed, .. } => {
                let mut said = Vec::new();
                // A call's output ends it: it isn't kept past that, which kept every call's input and output twice.
                if let Some(mut item) = self.calls.remove(id) {
                    item.status = if *failed { ItemStatus::Failed } else { ItemStatus::Done };
                    item.pictures = images.clone();
                    if let ItemBody::Tool { output: out, exit_code: code, action, .. } = &mut item.body {
                        *out = Some(output.clone());
                        *code = (*action == ToolAction::Run).then(|| exit_code(output).map(i64::from)).flatten();
                    }
                    said.push(wire::Event::ItemUpdated(item));
                }
                // "Task #3 created successfully: ..."
                if let Some(at) = self.creating.iter().position(|(call, ..)| call == id) {
                    let (_, text, active) = self.creating.remove(at);
                    let number = output.strip_prefix("Task #").and_then(|rest| rest.split_whitespace().next());
                    if let (Some(number), false) = (number, failed) {
                        self.checklist.push(wire::Task { id: number.to_owned(), text, status: TaskStatus::Pending, active });
                        said.push(wire::Event::Tasks(self.checklist.clone()));
                    }
                }
                said
            }
            Event::UserMessage { content, uuid, .. } => self.user(uuid.as_ref(), content, None, now),
            Event::Attached { content, uuid } => self.user(uuid.as_ref(), content, None, now),
            Event::Relayed { from, said, uuid } => self.user(uuid.as_ref(), &Value::String(said.clone()), Some(from), now),
            Event::HandedBack { from, name, text, note, call, at: when } => {
                let id = Some(format!("{call}/report")).filter(|_| !call.is_empty());
                let body = ItemBody::Subagent { name: name.clone(), session: from.clone(), summary: Some(text.clone()), note: note.clone() };
                self.item(id.as_ref(), ItemStatus::Done, at(when), body)
            }
            Event::Failure(said) => vec![wire::Event::Notice { level: NoticeLevel::Error, text: said.clone(), retry_at: None, id: None, after: None }],
            _ => Vec::new(),
        }
    }

    /// An item, by its own id, or named after the last one that had one.
    fn item(&mut self, id: Option<&String>, status: ItemStatus, at: u64, body: ItemBody) -> Vec<wire::Event> {
        let id = match id {
            Some(id) => {
                if self.named.insert(id.clone()) {
                    (self.anchor, self.unnamed) = (Some(id.clone()), 0);
                }
                id.clone()
            }
            None => {
                self.unnamed += 1;
                format!("{}+{}", self.anchor.as_deref().unwrap_or("start"), self.unnamed)
            }
        };
        vec![wire::Event::ItemUpdated(wire::Item { id, status, parent: None, at, body, pictures: Vec::new(), after: None })]
    }

    /// A message of yours, or one sent from elsewhere (`from`, who sent it): one item for each text the chat shows as yours,
    /// the pictures on the first, none when it is only tool results or what Claude Code adds in your name (a task's notice,
    /// a command's output). Pictures with no text of yours are a message of their own.
    fn user(&mut self, uuid: Option<&String>, content: &Value, from: Option<&String>, now: u64) -> Vec<wire::Event> {
        let (pieces, pictures): (Vec<&str>, Vec<String>) = match content {
            Value::String(text) => (vec![text.as_str()], Vec::new()),
            _ => {
                let blocks = content.as_array().map(Vec::as_slice).unwrap_or_default();
                let texts = blocks.iter().filter(|block| block["type"] == "text").filter_map(|block| block["text"].as_str()).filter(|text| !text.starts_with("[Request interrupted by user"));
                (texts.collect(), blocks.iter().filter(|block| block["type"] == "image").filter_map(crate::images::id_of_block).collect())
            }
        };
        let mut said: Vec<String> = pieces
            .into_iter()
            .flat_map(|text| match from {
                Some(_) => vec![text.trim().to_owned()],
                None => said_or_finished(text).into_iter().filter_map(|item| if let Item::User(text) = item { Some(text) } else { None }).collect(),
            })
            .filter(|text| !text.is_empty())
            .collect();
        if said.is_empty() && !pictures.is_empty() {
            said.push(String::new());
        }
        let mut out = Vec::new();
        for (n, text) in said.into_iter().enumerate() {
            let id = match n {
                0 => uuid.cloned(),
                n => uuid.map(|uuid| format!("{uuid}/{n}")),
            };
            let body = ItemBody::UserMessage { text, files: Vec::new(), delivery: Delivery::Queue, from_elsewhere: from.is_some(), from: from.cloned() };
            let mut item = self.item(id.as_ref(), ItemStatus::Done, now, body);
            if n == 0 {
                pictured(&mut item, pictures.clone());
            }
            out.extend(item);
        }
        out
    }

    /// The checklist after a call that changes it, whole, or nothing.
    fn track(&mut self, tool: &str, id: &str, input: &Value) -> Vec<wire::Event> {
        let text = |key: &str| input[key].as_str().map(str::to_owned);
        match tool {
            "TodoWrite" => {
                let Some(todos) = input["todos"].as_array() else {
                    return Vec::new();
                };
                self.checklist = todos
                    .iter()
                    .enumerate()
                    .filter_map(|(n, todo)| {
                        Some(wire::Task {
                            id: (n + 1).to_string(),
                            text: todo["content"].as_str()?.to_owned(),
                            status: status(todo["status"].as_str().unwrap_or_default()),
                            active: todo["activeForm"].as_str().map(str::to_owned),
                        })
                    })
                    .collect();
            }
            "TaskCreate" => {
                if let Some(subject) = text("subject") {
                    self.creating.push((id.to_owned(), subject, text("activeForm")));
                }
                return Vec::new();
            }
            "TaskUpdate" => {
                let task = input["taskId"].as_str().map(str::to_owned).or_else(|| input["taskId"].as_u64().map(|n| n.to_string()));
                let Some(at) = task.and_then(|task| self.checklist.iter().position(|entry| entry.id == task)) else {
                    return Vec::new();
                };
                if input["status"] == "deleted" {
                    self.checklist.remove(at);
                } else {
                    let entry = &mut self.checklist[at];
                    if let Some(said) = input["status"].as_str() {
                        entry.status = status(said);
                    }
                    if let Some(subject) = text("subject") {
                        entry.text = subject;
                    }
                    if let Some(active) = text("activeForm") {
                        entry.active = Some(active);
                    }
                }
            }
            _ => return Vec::new(),
        }
        vec![wire::Event::Tasks(self.checklist.clone())]
    }
}

impl Frames {
    /// A `usage` frame with `context` and the cache's end, as far as either changed since the last one said them.
    fn usage(&mut self, context: Option<wire::ContextUsage>) -> Vec<wire::Event> {
        let context = context.filter(|context| self.context != Some(*context));
        let cache_until = self.cache.until().filter(|until| self.cache_until != Some(*until));
        if context.is_none() && cache_until.is_none() {
            return Vec::new();
        }
        self.context = context.or(self.context);
        self.cache_until = cache_until.or(self.cache_until);
        vec![wire::Event::Usage(wire::Usage { context, cache_until, ..Default::default() })]
    }
}

/// A message of the person's own.
fn user_body(text: &str) -> ItemBody {
    ItemBody::UserMessage { text: text.to_owned(), files: Vec::new(), delivery: Delivery::Queue, from_elsewhere: false, from: None }
}

/// Puts `pictures` on the item `said` holds.
fn pictured(said: &mut [wire::Event], pictures: Vec<String>) {
    if let Some(wire::Event::ItemUpdated(item)) = said.first_mut() {
        item.pictures = pictures;
    }
}

/// A `usage` frame with the windows, or none when there are none.
fn limits(windows: &[Window]) -> Vec<wire::Event> {
    if windows.is_empty() {
        return Vec::new();
    }
    let limits = windows.iter().map(|window| wire::Limit { label: window.label.into(), used: window.used, resets_at: window.resets.map(|at| at as u64) }).collect();
    vec![wire::Event::Usage(wire::Usage { limits, ..Default::default() })]
}

/// A checklist entry's state, from Claude Code's word for it.
fn status(said: &str) -> TaskStatus {
    match progress(said) {
        Progress::Pending => TaskStatus::Pending,
        Progress::Active => TaskStatus::Running,
        Progress::Done => TaskStatus::Done,
    }
}

/// What a tool of Claude Code's does.
fn action(tool: &str) -> ToolAction {
    match tool {
        "Read" | "NotebookRead" => ToolAction::Read,
        "Edit" | "MultiEdit" | "Write" | "NotebookEdit" => ToolAction::Edit,
        "Bash" | "BashOutput" | "KillShell" => ToolAction::Run,
        "Grep" | "Glob" => ToolAction::Search,
        "WebFetch" => ToolAction::Fetch,
        "WebSearch" => ToolAction::Web,
        _ if tool.starts_with("mcp__") => ToolAction::Mcp,
        _ => ToolAction::Other,
    }
}

fn option(id: &str, label: &str, effect: Effect) -> RequestOption {
    RequestOption { id: id.into(), label: label.into(), effect, warning: None }
}

/// The request a tool call that waits for you opens: a question, a plan to approve, or a call to allow, with the answers
/// the chat's card offers, in its order.
fn request(asked: &Permission, now: u64) -> wire::Request {
    let Permission { request, call, tool, input, rules, reason, caution, .. } = asked;
    let base = wire::Request {
        id: request.clone(),
        kind: RequestKind::Permission,
        item: call.clone(),
        title: ask_title(tool, input),
        detail: Some(ask_detail(tool, input)),
        options: Vec::new(),
        questions: Vec::new(),
        feedback: true,
        reason: reason.clone(),
        caution: *caution,
        at: Some(now),
        edit: edit_key(tool).map(|key| wire::EditField {
            key: key.into(),
            label: match tool.as_str() {
                "Bash" => "Command",
                "Write" => "File content",
                _ => "New text",
            }
            .into(),
            lines: if tool == "Bash" { 3 } else { 8 },
        }),
        url: None,
    };
    let questions = input["questions"].as_array().filter(|questions| !questions.is_empty());
    match tool.as_str() {
        "AskUserQuestion" if questions.is_some() => wire::Request {
            kind: RequestKind::Question,
            title: "Claude has a question".into(),
            detail: None,
            options: vec![option("skip", "Skip", Effect::Deny), option("submit", "Submit", Effect::AllowOnce)],
            // Claude Code takes the answers by the question's text.
            questions: questions
                .into_iter()
                .flatten()
                .map(|question| wire::Question {
                    id: question["question"].as_str().unwrap_or_default().to_owned(),
                    header: question["header"].as_str().filter(|header| !header.is_empty()).map(str::to_owned),
                    text: question["question"].as_str().unwrap_or_default().to_owned(),
                    options: question["options"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        // Every one, so a choice is the same place in the list as in Claude Code's.
                        .map(|choice| wire::QuestionOption {
                            label: choice["label"].as_str().unwrap_or_default().to_owned(),
                            description: choice["description"].as_str().map(str::to_owned),
                            preview: option_preview(choice).map(str::to_owned),
                            value: None,
                        })
                        .collect(),
                    multiple: question["multiSelect"] == true,
                    description: None,
                    required: false,
                    input: None,
                })
                .collect(),
            feedback: false,
            ..base
        },
        "ExitPlanMode" if input["plan"].is_string() => wire::Request {
            kind: RequestKind::Plan,
            title: "Claude's plan".into(),
            detail: input["plan"].as_str().map(str::to_owned),
            // Keep planning, then the approvals, by the mode each goes on in.
            options: std::iter::once(option("keep", "Keep planning", Effect::Deny))
                .chain(PLAN_APPROVALS.iter().map(|(label, mode, _)| {
                    let effect = match *mode {
                        "default" => Effect::AllowOnce,
                        "acceptEdits" => Effect::AllowSession,
                        _ => Effect::Other,
                    };
                    option(mode, label, effect)
                }))
                .collect(),
            ..base
        },
        _ => wire::Request {
            options: [Some(option("deny", "Don't allow", Effect::Deny)), Some(option("allow", "Allow", Effect::AllowOnce)), (!rules.is_empty()).then(|| option("always", "Always allow", Effect::AllowAlways))]
                .into_iter()
                .flatten()
                .collect(),
            ..base
        },
    }
}

/// A permission card's title in plain words, from the tool and its input. Never from Claude's description of a command,
/// which could say something else than the command does. A path is whole: the chat shows it from its folder.
pub(super) fn ask_title(tool: &str, input: &Value) -> String {
    let on_file = |verb: &str, key: &str| input[key].as_str().map_or_else(|| format!("Claude wants to {verb} a file"), |path| format!("Claude wants to {verb} {path}"));
    match tool {
        "Bash" => "Claude wants to run a command".into(),
        "Edit" | "MultiEdit" => on_file("edit", "file_path"),
        "NotebookEdit" => on_file("edit", "notebook_path"),
        "Write" => on_file("write", "file_path"),
        "WebFetch" => "Claude wants to open a web page".into(),
        "WebSearch" => "Claude wants to search the web".into(),
        tool => format!("Allow {tool}?"),
    }
}

/// What an MCP server asks: its form's fields as questions, or the link to open, with Cancel, Decline and the answer that
/// goes ahead. One the chat can't show says why, as a warning, and can only be declined or cancelled.
fn form(asked: &Elicitation, now: u64) -> wire::Request {
    let (questions, url, why, go) = match &asked.kind {
        ElicitKind::Form(fields) => (fields.iter().map(field).collect(), None, None, Some("Submit")),
        ElicitKind::Url(url) => (Vec::new(), Some(url.clone()), None, Some("Open and continue")),
        ElicitKind::Other(why) => (Vec::new(), None, Some(why.clone()), None),
    };
    wire::Request {
        id: asked.request.clone(),
        kind: RequestKind::Form,
        item: None,
        title: format!("Request from {}", asked.server),
        detail: Some(asked.message.clone()),
        options: [Some(option("cancel", "Cancel", Effect::Other)), Some(option("decline", "Decline", Effect::Deny)), go.map(|go| option("accept", go, Effect::AllowOnce))].into_iter().flatten().collect(),
        questions,
        feedback: false,
        caution: why.is_some(),
        reason: why,
        at: Some(now),
        edit: None,
        url,
    }
}

/// A field of a server's form as a question: its choices by the label shown, with the value the answer carries.
fn field(field: &Field) -> wire::Question {
    let (input, options) = match &field.input {
        Input::Text => (Some(FieldInput::Text), Vec::new()),
        Input::Number { whole } => (Some(if *whole { FieldInput::Integer } else { FieldInput::Number }), Vec::new()),
        Input::Bool => (Some(FieldInput::Boolean), Vec::new()),
        Input::Choice(choices) => (None, choices.iter().map(|(value, label)| wire::QuestionOption { label: label.clone(), description: None, preview: None, value: Some(value.clone()) }).collect()),
    };
    wire::Question {
        id: field.key.clone(),
        header: None,
        text: field.title.clone(),
        options,
        multiple: false,
        description: Some(field.description.clone()).filter(|said| !said.is_empty()),
        required: field.required,
        input,
    }
}

#[cfg(test)]
mod tests;

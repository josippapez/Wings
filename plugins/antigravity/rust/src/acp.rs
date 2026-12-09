//! What `agy acp` says, in the Agent Client Protocol (https://agentclientprotocol.com/protocol/prompt-turn), turned into
//! `wings.session.v1` frames for the chat. One `Mapper` per session: it takes the agent's `session/update` notifications,
//! its `session/request_permission` requests and the answers to the client's `session/prompt`, and what the person did in
//! the chat (a message sent, a card answered, Stop), and queues the frames each makes in `out`.
//!
//! Antigravity sends message chunks without a `messageId` (agy 1.5.27, fixtures/live.jsonl), so a message is the chunks
//! of one kind in a row: a chunk of another kind, a tool call or the end of the turn ends it.

use serde_json::{Map, Value, json};
use wings_plugin::{
    host,
    session_provider::{
        ContextUsage, DeltaField, Delivery, Effect, Event, Frame, Item, ItemBody, ItemStatus, NoticeLevel, Outcome, Request, RequestKind,
        RequestOption, Task, TaskStatus, ToolAction, TurnSpend, TurnStatus, Usage,
    },
};

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    User,
    Agent,
    Thought,
}

/// The message whose chunks come now.
struct Open {
    kind: Kind,
    id: String,
    text: String,
}

/// A permission request the agent waits on: the request id the chat answers, the JSON-RPC id the agent asked under, and
/// the option ids it offered.
struct Pending {
    request: String,
    rpc: Value,
    options: Vec<String>,
}

#[derive(Default)]
pub struct Mapper {
    /// The ACP session id, which is the session's id in every frame.
    pub session: String,
    pub folder: String,
    pub model: String,
    pub mode: String,
    /// What `session/new` or `session/load` answered for the modes, and the config options since (model, thinking level).
    pub modes: Value,
    pub config: Value,
    /// The slash commands the agent last listed.
    pub commands: Value,
    pub seq: u64,
    /// `session.started` went out: the chat has been told about the session.
    started: bool,
    /// When the turn that runs started, in ms.
    turn: Option<u64>,
    open: Option<Open>,
    minted: u64,
    /// Each tool call as the agent has reported it so far, its updates merged in, in the order they came.
    tools: Vec<(String, Value)>,
    pending: Vec<Pending>,
    /// The frames so far, an item's deltas folded into its last `item.updated`: what a chat that follows the session anew
    /// is told (`replay`).
    log: Vec<Value>,
    /// The frames to send.
    pub out: Vec<Value>,
}

impl Mapper {
    pub fn new(session: &str, folder: &str) -> Self {
        Mapper { session: session.to_owned(), folder: folder.to_owned(), ..Default::default() }
    }

    /// An id for something the chat made, like a message you sent.
    pub fn mint(&mut self, what: &str) -> String {
        self.minted += 1;
        format!("{what}-{}", self.minted)
    }

    pub fn working(&self) -> bool {
        self.turn.is_some()
    }

    fn emit(&mut self, event: Event) {
        self.seq += 1;
        let frame = Frame { session: self.session.clone(), seq: self.seq, turn: None, event }.to_json();
        self.keep(&frame);
        self.out.push(frame);
    }

    fn keep(&mut self, frame: &Value) {
        let same = |kept: &Value, id: &Value| kept["type"] == "item.updated" && &kept["item"]["id"] == id;
        match frame["type"].as_str() {
            Some("item.updated") => {
                if let Some(at) = self.log.iter().position(|kept| same(kept, &frame["item"]["id"])) {
                    self.log[at] = frame.clone();
                    return;
                }
            }
            Some("item.delta") => {
                if let Some(kept) = self.log.iter_mut().find(|kept| same(kept, &frame["id"])) {
                    let text = kept["item"]["text"].as_str().unwrap_or_default().to_owned() + frame["chunk"].as_str().unwrap_or_default();
                    kept["item"]["text"] = text.into();
                }
                return;
            }
            _ => {}
        }
        self.log.push(frame.clone());
    }

    /// The session so far for a chat that follows it anew, numbered so that the frames after it follow on: a chat that
    /// already has them drops them as replays.
    pub fn replay(&self) -> Vec<Value> {
        let first = self.seq + 1 - self.log.len() as u64;
        self.log.iter().enumerate().map(|(n, frame)| {
            let mut frame = frame.clone();
            frame["seq"] = (first + n as u64).into();
            frame
        }).collect()
    }

    /// Tells the chat the session exists, once.
    pub fn start(&mut self) {
        if !self.started {
            self.started = true;
            self.emit_started();
        }
    }

    fn emit_started(&mut self) {
        let event = Event::SessionStarted { folder: self.folder.clone(), branch: None, model: self.model.clone(), mode: self.mode.clone(), account: None, parent: None };
        self.emit(event);
    }

    /// Takes the model, modes and config options `session/new` or `session/load` answered.
    pub fn configure(&mut self, result: &Value) {
        if result["modes"].is_object() {
            self.modes = result["modes"].clone();
            self.mode = result["modes"]["currentModeId"].as_str().unwrap_or_default().to_owned();
        }
        if let Some(config) = result.get("configOptions").filter(|config| config.is_array()) {
            self.set_config(config.clone());
        }
        if self.model.is_empty() {
            self.model = result["models"]["currentModelId"].as_str().unwrap_or_default().to_owned();
        }
        if self.started {
            self.emit_started();
        }
    }

    fn set_config(&mut self, config: Value) {
        if let Some(model) = config_value(&config, "model") {
            self.model = model;
        }
        if let Some(mode) = config_value(&config, "mode") {
            self.mode = mode;
        }
        self.config = config;
    }

    /// One `session/update` notification's `update`.
    pub fn update(&mut self, update: &Value) {
        let text = || update["content"]["text"].as_str().filter(|_| update["content"]["type"] == "text");
        match update["sessionUpdate"].as_str().unwrap_or_default() {
            "user_message_chunk" => self.chunk(Kind::User, update["messageId"].as_str(), text().unwrap_or_default()),
            "agent_message_chunk" => self.chunk(Kind::Agent, update["messageId"].as_str(), text().unwrap_or_default()),
            "agent_thought_chunk" => self.chunk(Kind::Thought, update["messageId"].as_str(), text().unwrap_or_default()),
            "tool_call" | "tool_call_update" => self.tool(update),
            "plan" => {
                let entries = update["entries"].as_array().into_iter().flatten().enumerate();
                let tasks = entries.map(|(n, entry)| Task {
                    id: n.to_string(),
                    text: entry["content"].as_str().unwrap_or_default().to_owned(),
                    status: match entry["status"].as_str() {
                        Some("in_progress") => TaskStatus::Running,
                        Some("completed") => TaskStatus::Done,
                        _ => TaskStatus::Pending,
                    },
                    active: None,
                });
                self.emit(Event::Tasks(tasks.collect()));
            }
            "current_mode_update" => {
                self.mode = update["currentModeId"].as_str().unwrap_or_default().to_owned();
                if self.started {
                    self.emit_started();
                }
            }
            "config_option_update" => {
                let (model, mode) = (self.model.clone(), self.mode.clone());
                self.set_config(update["configOptions"].clone());
                if self.started && (model != self.model || mode != self.mode) {
                    self.emit_started();
                }
            }
            "available_commands_update" => self.commands = update["availableCommands"].clone(),
            "session_info_update" => {
                if let Some(title) = update["title"].as_str() {
                    self.emit(Event::SessionTitle { title: title.to_owned(), chosen: false });
                }
            }
            "usage_update" => {
                let context = match (update["used"].as_u64(), update["size"].as_u64()) {
                    (Some(used), Some(window)) => Some(ContextUsage { used, window }),
                    _ => None,
                };
                let cost = update["cost"]["amount"].as_f64().filter(|_| update["cost"]["currency"] == "USD");
                self.emit(Event::Usage(Usage { context, cost, ..Default::default() }));
            }
            _ => {}
        }
    }

    fn chunk(&mut self, kind: Kind, id: Option<&str>, text: &str) {
        let same = self.open.as_ref().is_some_and(|open| open.kind == kind && id.is_none_or(|id| id == open.id));
        if !same {
            self.close();
            let id = id.map_or_else(|| self.mint(match kind {
                Kind::User => "user",
                Kind::Agent => "reply",
                Kind::Thought => "thought",
            }), str::to_owned);
            if kind != Kind::User {
                self.emit(Event::ItemUpdated(item(&id, ItemStatus::Running, body(kind, ""))));
            }
            self.open = Some(Open { kind, id, text: String::new() });
        }
        let Some(open) = self.open.as_mut() else { return };
        let offset = open.text.len() as u64;
        open.text.push_str(text);
        let (id, whole) = (open.id.clone(), open.text.clone());
        self.emit(match kind {
            Kind::User => Event::ItemUpdated(item(&id, ItemStatus::Done, body(kind, &whole))),
            Kind::Agent => Event::ItemDelta { id, field: DeltaField::Text, offset, chunk: text.to_owned() },
            Kind::Thought => Event::ItemDelta { id, field: DeltaField::Thinking, offset, chunk: text.to_owned() },
        });
    }

    /// The message whose chunks came last is whole.
    pub fn close(&mut self) {
        if let Some(open) = self.open.take()
            && open.kind != Kind::User
        {
            self.emit(Event::ItemUpdated(item(&open.id, ItemStatus::Done, body(open.kind, &open.text))));
        }
    }

    fn tool(&mut self, update: &Value) {
        let Some(id) = update["toolCallId"].as_str() else { return };
        self.close();
        let at = match self.tools.iter().position(|(known, _)| known == id) {
            Some(at) => at,
            None => {
                self.tools.push((id.to_owned(), json!({})));
                self.tools.len() - 1
            }
        };
        let call = &mut self.tools[at].1;
        for (key, value) in update.as_object().into_iter().flatten() {
            if key != "sessionUpdate" && !value.is_null() {
                call[key] = value.clone();
            }
        }
        let item = tool_item(id, call, false);
        self.emit(Event::ItemUpdated(item));
    }

    /// The agent asks to go on with a tool call: a permission card for it.
    pub fn permission(&mut self, rpc: &Value, params: &Value) {
        let asked = &params["toolCall"];
        self.tool(asked);
        let id = asked["toolCallId"].as_str();
        let call = id.and_then(|id| self.tools.iter().find(|(known, _)| known == id)).map_or(asked, |(_, call)| call);
        let options: Vec<RequestOption> = params["options"].as_array().into_iter().flatten().filter_map(|option| {
            Some(RequestOption {
                id: option["optionId"].as_str()?.to_owned(),
                label: option["name"].as_str().unwrap_or_default().to_owned(),
                effect: match option["kind"].as_str() {
                    Some("allow_once") => Effect::AllowOnce,
                    Some("allow_always") => Effect::AllowAlways,
                    Some("reject_once" | "reject_always") => Effect::Deny,
                    _ => Effect::Other,
                },
                warning: None,
            })
        }).collect();
        let request = Request {
            id: format!("perm-{}", rpc.as_str().map_or_else(|| rpc.to_string(), str::to_owned)),
            kind: RequestKind::Permission,
            item: id.map(str::to_owned),
            title: asking(call),
            detail: detail(call),
            options: options.clone(),
            questions: Vec::new(),
            feedback: false,
            reason: None,
            caution: false,
            at: Some(host::now() as u64),
            edit: None,
            url: None,
        };
        self.pending.push(Pending { request: request.id.clone(), rpc: rpc.clone(), options: options.into_iter().map(|option| option.id).collect() });
        self.emit(Event::RequestOpened(request));
    }

    /// You answered the card `request` with `option`: the JSON-RPC answer for the agent.
    pub fn answer(&mut self, request: &str, option: &str) -> Result<Value, String> {
        let at = self.pending.iter().position(|pending| pending.request == request).ok_or_else(|| format!("Antigravity no longer waits on {request}"))?;
        if !self.pending[at].options.iter().any(|offered| offered == option) {
            return Err(format!("{option} isn't one of the answers Antigravity offered"));
        }
        let pending = self.pending.remove(at);
        self.emit(Event::RequestClosed { id: pending.request, outcome: Outcome::Answered, option: Some(option.to_owned()) });
        Ok(json!({ "jsonrpc": "2.0", "id": pending.rpc, "result": { "outcome": { "outcome": "selected", "optionId": option } } }))
    }

    /// You stopped the turn: every card it waits on is cancelled, as ACP asks of a client that cancels. The answers for
    /// the agent.
    pub fn cancel(&mut self) -> Vec<Value> {
        let pending = std::mem::take(&mut self.pending);
        pending.into_iter().map(|pending| {
            self.emit(Event::RequestClosed { id: pending.request, outcome: Outcome::Cancelled, option: None });
            json!({ "jsonrpc": "2.0", "id": pending.rpc, "result": { "outcome": { "outcome": "cancelled" } } })
        }).collect()
    }

    /// You sent `text`: a turn starts, if none runs. The message's item id.
    pub fn sent(&mut self, text: &str) -> String {
        self.close();
        self.turn_started();
        let id = self.mint("you");
        self.emit(Event::ItemUpdated(item(&id, ItemStatus::Done, body(Kind::User, text))));
        id
    }

    pub fn turn_started(&mut self) {
        if self.turn.is_none() {
            self.turn = Some(host::now() as u64);
            self.emit(Event::TurnStarted);
        }
    }

    /// The agent answered a `session/prompt`: its `result`, or the `error` it failed with.
    pub fn turn_done(&mut self, answer: Result<&Value, String>) {
        self.close();
        let reason = answer.as_ref().ok().and_then(|result| result["stopReason"].as_str()).unwrap_or_default().to_owned();
        if reason == "cancelled" {
            self.stop_tools();
        }
        let (status, error) = match (&answer, reason.as_str()) {
            (Err(error), _) => (TurnStatus::Failed, Some(error.clone())),
            (_, "cancelled") => (TurnStatus::Interrupted, None),
            (_, "refusal") => (TurnStatus::Failed, Some("Antigravity refused to go on.".to_owned())),
            _ => (TurnStatus::Completed, None),
        };
        let limit = match reason.as_str() {
            "max_tokens" => Some("The reply stopped at the model's token limit."),
            "max_turn_requests" => Some("The turn stopped at its limit of model requests."),
            _ => None,
        };
        if let Some(limit) = limit {
            self.notice(NoticeLevel::Warning, limit);
        }
        let usage = answer.as_ref().ok().map(|result| &result["usage"]).filter(|usage| usage.is_object());
        let count = |key: &str| usage.and_then(|usage| usage[key].as_u64()).unwrap_or(0);
        let spend = usage.map(|_| TurnSpend { input: count("inputTokens"), output: count("outputTokens"), cache_read: count("cachedReadTokens"), cache_write: count("cachedWriteTokens"), cost: None });
        let duration_ms = self.turn.take().map_or(0, |at| (host::now() as u64).saturating_sub(at));
        self.emit(Event::TurnDone { status, error, duration_ms, usage: None, spend });
    }

    /// The agent's calls that still run stop with the turn.
    fn stop_tools(&mut self) {
        let mut stopped = Vec::new();
        for (id, call) in self.tools.iter_mut().filter(|(_, call)| !matches!(call["status"].as_str(), Some("completed" | "failed"))) {
            stopped.push(tool_item(id, call, true));
            // It won't run again: a later stop leaves it be.
            call["status"] = "failed".into();
        }
        for item in stopped {
            self.emit(Event::ItemUpdated(item));
        }
    }

    pub fn notice(&mut self, level: NoticeLevel, text: &str) {
        self.emit(Event::Notice { level, text: text.to_owned(), retry_at: None, id: None, after: None });
    }

    /// `agy acp` ended: a turn that ran fails with `why`.
    pub fn ended(&mut self, why: &str) {
        self.pending.clear();
        if self.turn.is_some() {
            self.stop_tools();
            self.turn_done(Err(why.to_owned()));
        } else {
            self.close();
            self.notice(NoticeLevel::Error, why);
        }
    }
}

/// The current value of the config option `id` (or of that category).
fn config_value(config: &Value, id: &str) -> Option<String> {
    let option = config.as_array()?.iter().find(|option| option["id"] == id || option["category"] == id)?;
    option["currentValue"].as_str().map(str::to_owned)
}

fn item(id: &str, status: ItemStatus, body: ItemBody) -> Item {
    Item { id: id.to_owned(), status, parent: None, at: host::now() as u64, body, pictures: Vec::new(), after: None }
}

fn body(kind: Kind, text: &str) -> ItemBody {
    match kind {
        Kind::User => ItemBody::UserMessage { text: text.to_owned(), files: Vec::new(), delivery: Delivery::Queue, from_elsewhere: false, from: None },
        Kind::Agent => ItemBody::AssistantMessage { text: text.to_owned(), phase: None },
        Kind::Thought => ItemBody::Reasoning { text: Some(text.to_owned()), summary: None, tokens: None, duration_ms: None },
    }
}

/// A tool call as the chat draws it; one that hadn't finished is `stopped` when its turn was.
fn tool_item(id: &str, call: &Value, stopped: bool) -> Item {
    let kind = call["kind"].as_str().unwrap_or("other");
    let action = match kind {
        "read" => ToolAction::Read,
        "edit" | "delete" | "move" => ToolAction::Edit,
        "search" => ToolAction::Search,
        "execute" => ToolAction::Run,
        "fetch" => ToolAction::Fetch,
        _ => ToolAction::Other,
    };
    let status = match call["status"].as_str() {
        Some("completed") => ItemStatus::Done,
        Some("failed") => ItemStatus::Failed,
        _ if stopped => ItemStatus::Stopped,
        Some("in_progress") => ItemStatus::Running,
        _ => ItemStatus::Pending,
    };
    let name = call["name"].as_str().unwrap_or(kind).to_owned();
    let input = match &call["rawInput"] {
        Value::Null => Value::Object(Map::new()),
        input => input.clone(),
    };
    // The chat reads a call with no output as one still running, so one that ended with nothing to show says so.
    let output = output(call).or_else(|| matches!(status, ItemStatus::Done | ItemStatus::Failed | ItemStatus::Stopped).then(String::new));
    let body = ItemBody::Tool { title: call["title"].as_str().unwrap_or(&name).to_owned(), name, action, input, output, exit_code: None, summary: None, by_person: false };
    item(id, status, body)
}

/// What the call gave back: its text content and the diffs it made, else its raw output when that is text.
fn output(call: &Value) -> Option<String> {
    let mut parts = Vec::new();
    for block in call["content"].as_array().into_iter().flatten() {
        match block["type"].as_str() {
            Some("content") => parts.extend(block["content"]["text"].as_str().filter(|text| !text.is_empty()).map(str::to_owned)),
            Some("diff") => {
                let path = block["path"].as_str().unwrap_or_default();
                let mut diff = format!("--- {path}\n+++ {path}\n");
                // debt: every old line out and every new one in, not a real diff; fine for the edits a card shows.
                for line in block["oldText"].as_str().unwrap_or_default().lines() {
                    diff += &format!("-{line}\n");
                }
                for line in block["newText"].as_str().unwrap_or_default().lines() {
                    diff += &format!("+{line}\n");
                }
                parts.push(diff.trim_end().to_owned());
            }
            _ => {}
        }
    }
    if parts.is_empty() {
        parts.extend(call["rawOutput"].as_str().filter(|text| !text.is_empty()).map(str::to_owned));
    }
    (!parts.is_empty()).then(|| parts.join("\n"))
}

/// The card's heading for the call.
fn asking(call: &Value) -> String {
    let what = match call["kind"].as_str() {
        Some("execute") => "run a command",
        Some("edit") => "edit a file",
        Some("delete") => "delete a file",
        Some("move") => "move a file",
        Some("read") => "read a file",
        Some("search") => "search",
        Some("fetch") => "fetch from the web",
        Some("switch_mode") => "change its mode",
        _ => return format!("Antigravity wants to use {}", call["name"].as_str().or(call["title"].as_str()).unwrap_or("a tool")),
    };
    format!("Antigravity wants to {what}")
}

/// What the card shows of the call: the command, or the file.
fn detail(call: &Value) -> Option<String> {
    let path = call["locations"][0]["path"].as_str();
    match call["kind"].as_str() {
        Some("edit" | "delete" | "move" | "read") if path.is_some() => path.map(str::to_owned),
        _ => call["title"].as_str().map(str::to_owned),
    }
}

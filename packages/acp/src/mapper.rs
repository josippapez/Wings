//! What an agent says in the Agent Client Protocol (https://agentclientprotocol.com/protocol/prompt-turn), turned into
//! `wings.session.v1` frames for the chat. One `Mapper` per session: it takes the agent's `session/update` notifications,
//! its requests (permission, and the questions, plans and forms some agents ask) and the answers to the client's
//! `session/prompt`, and what the person did in the chat (a message sent, a card answered, Stop), and queues the frames each
//! makes in `out`.
//!
//! Antigravity sends message chunks without a `messageId` (agy 1.5.27, antigravity's fixtures/live.jsonl), so a message is
//! the chunks of one kind in a row: a chunk of another kind, a tool call or the end of the turn ends it. A chunk that
//! names its message (OpenCode) continues that message.

use serde_json::{Map, Value, json};
use wings_plugin::{
    host,
    session_provider::{
        ContextUsage, DeltaField, Delivery, Effect, Event, FieldInput, Frame, Item, ItemBody, ItemStatus, NoticeLevel, Outcome, Question,
        QuestionOption, Request, RequestKind, RequestOption, SessionState, Task, TaskStatus, ToolAction, TurnSpend, TurnStatus, Usage,
    },
};

/// OpenCode's marks on the updates of a subagent's session, of a retry and of a compaction.
const CHILD: &str = "opencode/child-session";
const RETRY: &str = "opencode/retry";
const COMPACTION: &str = "opencode/compaction";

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

/// What a form's field takes, to turn the text the chat sends back into what the agent asked for.
struct Field {
    id: String,
    input: Option<FieldInput>,
    multiple: bool,
}

/// What the agent waits on the person for.
enum Ask {
    /// A permission request: the option ids it offered.
    Permission(Vec<String>),
    /// `cursor/ask_question`: the ids of its questions.
    Question(Vec<String>),
    /// `cursor/create_plan`.
    Plan,
    /// `elicitation/create`.
    Form(Vec<Field>),
}

/// A request the agent waits on: the request id the chat answers and the JSON-RPC id the agent asked under.
struct Pending {
    request: String,
    rpc: Value,
    ask: Ask,
}

/// A subagent's session, drawn as one item with its calls inside.
struct Child {
    item: String,
    done: bool,
}

#[derive(Default)]
pub struct Mapper {
    /// What the agent is called, for what the person reads.
    pub name: String,
    /// The ACP session id, which is the session's id in every frame.
    pub session: String,
    pub folder: String,
    pub model: String,
    pub mode: String,
    /// The session a fork comes from.
    pub parent: Option<String>,
    /// What `session/new` or `session/load` answered for the modes and the models, and the config options since.
    pub modes: Value,
    pub models: Value,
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
    children: Vec<(String, Child)>,
    /// Cursor's todo list, which its `merge` updates add to.
    todos: Vec<Value>,
    /// The frames so far, an item's deltas folded into its last `item.updated`: what a chat that follows the session anew
    /// is told (`replay`).
    log: Vec<Value>,
    /// The frames to send.
    pub out: Vec<Value>,
}

impl Mapper {
    pub fn new(name: &str, session: &str, folder: &str) -> Self {
        Mapper { name: name.to_owned(), session: session.to_owned(), folder: folder.to_owned(), ..Default::default() }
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
        let event = Event::SessionStarted { folder: self.folder.clone(), branch: None, model: self.model.clone(), mode: self.mode.clone(), account: None, parent: self.parent.clone() };
        self.emit(event);
    }

    /// Takes the model, modes and config options `session/new`, `session/load` or `session/fork` answered.
    pub fn configure(&mut self, result: &Value) {
        if result["modes"].is_object() {
            self.modes = result["modes"].clone();
            self.mode = result["modes"]["currentModeId"].as_str().unwrap_or_default().to_owned();
        }
        if result["models"].is_object() {
            self.models = result["models"].clone();
        }
        if let Some(config) = result.get("configOptions").filter(|config| config.is_array()) {
            self.set_config(config.clone());
        }
        if self.model.is_empty() {
            self.model = self.models["currentModelId"].as_str().unwrap_or_default().to_owned();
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

    /// The config option of `category` (`model`, `mode`, `thought_level`), whose own id is what `session/set_config_option`
    /// takes.
    pub fn option(&self, category: &str) -> Option<&Value> {
        config_option(&self.config, category)
    }

    /// The config options changed, as a `session/set_config_option` answer or a `config_option_update` says.
    pub fn reconfigure(&mut self, config: &Value) {
        let (model, mode) = (self.model.clone(), self.mode.clone());
        self.set_config(config.clone());
        if self.started && (model != self.model || mode != self.mode) {
            self.emit_started();
        }
    }

    /// One `session/update` notification's `update`.
    pub fn update(&mut self, update: &Value) {
        if let Some(child) = update["_meta"][CHILD].as_object() {
            return self.child(child, update);
        }
        let text = || update["content"]["text"].as_str().filter(|_| update["content"]["type"] == "text");
        match update["sessionUpdate"].as_str().unwrap_or_default() {
            "user_message_chunk" => self.chunk(Kind::User, update["messageId"].as_str(), text().unwrap_or_default()),
            "agent_message_chunk" => self.chunk(Kind::Agent, update["messageId"].as_str(), text().unwrap_or_default()),
            "agent_thought_chunk" => self.chunk(Kind::Thought, update["messageId"].as_str(), text().unwrap_or_default()),
            "tool_call" | "tool_call_update" => self.tool(update, None),
            "plan" => self.tasks(update["entries"].as_array().into_iter().flatten().map(|entry| (entry["content"].as_str(), entry["status"].as_str())), |n, _| n.to_string()),
            "current_mode_update" => {
                self.mode = update["currentModeId"].as_str().unwrap_or_default().to_owned();
                if self.started {
                    self.emit_started();
                }
            }
            "config_option_update" => self.reconfigure(&update["configOptions"]),
            "available_commands_update" => self.commands = update["availableCommands"].clone(),
            "session_info_update" => {
                if let Some(title) = update["title"].as_str() {
                    self.emit(Event::SessionTitle { title: title.to_owned(), chosen: false });
                }
                if let Some(retry) = update["_meta"].get(RETRY) {
                    self.retry(retry);
                }
                if let Some(compaction) = update["_meta"].get(COMPACTION) {
                    self.compaction(&compaction["messageId"], compaction["status"].as_str(), compaction["reason"].as_str(), None, compaction["error"].as_str());
                }
            }
            "compaction_update" => {
                let summary: Vec<&str> = update["summary"].as_array().into_iter().flatten().filter_map(|block| block["text"].as_str()).collect();
                let summary = (!summary.is_empty()).then(|| summary.join(""));
                self.compaction(&update["compactionId"], update["status"].as_str(), None, summary, update["error"].as_str());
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

    /// A list of `(text, status)` as the checklist.
    fn tasks<'a>(&mut self, entries: impl Iterator<Item = (Option<&'a str>, Option<&'a str>)>, id: impl Fn(usize, Option<&'a str>) -> String) {
        let tasks = entries.enumerate().map(|(n, (text, status))| Task {
            id: id(n, text),
            text: text.unwrap_or_default().to_owned(),
            status: match status {
                Some("in_progress") => TaskStatus::Running,
                Some("completed") => TaskStatus::Done,
                Some("cancelled") => TaskStatus::Cancelled,
                _ => TaskStatus::Pending,
            },
            active: None,
        });
        self.emit(Event::Tasks(tasks.collect()));
    }

    /// OpenCode's retry mark: the next try's time and the error, or null once it went on.
    fn retry(&mut self, retry: &Value) {
        if !self.working() {
            return;
        }
        if retry.is_null() {
            return self.emit(Event::SessionStatus { state: SessionState::Working, detail: None, retry_at: None });
        }
        let error = retry["error"]["message"].as_str().or(retry["error"].as_str());
        let attempt = retry["attempt"].as_u64().map_or_else(String::new, |attempt| format!(", attempt {attempt}"));
        let detail = format!("Retrying{attempt}{}", error.map_or_else(String::new, |error| format!(": {error}")));
        let retry_at = retry["nextRetryAt"].as_str().and_then(iso_ms);
        self.emit(Event::SessionStatus { state: SessionState::Retrying, detail: Some(detail), retry_at });
    }

    /// OpenCode compacts the conversation: working while it does, a `compaction` item once it has.
    fn compaction(&mut self, id: &Value, status: Option<&str>, reason: Option<&str>, summary: Option<String>, error: Option<&str>) {
        match status {
            Some("started" | "in_progress") => self.emit(Event::SessionStatus { state: SessionState::Working, detail: Some("Compacting the conversation".into()), retry_at: None }),
            Some("completed") => {
                let id = format!("compaction-{}", id.as_str().unwrap_or("0"));
                let trigger = reason.filter(|reason| matches!(*reason, "auto" | "manual")).map(str::to_owned);
                self.close();
                self.emit(Event::ItemUpdated(item(&id, ItemStatus::Done, ItemBody::Compaction { summary, trigger, tokens_before: None, tokens_after: None })));
                self.emit(Event::SessionStatus { state: SessionState::Working, detail: None, retry_at: None });
            }
            Some("failed") => {
                self.emit(Event::SessionStatus { state: SessionState::Working, detail: None, retry_at: None });
                self.notice(NoticeLevel::Warning, error.unwrap_or("Compaction failed"));
            }
            Some(_) => self.emit(Event::SessionStatus { state: SessionState::Working, detail: None, retry_at: None }),
            None => {}
        }
    }

    /// An update of a subagent's session (OpenCode's `opencode/child-session`): its calls go inside one `subagent` item, and
    /// its words stay out of the conversation, which is the parent's.
    fn child(&mut self, child: &Map<String, Value>, update: &Value) {
        let id = child.get("id").and_then(Value::as_str).unwrap_or_default();
        let item_id = format!("subagent-{id}");
        if !self.children.iter().any(|(known, _)| known == id) {
            self.close();
            let name = child.get("title").and_then(Value::as_str).unwrap_or("Subagent").to_owned();
            self.children.push((id.to_owned(), Child { item: item_id.clone(), done: false }));
            self.emit(Event::ItemUpdated(item(&item_id, ItemStatus::Running, ItemBody::Subagent { name, session: id.to_owned(), summary: None, note: None })));
        }
        if matches!(update["sessionUpdate"].as_str(), Some("tool_call" | "tool_call_update")) {
            self.tool(update, Some(&item_id));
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

    fn tool(&mut self, update: &Value, parent: Option<&str>) {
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
            if key != "sessionUpdate" && key != "_meta" && !value.is_null() {
                call[key] = value.clone();
            }
        }
        if let Some(parent) = parent {
            call["_parent"] = parent.into();
        }
        let item = tool_item(id, call, false);
        self.emit(Event::ItemUpdated(item));
    }

    /// A request of the agent's, by its method. `None`: not one this knows. `Some(None)`: taken in, and the answer comes
    /// when the person gives it. `Some(Some(result))`: taken in, and this answers it now.
    pub fn call(&mut self, method: &str, rpc: &Value, params: &Value) -> Option<Option<Value>> {
        match method {
            "session/update" => self.update(&params["update"]),
            "session/request_permission" => self.permission(rpc, params),
            "cursor/ask_question" => self.ask_question(rpc, params),
            "cursor/create_plan" => self.create_plan(rpc, params),
            "elicitation/create" => return Some(self.elicit(rpc, params)),
            "cursor/update_todos" => {
                let sent = params["todos"].as_array().cloned().unwrap_or_default();
                if params["merge"] == true {
                    for todo in &sent {
                        match self.todos.iter_mut().find(|kept| kept["id"] == todo["id"]) {
                            Some(kept) => *kept = todo.clone(),
                            None => self.todos.push(todo.clone()),
                        }
                    }
                } else {
                    self.todos = sent;
                }
                let todos = std::mem::take(&mut self.todos);
                self.tasks(todos.iter().map(|todo| (todo["content"].as_str(), todo["status"].as_str())), |n, _| n.to_string());
                let accepted = json!({ "outcome": { "outcome": "accepted", "todos": todos } });
                self.todos = todos;
                return Some(Some(accepted));
            }
            "cursor/task" => {
                self.close();
                let id = format!("task-{}", params["toolCallId"].as_str().unwrap_or("0"));
                let name = params["description"].as_str().unwrap_or("Subagent").to_owned();
                let session = params["agentId"].as_str().unwrap_or_default().to_owned();
                self.emit(Event::ItemUpdated(item(&id, ItemStatus::Done, ItemBody::Subagent { name, session, summary: params["prompt"].as_str().map(str::to_owned), note: None })));
                return Some(Some(json!({ "outcome": { "outcome": "completed" } })));
            }
            "cursor/generate_image" | "elicitation/complete" | "$/cancel_request" => {}
            _ => return None,
        }
        Some(None)
    }

    /// The agent asks to go on with a tool call: a permission card for it.
    fn permission(&mut self, rpc: &Value, params: &Value) {
        let asked = &params["toolCall"];
        self.tool(asked, None);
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
        let (title, detail) = (asking(&self.name, call), detail(call));
        let ids = options.iter().map(|option| option.id.clone()).collect();
        self.open_request(rpc, "perm", Ask::Permission(ids), RequestKind::Permission, title, detail, options, Vec::new(), id.map(str::to_owned));
    }

    /// Cursor's `cursor/ask_question`: the questions with their choices, answered with the ids of the ones picked.
    fn ask_question(&mut self, rpc: &Value, params: &Value) {
        let questions: Vec<Question> = params["questions"].as_array().into_iter().flatten().map(|question| Question {
            id: question["id"].as_str().unwrap_or_default().to_owned(),
            header: None,
            text: question["prompt"].as_str().unwrap_or_default().to_owned(),
            options: question["options"].as_array().into_iter().flatten().map(|choice| QuestionOption {
                label: choice["label"].as_str().unwrap_or_default().to_owned(),
                description: None,
                preview: None,
                value: choice["id"].as_str().map(str::to_owned),
            }).collect(),
            multiple: question["allowMultiple"] == true,
            description: None,
            required: false,
            input: None,
        }).collect();
        let ids = questions.iter().map(|question| question.id.clone()).collect();
        let title = params["title"].as_str().map_or_else(|| format!("{} has a question", self.name), str::to_owned);
        let options = vec![option("skip", "Skip", Effect::Deny), option("submit", "Submit", Effect::AllowOnce)];
        self.open_request(rpc, "ask", Ask::Question(ids), RequestKind::Question, title, None, options, questions, None);
    }

    /// Cursor's `cursor/create_plan`: the plan to approve, and its todos as the checklist.
    fn create_plan(&mut self, rpc: &Value, params: &Value) {
        let todos = params["todos"].as_array().into_iter().flatten();
        self.tasks(todos.map(|todo| (todo["content"].as_str(), todo["status"].as_str())), |n, _| n.to_string());
        let title = params["name"].as_str().map_or_else(|| format!("{}'s plan", self.name), |name| format!("{}: {name}", self.name));
        let options = vec![option("keep", "Keep planning", Effect::Deny), option("approve", "Approve the plan", Effect::AllowOnce)];
        let plan = params["plan"].as_str().map(str::to_owned);
        self.open_request(rpc, "plan", Ask::Plan, RequestKind::Plan, title, plan, options, Vec::new(), None);
    }

    /// `elicitation/create` in form mode: the fields of its schema as questions. A mode this didn't advertise (URL) is
    /// answered with a cancel.
    fn elicit(&mut self, rpc: &Value, params: &Value) -> Option<Value> {
        let schema = &params["requestedSchema"];
        if params["mode"] != "form" || !schema["properties"].is_object() {
            return Some(json!({ "action": "cancel" }));
        }
        let required: Vec<&str> = schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let (mut questions, mut fields) = (Vec::new(), Vec::new());
        for (key, field) in schema["properties"].as_object().into_iter().flatten() {
            let multiple = field["type"] == "array";
            let choices = if multiple { &field["items"] } else { field };
            let mut options: Vec<QuestionOption> = choices["oneOf"].as_array().into_iter().flatten().filter_map(|choice| {
                Some(QuestionOption { label: choice["title"].as_str().or(choice["const"].as_str())?.to_owned(), description: None, preview: None, value: choice["const"].as_str().map(str::to_owned) })
            }).collect();
            if options.is_empty() {
                let names = choices["enumNames"].as_array();
                options = choices["enum"].as_array().into_iter().flatten().enumerate().filter_map(|(n, value)| {
                    let value = value.as_str()?;
                    let label = names.and_then(|names| names.get(n)).and_then(Value::as_str).unwrap_or(value);
                    Some(QuestionOption { label: label.to_owned(), description: None, preview: None, value: Some(value.to_owned()) })
                }).collect();
            }
            let input = if !options.is_empty() {
                None
            } else {
                Some(match choices["type"].as_str() {
                    Some("number") => FieldInput::Number,
                    Some("integer") => FieldInput::Integer,
                    Some("boolean") => FieldInput::Boolean,
                    _ => FieldInput::Text,
                })
            };
            fields.push(Field { id: key.clone(), input, multiple });
            questions.push(Question {
                id: key.clone(),
                header: None,
                text: field["title"].as_str().unwrap_or(key).to_owned(),
                options,
                multiple,
                description: field["description"].as_str().map(str::to_owned),
                required: required.contains(&key.as_str()),
                input,
            });
        }
        let title = format!("Request from {}", self.name);
        let options = vec![option("cancel", "Cancel", Effect::Other), option("decline", "Decline", Effect::Deny), option("accept", "Submit", Effect::AllowOnce)];
        let detail = params["message"].as_str().map(str::to_owned);
        self.open_request(rpc, "form", Ask::Form(fields), RequestKind::Form, title, detail, options, questions, None);
        None
    }

    #[allow(clippy::too_many_arguments)]
    fn open_request(&mut self, rpc: &Value, prefix: &str, ask: Ask, kind: RequestKind, title: String, detail: Option<String>, options: Vec<RequestOption>, questions: Vec<Question>, item: Option<String>) {
        let request = Request {
            id: format!("{prefix}-{}", rpc.as_str().map_or_else(|| rpc.to_string(), str::to_owned)),
            kind,
            item,
            title,
            detail,
            options,
            questions,
            feedback: kind == RequestKind::Plan,
            reason: None,
            caution: false,
            at: Some(host::now() as u64),
            edit: None,
            url: None,
        };
        self.pending.push(Pending { request: request.id.clone(), rpc: rpc.clone(), ask });
        self.emit(Event::RequestOpened(request));
    }

    /// You answered the card `request` with `option`, a reason typed with it and the questions' answers: the JSON-RPC
    /// answer for the agent.
    pub fn answer(&mut self, request: &str, option: &str, feedback: Option<&str>, values: Option<&Value>) -> Result<Value, String> {
        let name = self.name.clone();
        let at = self.pending.iter().position(|pending| pending.request == request).ok_or_else(|| format!("{name} no longer waits on {request}"))?;
        let result = match &self.pending[at].ask {
            Ask::Permission(offered) => {
                if !offered.iter().any(|offered| offered == option) {
                    return Err(format!("{option} isn't one of the answers {name} offered"));
                }
                json!({ "outcome": { "outcome": "selected", "optionId": option } })
            }
            Ask::Question(ids) => match option {
                "submit" => {
                    let said = |id: &str| match &values.map_or(&Value::Null, |values| &values[id]) {
                        Value::Array(picked) => picked.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
                        Value::String(picked) => vec![picked.clone()],
                        _ => Vec::new(),
                    };
                    let answers: Vec<Value> = ids.iter().map(|id| json!({ "questionId": id, "selectedOptionIds": said(id) })).collect();
                    json!({ "outcome": { "outcome": "answered", "answers": answers } })
                }
                "skip" => json!({ "outcome": { "outcome": "skipped" } }),
                _ => return Err(format!("{option} isn't one of the answers {name} offered")),
            },
            Ask::Plan => match option {
                "approve" => json!({ "outcome": { "outcome": "accepted" } }),
                "keep" => json!({ "outcome": { "outcome": "rejected", "reason": feedback } }),
                _ => return Err(format!("{option} isn't one of the answers {name} offered")),
            },
            Ask::Form(fields) => match option {
                "accept" => {
                    let content: Map<String, Value> = fields.iter().filter_map(|field| Some((field.id.clone(), field.typed(values?.get(&field.id)?)?))).collect();
                    json!({ "action": "accept", "content": content })
                }
                "decline" | "cancel" => json!({ "action": option }),
                _ => return Err(format!("{option} isn't one of the answers {name} offered")),
            },
        };
        let pending = self.pending.remove(at);
        self.emit(Event::RequestClosed { id: pending.request, outcome: Outcome::Answered, option: Some(option.to_owned()) });
        Ok(json!({ "jsonrpc": "2.0", "id": pending.rpc, "result": result }))
    }

    /// You stopped the turn: every card it waits on is cancelled, as ACP asks of a client that cancels. The answers for
    /// the agent.
    pub fn cancel(&mut self) -> Vec<Value> {
        let pending = std::mem::take(&mut self.pending);
        pending.into_iter().map(|pending| {
            self.emit(Event::RequestClosed { id: pending.request, outcome: Outcome::Cancelled, option: None });
            let result = match pending.ask {
                Ask::Form(_) => json!({ "action": "cancel" }),
                _ => json!({ "outcome": { "outcome": "cancelled" } }),
            };
            json!({ "jsonrpc": "2.0", "id": pending.rpc, "result": result })
        }).collect()
    }

    /// You sent `text`: a turn starts, if none runs. The message's item id.
    /// Your message, with the ids of the pictures sent with it.
    pub fn sent(&mut self, text: &str, pictures: &[String]) -> String {
        self.close();
        self.turn_started();
        let id = self.mint("you");
        let mut sent = item(&id, ItemStatus::Done, body(Kind::User, text));
        sent.pictures = pictures.to_vec();
        self.emit(Event::ItemUpdated(sent));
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
        self.end_children();
        let (status, error) = match (&answer, reason.as_str()) {
            (Err(error), _) => (TurnStatus::Failed, Some(error.clone())),
            (_, "cancelled") => (TurnStatus::Interrupted, None),
            (_, "refusal") => (TurnStatus::Failed, Some(format!("{} refused to go on.", self.name))),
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
        // Antigravity, OpenCode and Cursor say it in `usage`, Grok in `_meta.usage`.
        let usage = answer.as_ref().ok().map(|result| &result["usage"]).filter(|usage| usage.is_object())
            .or_else(|| answer.as_ref().ok().map(|result| &result["_meta"]["usage"]).filter(|usage| usage.is_object()));
        let count = |keys: [&str; 2]| usage.and_then(|usage| keys.iter().find_map(|key| usage[key].as_u64())).unwrap_or(0);
        let spend = usage.map(|_| TurnSpend {
            input: count(["inputTokens", "input_tokens"]),
            output: count(["outputTokens", "output_tokens"]),
            cache_read: count(["cachedReadTokens", "cached_read_tokens"]),
            cache_write: count(["cachedWriteTokens", "cached_write_tokens"]),
            cost: None,
        });
        let duration_ms = self.turn.take().map_or(0, |at| (host::now() as u64).saturating_sub(at));
        self.emit(Event::TurnDone { status, error, duration_ms, usage: None, spend });
    }

    /// The subagents the turn ran are done with it.
    fn end_children(&mut self) {
        let ended: Vec<String> = self.children.iter_mut().filter(|(_, child)| !child.done).map(|(_, child)| {
            child.done = true;
            child.item.clone()
        }).collect();
        for id in ended {
            let kept = self.log.iter().find(|frame| frame["type"] == "item.updated" && frame["item"]["id"] == id.as_str()).and_then(|frame| Item::from_json(&frame["item"]));
            if let Some(mut subagent) = kept {
                subagent.status = ItemStatus::Done;
                self.emit(Event::ItemUpdated(subagent));
            }
        }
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

    /// The program ended: a turn that ran fails with `why`.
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

impl Field {
    /// The text the chat sent for the field (or its list of choices) as the schema's type: a number as a number.
    fn typed(&self, said: &Value) -> Option<Value> {
        let one = |said: &Value| -> Option<Value> {
            let text = said.as_str().map_or_else(|| said.to_string(), str::to_owned);
            match self.input {
                Some(FieldInput::Number) => text.trim().parse::<f64>().ok().map(|number| json!(number)),
                Some(FieldInput::Integer) => text.trim().parse::<i64>().ok().map(|number| json!(number)),
                Some(FieldInput::Boolean) => Some(json!(matches!(text.trim(), "true" | "yes" | "on" | "1"))),
                _ => Some(json!(text)),
            }
        };
        match (self.multiple, said) {
            (true, Value::Array(picked)) => Some(Value::Array(picked.iter().filter_map(one).collect())),
            (true, said) => one(said).map(|one| json!([one])),
            (false, said) => one(said),
        }
    }
}

fn option(id: &str, label: &str, effect: Effect) -> RequestOption {
    RequestOption { id: id.to_owned(), label: label.to_owned(), effect, warning: None }
}

/// The option of `category` among config options (also found by its id, as Antigravity's `thought_level`).
fn config_option<'a>(config: &'a Value, category: &str) -> Option<&'a Value> {
    let options = config.as_array()?;
    options.iter().find(|option| option["category"] == category).or_else(|| options.iter().find(|option| option["id"] == category))
}

/// The current value of the config option of `category`.
fn config_value(config: &Value, category: &str) -> Option<String> {
    config_option(config, category)?["currentValue"].as_str().map(str::to_owned)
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
    Item { parent: call["_parent"].as_str().map(str::to_owned), ..item(id, status, body) }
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
fn asking(agent: &str, call: &Value) -> String {
    let what = match call["kind"].as_str() {
        Some("execute") => "run a command",
        Some("edit") => "edit a file",
        Some("delete") => "delete a file",
        Some("move") => "move a file",
        Some("read") => "read a file",
        Some("search") => "search",
        Some("fetch") => "fetch from the web",
        Some("switch_mode") => "change its mode",
        _ => return format!("{agent} wants to use {}", call["name"].as_str().or(call["title"].as_str()).unwrap_or("a tool")),
    };
    format!("{agent} wants to {what}")
}

/// What the card shows of the call: the command, or the file.
fn detail(call: &Value) -> Option<String> {
    let path = call["locations"][0]["path"].as_str();
    match call["kind"].as_str() {
        Some("edit" | "delete" | "move" | "read") if path.is_some() => path.map(str::to_owned),
        _ => call["title"].as_str().map(str::to_owned),
    }
}

/// `2026-01-02T03:04:05.678Z` as ms since 1970.
pub(crate) fn iso_ms(text: &str) -> Option<u64> {
    let number = |from: usize, len: usize| text.get(from..from + len)?.parse::<i64>().ok();
    let (year, month, day) = (number(0, 4)?, number(5, 2)?, number(8, 2)?);
    let (hour, minute, second) = (number(11, 2)?, number(14, 2)?, number(17, 2)?);
    let millis = text.get(20..).map_or(0, |fraction| {
        let digits: String = fraction.chars().take_while(char::is_ascii_digit).take(3).collect();
        format!("{digits:0<3}").parse::<i64>().unwrap_or(0)
    });
    // Days since 1970 from the civil date (Howard Hinnant's days_from_civil).
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = era * 146_097 + day_of_era - 719_468;
    u64::try_from(((days * 24 + hour) * 60 + minute) * 60_000 + second * 1000 + millis).ok()
}

#[cfg(test)]
#[path = "mapper_tests.rs"]
mod tests;

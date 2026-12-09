//! `wings.session.v1`, the contract between a session provider plugin (Claude Code, OpenCode, Codex, a third party's)
//! and the Session chat that draws it. The provider streams `Frame`s and answers the calls below; both sides build and
//! read the same JSON with these types, so neither guesses a name. The spec is `docs/session-providers.md`.
//!
//! Every type has `to_json` and a `from_json` that gives `None` for what it can't read: a missing required field, or a
//! frame `type` or item `kind` it doesn't know. The chat skips those, so a newer provider works with an older chat. Fields
//! it doesn't know are ignored, and absent optional fields leave `None`, an empty list or `false`.

use serde_json::{Value, json};

/// Defines an enum whose variants are written as fixed strings on the wire.
macro_rules! wire_enum {
    ($(#[$meta:meta])* $name:ident { $($(#[$vmeta:meta])* $variant:ident = $wire:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub enum $name {
            $($(#[$vmeta])* $variant),+
        }

        impl $name {
            /// The name this has on the wire.
            pub fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $wire),+
                }
            }

            /// The value a wire name stands for, or `None` for one this version doesn't know.
            pub fn parse(name: &str) -> Option<Self> {
                match name {
                    $($wire => Some(Self::$variant),)+
                    _ => None,
                }
            }
        }
    };
}

wire_enum! {
    /// What the status dot shows.
    SessionState {
        Idle = "idle",
        Working = "working",
        WaitingApproval = "waiting_approval",
        WaitingInput = "waiting_input",
        Retrying = "retrying",
        Error = "error",
    }
}

wire_enum! {
    /// How a turn ended.
    TurnStatus { Completed = "completed", Interrupted = "interrupted", Failed = "failed" }
}

wire_enum! {
    /// Where an item is in its life; the chat draws a spinner for `Pending` and `Running`.
    ItemStatus { Pending = "pending", Running = "running", Done = "done", Failed = "failed", Stopped = "stopped" }
}

wire_enum! {
    /// What a request asks for, which decides the card the chat draws.
    RequestKind { Permission = "permission", Question = "question", Plan = "plan", Form = "form" }
}

wire_enum! {
    /// How a request ended without the person picking an option in this chat, or after they did.
    Outcome { Answered = "answered", Cancelled = "cancelled", Expired = "expired" }
}

wire_enum! {
    /// What choosing an option does. The chat keys its buttons (and which one is the default) on this, not on the label.
    Effect {
        AllowOnce = "allow_once",
        AllowSession = "allow_session",
        AllowAlways = "allow_always",
        Deny = "deny",
        DenyAndStop = "deny_and_stop",
        Other = "other",
    }
}

wire_enum! {
    /// A checklist entry's state.
    TaskStatus { Pending = "pending", Running = "running", Done = "done", Cancelled = "cancelled" }
}

wire_enum! {
    /// How loud a notice is.
    NoticeLevel { Info = "info", Warning = "warning", Error = "error" }
}

wire_enum! {
    /// Whether a message waits for the turn to end or steers the turn that runs.
    Delivery { Queue = "queue", Steer = "steer" }
}

wire_enum! {
    /// Whether an assistant message is a note on the way or the answer.
    Phase { Commentary = "commentary", Answer = "answer" }
}

wire_enum! {
    /// What a tool does, so the chat picks its icon and card without knowing the tool's name.
    ToolAction {
        Read = "read",
        Edit = "edit",
        Run = "run",
        Search = "search",
        Fetch = "fetch",
        Web = "web",
        Mcp = "mcp",
        Other = "other",
    }
}

wire_enum! {
    /// What happened to a file.
    ChangeKind { Add = "add", Edit = "edit", Delete = "delete", Rename = "rename" }
}

wire_enum! {
    /// Which text of an item an `item.delta` extends.
    DeltaField { Text = "text", Output = "output", Thinking = "thinking" }
}

wire_enum! {
    /// How far a provider's turn ids can be trusted; the chat works from items when they are `Weak` or `None`.
    TurnIds { Strong = "strong", Weak = "weak", None = "none" }
}

wire_enum! {
    /// The calls the chat makes on a provider.
    Call {
        Describe = "describe",
        Accounts = "accounts",
        SignIn = "sign_in",
        ListSessions = "list_sessions",
        ReadTranscript = "read_transcript",
        Snapshot = "snapshot",
        Start = "start",
        Resume = "resume",
        Fork = "fork",
        Send = "send",
        Interrupt = "interrupt",
        Answer = "answer",
        Models = "models",
        Modes = "modes",
        Set = "set",
        Commands = "commands",
        Usage = "usage",
        Diff = "diff",
    }
}

fn text(value: &Value, key: &str) -> Option<String> {
    value.get(key)?.as_str().map(str::to_owned)
}

fn number(value: &Value, key: &str) -> Option<u64> {
    value.get(key)?.as_u64()
}

fn flag(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn wire<T>(value: &Value, key: &str, parse: fn(&str) -> Option<T>) -> Option<T> {
    parse(value.get(key)?.as_str()?)
}

/// The entries of the array at `key` that `read` understands; an entry it doesn't is skipped.
fn list<T>(value: &Value, key: &str, read: fn(&Value) -> Option<T>) -> Vec<T> {
    value.get(key).and_then(Value::as_array).map(|entries| entries.iter().filter_map(read).collect()).unwrap_or_default()
}

fn texts(value: &Value, key: &str) -> Vec<String> {
    list(value, key, |entry| entry.as_str().map(str::to_owned))
}

/// Sets `key` when there is a value.
fn put(out: &mut Value, key: &str, value: Option<impl Into<Value>>) {
    if let Some(value) = value {
        out[key] = value.into();
    }
}

/// Sets `key` to the encoded entries, unless there are none and the field is optional.
fn put_list<T>(out: &mut Value, key: &str, entries: &[T], write: fn(&T) -> Value, always: bool) {
    if always || !entries.is_empty() {
        out[key] = Value::Array(entries.iter().map(write).collect());
    }
}

/// One thing a provider tells the chat about a session.
#[derive(Clone, PartialEq, Debug)]
pub struct Frame {
    /// The session this is about.
    pub session: String,
    /// Rises by one per session; a replayed or resynced frame with a `seq` the chat has already seen is dropped.
    pub seq: u64,
    /// The turn it belongs to, from a provider that has turn ids.
    pub turn: Option<String>,
    pub event: Event,
}

/// A frame's kind and what it carries.
#[derive(Clone, PartialEq, Debug)]
pub enum Event {
    /// The session exists.
    SessionStarted {
        folder: String,
        branch: Option<String>,
        model: String,
        mode: String,
        account: Option<String>,
        /// The session a subagent or fork comes from.
        parent: Option<String>,
    },
    /// The session's name changed.
    SessionTitle {
        title: String,
        /// The person named it, which wins over the agent's name.
        chosen: bool,
    },
    SessionStatus { state: SessionState, detail: Option<String>, retry_at: Option<u64> },
    TurnStarted,
    /// An item appeared or changed; this is the whole item, and it wins over the deltas joined so far.
    ItemUpdated(Item),
    /// More of an item's text, addressed by where it goes so a replay stays idempotent.
    ItemDelta { id: String, field: DeltaField, offset: u64, chunk: String },
    RequestOpened(Request),
    RequestClosed { id: String, outcome: Outcome, option: Option<String> },
    /// The whole checklist, each time.
    Tasks(Vec<Task>),
    Usage(Usage),
    Notice {
        level: NoticeLevel,
        text: String,
        retry_at: Option<u64>,
        /// Names the notice: a later one with the same id takes its place.
        id: Option<String>,
        /// The item it is about, which it is drawn right after instead of at the end.
        after: Option<String>,
    },
    /// What the person might say next.
    Suggestion { text: Option<String> },
    TurnDone {
        status: TurnStatus,
        error: Option<String>,
        duration_ms: u64,
        usage: Option<Usage>,
        /// What the turn itself spent.
        spend: Option<TurnSpend>,
    },
    /// The conversation was cut back, as a rewind or a fresh start does: every item and notice after `after` is gone, and
    /// all of them without it.
    ItemsCut { after: Option<String> },
}

/// What one turn spent: its tokens, and its share of the session's cost.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct TurnSpend {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    /// In US dollars.
    pub cost: Option<f64>,
}

impl TurnSpend {
    pub fn to_json(&self) -> Value {
        let mut out = json!({ "input": self.input, "output": self.output, "cache_read": self.cache_read, "cache_write": self.cache_write });
        put(&mut out, "cost", self.cost);
        out
    }

    pub fn from_json(value: &Value) -> Option<Self> {
        let count = |key: &str| number(value, key).unwrap_or(0);
        Some(Self { input: count("input"), output: count("output"), cache_read: count("cache_read"), cache_write: count("cache_write"), cost: value.get("cost").and_then(Value::as_f64) })
    }
}

impl Frame {
    /// The frame as the JSON a provider streams.
    pub fn to_json(&self) -> Value {
        let mut out = json!({ "session": self.session, "seq": self.seq });
        put(&mut out, "turn", self.turn.clone());
        let kind = match &self.event {
            Event::SessionStarted { folder, branch, model, mode, account, parent } => {
                out["folder"] = json!(folder);
                put(&mut out, "branch", branch.clone());
                out["model"] = json!(model);
                out["mode"] = json!(mode);
                put(&mut out, "account", account.clone());
                put(&mut out, "parent", parent.clone());
                "session.started"
            }
            Event::SessionTitle { title, chosen } => {
                out["title"] = json!(title);
                out["chosen"] = json!(chosen);
                "session.title"
            }
            Event::SessionStatus { state, detail, retry_at } => {
                out["state"] = json!(state.as_str());
                put(&mut out, "detail", detail.clone());
                put(&mut out, "retry_at", *retry_at);
                "session.status"
            }
            Event::TurnStarted => "turn.started",
            Event::ItemUpdated(item) => {
                out["item"] = item.to_json();
                "item.updated"
            }
            Event::ItemDelta { id, field, offset, chunk } => {
                out["id"] = json!(id);
                out["field"] = json!(field.as_str());
                out["offset"] = json!(offset);
                out["chunk"] = json!(chunk);
                "item.delta"
            }
            Event::RequestOpened(request) => {
                out["request"] = request.to_json();
                "request.opened"
            }
            Event::RequestClosed { id, outcome, option } => {
                out["id"] = json!(id);
                out["outcome"] = json!(outcome.as_str());
                put(&mut out, "option", option.clone());
                "request.closed"
            }
            Event::Tasks(items) => {
                put_list(&mut out, "items", items, Task::to_json, true);
                "tasks"
            }
            Event::Usage(usage) => {
                merge(&mut out, usage.to_json());
                "usage"
            }
            Event::Notice { level, text, retry_at, id, after } => {
                out["level"] = json!(level.as_str());
                out["text"] = json!(text);
                put(&mut out, "retry_at", *retry_at);
                put(&mut out, "id", id.clone());
                put(&mut out, "after", after.clone());
                "notice"
            }
            Event::Suggestion { text } => {
                put(&mut out, "text", text.clone());
                "suggestion"
            }
            Event::TurnDone { status, error, duration_ms, usage, spend } => {
                out["status"] = json!(status.as_str());
                put(&mut out, "error", error.clone());
                out["duration_ms"] = json!(duration_ms);
                put(&mut out, "usage", usage.as_ref().map(Usage::to_json));
                put(&mut out, "spend", spend.as_ref().map(TurnSpend::to_json));
                "turn.done"
            }
            Event::ItemsCut { after } => {
                put(&mut out, "after", after.clone());
                "items.cut"
            }
        };
        out["type"] = json!(kind);
        out
    }

    /// The frame in `value`, or `None` when its `type` is one this version doesn't know or a required field is missing.
    pub fn from_json(value: &Value) -> Option<Self> {
        let event = match value.get("type")?.as_str()? {
            "session.started" => Event::SessionStarted {
                folder: text(value, "folder")?,
                branch: text(value, "branch"),
                model: text(value, "model")?,
                mode: text(value, "mode")?,
                account: text(value, "account"),
                parent: text(value, "parent"),
            },
            "session.title" => Event::SessionTitle { title: text(value, "title")?, chosen: flag(value, "chosen") },
            "session.status" => Event::SessionStatus {
                state: wire(value, "state", SessionState::parse)?,
                detail: text(value, "detail"),
                retry_at: number(value, "retry_at"),
            },
            "turn.started" => Event::TurnStarted,
            "item.updated" => Event::ItemUpdated(Item::from_json(value.get("item")?)?),
            "item.delta" => Event::ItemDelta {
                id: text(value, "id")?,
                field: wire(value, "field", DeltaField::parse)?,
                offset: number(value, "offset")?,
                chunk: text(value, "chunk")?,
            },
            "request.opened" => Event::RequestOpened(Request::from_json(value.get("request")?)?),
            "request.closed" => Event::RequestClosed {
                id: text(value, "id")?,
                outcome: wire(value, "outcome", Outcome::parse)?,
                option: text(value, "option"),
            },
            "tasks" => Event::Tasks(list(value, "items", Task::from_json)),
            "usage" => Event::Usage(Usage::from_json(value)?),
            "notice" => Event::Notice {
                level: wire(value, "level", NoticeLevel::parse)?,
                text: text(value, "text")?,
                retry_at: number(value, "retry_at"),
                id: text(value, "id"),
                after: text(value, "after"),
            },
            "suggestion" => Event::Suggestion { text: text(value, "text") },
            "turn.done" => Event::TurnDone {
                status: wire(value, "status", TurnStatus::parse)?,
                error: text(value, "error"),
                duration_ms: number(value, "duration_ms")?,
                usage: value.get("usage").and_then(Usage::from_json),
                spend: value.get("spend").and_then(TurnSpend::from_json),
            },
            "items.cut" => Event::ItemsCut { after: text(value, "after") },
            _ => return None,
        };
        Some(Self { session: text(value, "session")?, seq: number(value, "seq")?, turn: text(value, "turn"), event })
    }
}

fn merge(into: &mut Value, from: Value) {
    if let (Some(into), Value::Object(from)) = (into.as_object_mut(), from) {
        into.extend(from);
    }
}

/// A piece of the conversation: a message, a tool call, a change to files.
#[derive(Clone, PartialEq, Debug)]
pub struct Item {
    pub id: String,
    pub status: ItemStatus,
    /// The item this belongs to, as a subagent's calls belong to its `Subagent` item.
    pub parent: Option<String>,
    /// When it happened, in ms since 1970.
    pub at: u64,
    pub body: ItemBody,
    /// Pictures it holds (one sent with a message, one a tool gave back, one in the agent's reply), by the id they were
    /// given to Wings under (`host::register_image`), which `ui::image` draws.
    pub pictures: Vec<String>,
    /// The item a new one goes right after, instead of at the end. Only where it first appears.
    pub after: Option<String>,
}

/// An item's kind and what it carries.
#[derive(Clone, PartialEq, Debug)]
pub enum ItemBody {
    UserMessage {
        text: String,
        /// Paths of the files sent with it.
        files: Vec<String>,
        delivery: Delivery,
        /// Sent from another device or the terminal, not from this chat.
        from_elsewhere: bool,
        /// Who sent it when it isn't the person's own words, like "From the release session" or "Scheduled task".
        from: Option<String>,
    },
    AssistantMessage { text: String, phase: Option<Phase> },
    Reasoning { text: Option<String>, summary: Option<String>, tokens: Option<u64>, duration_ms: Option<u64> },
    Tool {
        name: String,
        action: ToolAction,
        title: String,
        /// The provider's own JSON for the call.
        input: Value,
        output: Option<String>,
        exit_code: Option<i64>,
        summary: Option<String>,
        /// The person ran it themselves (a shell command from the message box), not the agent.
        by_person: bool,
    },
    FileChange { changes: Vec<FileChange> },
    /// A proposed plan; approving it is a `RequestKind::Plan` request.
    Plan { markdown: String },
    Subagent {
        name: String,
        /// The subagent's own session.
        session: String,
        summary: Option<String>,
        /// The agent's warning about the summary, like a security warning, shown above it and never folded.
        note: Option<String>,
    },
    Compaction {
        summary: Option<String>,
        /// `auto` when the agent compacted by itself, `manual` when the person asked.
        trigger: Option<String>,
        /// How many tokens the context held before and after.
        tokens_before: Option<u64>,
        tokens_after: Option<u64>,
    },
    /// Something added to the conversation for the person to read under a title, like what a command printed in their name
    /// or a summary of what happened while they were away.
    Note { title: String, text: String },
    /// A line across the conversation, like "Scheduled run · 09:00".
    Divider { text: String },
    /// A background job (an agent, a command, a monitor) ended.
    Job {
        /// `agent`, `command`, `monitor` or `task`.
        job: String,
        title: String,
        /// The provider's word for how it ended, like `completed` or `failed`.
        outcome: String,
        duration_ms: Option<u64>,
        /// What it reported, shown under its line.
        report: Option<String>,
        /// The tool call that started it.
        call: Option<String>,
        /// The job's own id, which the provider reads its output and stops it by.
        task: Option<String>,
    },
    /// The person allowed an action the agent's guard blocked: what it was ("this command") and its specifics (the command).
    Allowed { what: String, detail: String },
}

impl Item {
    pub fn to_json(&self) -> Value {
        let mut out = json!({ "id": self.id, "status": self.status.as_str(), "at": self.at });
        put(&mut out, "parent", self.parent.clone());
        put_list(&mut out, "pictures", &self.pictures, |id| json!(id), false);
        put(&mut out, "after", self.after.clone());
        let kind = match &self.body {
            ItemBody::UserMessage { text, files, delivery, from_elsewhere, from } => {
                out["text"] = json!(text);
                out["files"] = json!(files);
                out["delivery"] = json!(delivery.as_str());
                out["from_elsewhere"] = json!(from_elsewhere);
                put(&mut out, "from", from.clone());
                "user_message"
            }
            ItemBody::AssistantMessage { text, phase } => {
                out["text"] = json!(text);
                put(&mut out, "phase", phase.map(Phase::as_str));
                "assistant_message"
            }
            ItemBody::Reasoning { text, summary, tokens, duration_ms } => {
                put(&mut out, "text", text.clone());
                put(&mut out, "summary", summary.clone());
                put(&mut out, "tokens", *tokens);
                put(&mut out, "duration_ms", *duration_ms);
                "reasoning"
            }
            ItemBody::Tool { name, action, title, input, output, exit_code, summary, by_person } => {
                out["name"] = json!(name);
                out["action"] = json!(action.as_str());
                out["title"] = json!(title);
                out["input"] = input.clone();
                put(&mut out, "output", output.clone());
                put(&mut out, "exit_code", *exit_code);
                put(&mut out, "summary", summary.clone());
                put(&mut out, "by_person", by_person.then_some(true));
                "tool"
            }
            ItemBody::FileChange { changes } => {
                put_list(&mut out, "changes", changes, FileChange::to_json, true);
                "file_change"
            }
            ItemBody::Plan { markdown } => {
                out["markdown"] = json!(markdown);
                "plan"
            }
            ItemBody::Subagent { name, session, summary, note } => {
                out["name"] = json!(name);
                out["session"] = json!(session);
                put(&mut out, "summary", summary.clone());
                put(&mut out, "note", note.clone());
                "subagent"
            }
            ItemBody::Compaction { summary, trigger, tokens_before, tokens_after } => {
                put(&mut out, "summary", summary.clone());
                put(&mut out, "trigger", trigger.clone());
                put(&mut out, "tokens_before", *tokens_before);
                put(&mut out, "tokens_after", *tokens_after);
                "compaction"
            }
            ItemBody::Note { title, text } => {
                out["title"] = json!(title);
                out["text"] = json!(text);
                "note"
            }
            ItemBody::Divider { text } => {
                out["text"] = json!(text);
                "divider"
            }
            ItemBody::Job { job, title, outcome, duration_ms, report, call, task } => {
                out["job"] = json!(job);
                out["title"] = json!(title);
                out["outcome"] = json!(outcome);
                put(&mut out, "duration_ms", *duration_ms);
                put(&mut out, "report", report.clone());
                put(&mut out, "call", call.clone());
                put(&mut out, "task", task.clone());
                "job"
            }
            ItemBody::Allowed { what, detail } => {
                out["what"] = json!(what);
                out["detail"] = json!(detail);
                "allowed"
            }
        };
        out["kind"] = json!(kind);
        out
    }

    /// The item in `value`, or `None` for a `kind` this version doesn't know or a missing required field.
    pub fn from_json(value: &Value) -> Option<Self> {
        let body = match value.get("kind")?.as_str()? {
            "user_message" => ItemBody::UserMessage {
                text: text(value, "text")?,
                files: texts(value, "files"),
                delivery: wire(value, "delivery", Delivery::parse).unwrap_or(Delivery::Queue),
                from_elsewhere: flag(value, "from_elsewhere"),
                from: text(value, "from"),
            },
            "assistant_message" => ItemBody::AssistantMessage { text: text(value, "text")?, phase: wire(value, "phase", Phase::parse) },
            "reasoning" => ItemBody::Reasoning {
                text: text(value, "text"),
                summary: text(value, "summary"),
                tokens: number(value, "tokens"),
                duration_ms: number(value, "duration_ms"),
            },
            "tool" => ItemBody::Tool {
                name: text(value, "name")?,
                action: wire(value, "action", ToolAction::parse).unwrap_or(ToolAction::Other),
                title: text(value, "title")?,
                input: value.get("input").cloned().unwrap_or(Value::Null),
                output: text(value, "output"),
                exit_code: value.get("exit_code").and_then(Value::as_i64),
                summary: text(value, "summary"),
                by_person: flag(value, "by_person"),
            },
            "file_change" => ItemBody::FileChange { changes: list(value, "changes", FileChange::from_json) },
            "plan" => ItemBody::Plan { markdown: text(value, "markdown")? },
            "subagent" => ItemBody::Subagent { name: text(value, "name")?, session: text(value, "session")?, summary: text(value, "summary"), note: text(value, "note") },
            "compaction" => ItemBody::Compaction {
                summary: text(value, "summary"),
                trigger: text(value, "trigger"),
                tokens_before: number(value, "tokens_before"),
                tokens_after: number(value, "tokens_after"),
            },
            "note" => ItemBody::Note { title: text(value, "title")?, text: text(value, "text")? },
            "divider" => ItemBody::Divider { text: text(value, "text")? },
            "job" => ItemBody::Job {
                job: text(value, "job")?,
                title: text(value, "title")?,
                outcome: text(value, "outcome")?,
                duration_ms: number(value, "duration_ms"),
                report: text(value, "report"),
                call: text(value, "call"),
                task: text(value, "task"),
            },
            "allowed" => ItemBody::Allowed { what: text(value, "what")?, detail: text(value, "detail").unwrap_or_default() },
            _ => return None,
        };
        Some(Self {
            id: text(value, "id")?,
            status: wire(value, "status", ItemStatus::parse)?,
            parent: text(value, "parent"),
            at: number(value, "at")?,
            body,
            pictures: texts(value, "pictures"),
            after: text(value, "after"),
        })
    }
}

/// One file a `FileChange` item or the `diff` call reports.
#[derive(Clone, PartialEq, Debug)]
pub struct FileChange {
    pub path: String,
    pub change: ChangeKind,
    /// A unified diff.
    pub patch: String,
    pub added: u64,
    pub removed: u64,
}

impl FileChange {
    pub fn to_json(&self) -> Value {
        json!({ "path": self.path, "change": self.change.as_str(), "patch": self.patch, "added": self.added, "removed": self.removed })
    }

    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self {
            path: text(value, "path")?,
            change: wire(value, "change", ChangeKind::parse)?,
            patch: text(value, "patch").unwrap_or_default(),
            added: number(value, "added").unwrap_or(0),
            removed: number(value, "removed").unwrap_or(0),
        })
    }
}

/// Something the agent waits on the person for: an approval, an answer, a plan to accept, a form.
#[derive(Clone, PartialEq, Debug)]
pub struct Request {
    pub id: String,
    pub kind: RequestKind,
    /// The tool call item it is about.
    pub item: Option<String>,
    pub title: String,
    pub detail: Option<String>,
    /// The answers the provider offers, in the order the chat draws them.
    pub options: Vec<RequestOption>,
    /// What a `Question` or `Form` request asks.
    pub questions: Vec<Question>,
    /// A typed reason can go with the answer.
    pub feedback: bool,
    /// Why the agent asks, in its own words, like "Edits outside src need your say".
    pub reason: Option<String>,
    /// The reason is a warning: a safety check stands behind it, or only the person can approve it.
    pub caution: bool,
    /// When it was asked, in ms since 1970, which the card counts its wait from.
    pub at: Option<u64>,
    /// The field of the tool call's input the person can change before allowing it; the answer carries the input changed.
    pub edit: Option<EditField>,
    /// The link a `Form` request asks the person to open, in place of questions.
    pub url: Option<String>,
}

/// A field of a tool call's input to change before allowing it.
#[derive(Clone, PartialEq, Debug)]
pub struct EditField {
    /// The input's key, like `command`.
    pub key: String,
    /// What the field is called on the card, like "Command".
    pub label: String,
    /// How many lines the field shows.
    pub lines: u64,
}

impl EditField {
    pub fn to_json(&self) -> Value {
        json!({ "key": self.key, "label": self.label, "lines": self.lines })
    }

    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self { key: text(value, "key")?, label: text(value, "label")?, lines: number(value, "lines").unwrap_or(1) })
    }
}

impl Request {
    pub fn to_json(&self) -> Value {
        let mut out = json!({ "id": self.id, "kind": self.kind.as_str(), "title": self.title, "feedback": self.feedback });
        put(&mut out, "item", self.item.clone());
        put(&mut out, "detail", self.detail.clone());
        put_list(&mut out, "options", &self.options, RequestOption::to_json, true);
        put_list(&mut out, "questions", &self.questions, Question::to_json, false);
        put(&mut out, "reason", self.reason.clone());
        put(&mut out, "caution", self.caution.then_some(true));
        put(&mut out, "at", self.at);
        put(&mut out, "edit", self.edit.as_ref().map(EditField::to_json));
        put(&mut out, "url", self.url.clone());
        out
    }

    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self {
            id: text(value, "id")?,
            kind: wire(value, "kind", RequestKind::parse)?,
            item: text(value, "item"),
            title: text(value, "title")?,
            detail: text(value, "detail"),
            options: list(value, "options", RequestOption::from_json),
            questions: list(value, "questions", Question::from_json),
            feedback: flag(value, "feedback"),
            reason: text(value, "reason"),
            caution: flag(value, "caution"),
            at: number(value, "at"),
            edit: value.get("edit").and_then(EditField::from_json),
            url: text(value, "url"),
        })
    }
}

/// One answer a request offers.
#[derive(Clone, PartialEq, Debug)]
pub struct RequestOption {
    pub id: String,
    pub label: String,
    pub effect: Effect,
    /// Shown beside the button, as what "allow always" will let through.
    pub warning: Option<String>,
}

impl RequestOption {
    pub fn to_json(&self) -> Value {
        let mut out = json!({ "id": self.id, "label": self.label, "effect": self.effect.as_str() });
        put(&mut out, "warning", self.warning.clone());
        out
    }

    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self {
            id: text(value, "id")?,
            label: text(value, "label")?,
            effect: wire(value, "effect", Effect::parse).unwrap_or(Effect::Other),
            warning: text(value, "warning"),
        })
    }
}

/// One question of a `Question` or `Form` request; the answers go back in `AnswerIn::values` under its `id`.
///
/// The contract names `questions[]` without its fields; these are the closest reading.
#[derive(Clone, PartialEq, Debug)]
pub struct Question {
    pub id: String,
    pub header: Option<String>,
    pub text: String,
    /// The choices; empty for a free-text question.
    pub options: Vec<QuestionOption>,
    /// More than one choice can be picked.
    pub multiple: bool,
    /// What a form's field says under it.
    pub description: Option<String>,
    /// A form's field that must be filled.
    pub required: bool,
    /// What a form's field takes, when it has no choices; free text when none.
    pub input: Option<FieldInput>,
}

wire_enum! {
    /// What a form's field takes.
    FieldInput { Text = "text", Number = "number", Integer = "integer", Boolean = "boolean" }
}

/// A choice of a `Question`.
#[derive(Clone, PartialEq, Debug)]
pub struct QuestionOption {
    pub label: String,
    pub description: Option<String>,
    /// What shows of it while it is the one looked at, as Markdown: a mockup, a code sample.
    pub preview: Option<String>,
    /// What the answer carries for it, when that isn't its label (a form's choice).
    pub value: Option<String>,
}

impl QuestionOption {
    pub fn to_json(&self) -> Value {
        let mut out = json!({ "label": self.label });
        put(&mut out, "description", self.description.clone());
        put(&mut out, "preview", self.preview.clone());
        put(&mut out, "value", self.value.clone());
        out
    }

    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self { label: text(value, "label")?, description: text(value, "description"), preview: text(value, "preview"), value: text(value, "value") })
    }
}

impl Question {
    pub fn to_json(&self) -> Value {
        let mut out = json!({ "id": self.id, "text": self.text, "multiple": self.multiple });
        put(&mut out, "header", self.header.clone());
        put_list(&mut out, "options", &self.options, QuestionOption::to_json, false);
        put(&mut out, "description", self.description.clone());
        put(&mut out, "required", self.required.then_some(true));
        put(&mut out, "input", self.input.map(|input| input.as_str()));
        out
    }

    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self {
            id: text(value, "id")?,
            header: text(value, "header"),
            text: text(value, "text")?,
            options: list(value, "options", QuestionOption::from_json),
            multiple: flag(value, "multiple"),
            description: text(value, "description"),
            required: flag(value, "required"),
            input: wire(value, "input", FieldInput::parse),
        })
    }
}

/// One line of the agent's checklist.
#[derive(Clone, PartialEq, Debug)]
pub struct Task {
    pub id: String,
    pub text: String,
    pub status: TaskStatus,
    /// What it reads as while it runs, like "Running the tests", when the agent words it apart from `text`.
    pub active: Option<String>,
}

impl Task {
    pub fn to_json(&self) -> Value {
        let mut out = json!({ "id": self.id, "text": self.text, "status": self.status.as_str() });
        put(&mut out, "active", self.active.clone());
        out
    }

    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self { id: text(value, "id")?, text: text(value, "text")?, status: wire(value, "status", TaskStatus::parse)?, active: text(value, "active") })
    }
}

/// Context, tokens, cost and limits, each when the provider knows it. It is the `usage` frame's fields and the `usage`
/// call's answer.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Usage {
    /// Tokens in the context window now.
    pub context: Option<ContextUsage>,
    pub tokens: Option<TokenUsage>,
    /// In US dollars.
    pub cost: Option<f64>,
    /// Plan limits, as Claude's five-hour and weekly windows.
    pub limits: Vec<Limit>,
    /// When the prompt cache goes cold, in ms since 1970: until then the next message reads what it holds, cheaper and
    /// quicker.
    pub cache_until: Option<u64>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ContextUsage {
    pub used: u64,
    pub window: u64,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct TokenUsage {
    /// Of the last turn.
    pub last: u64,
    /// Of the session.
    pub total: u64,
}

/// A usage limit the account has.
///
/// `used` is the percent of the limit spent, 0 to 100, as Claude Code and Codex report it. `resets_at` is in ms since
/// 1970.
#[derive(Clone, PartialEq, Debug)]
pub struct Limit {
    pub label: String,
    pub used: f64,
    pub resets_at: Option<u64>,
}

impl Limit {
    pub fn to_json(&self) -> Value {
        let mut out = json!({ "label": self.label, "used": self.used });
        put(&mut out, "resets_at", self.resets_at);
        out
    }

    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self { label: text(value, "label")?, used: value.get("used")?.as_f64()?, resets_at: number(value, "resets_at") })
    }
}

impl Usage {
    pub fn to_json(&self) -> Value {
        let mut out = json!({});
        put(&mut out, "context", self.context.map(|c| json!({ "used": c.used, "window": c.window })));
        put(&mut out, "tokens", self.tokens.map(|t| json!({ "last": t.last, "total": t.total })));
        put(&mut out, "cost", self.cost);
        put_list(&mut out, "limits", &self.limits, Limit::to_json, false);
        put(&mut out, "cache_until", self.cache_until);
        out
    }

    /// Always reads, since every field is optional; `None` only when `value` isn't an object.
    pub fn from_json(value: &Value) -> Option<Self> {
        value.as_object()?;
        let pair = |key: &str, a: &str, b: &str| Some((number(value.get(key)?, a)?, number(value.get(key)?, b)?));
        Some(Self {
            context: pair("context", "used", "window").map(|(used, window)| ContextUsage { used, window }),
            tokens: pair("tokens", "last", "total").map(|(last, total)| TokenUsage { last, total }),
            cost: value.get("cost").and_then(Value::as_f64),
            limits: list(value, "limits", Limit::from_json),
            cache_until: number(value, "cache_until"),
        })
    }
}

/// What a provider can do; the chat leaves out the controls for what it can't, instead of naming providers.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Capabilities {
    pub fork: bool,
    /// A message can steer a running turn.
    pub steer: bool,
    pub resume: bool,
    pub compact: bool,
    pub revert: bool,
    pub questions: bool,
    pub plans: bool,
    /// The person can change a tool call's input before allowing it.
    pub edit_before_allow: bool,
    pub limits: bool,
    pub cost: bool,
    /// `read_transcript` works.
    pub transcript: bool,
    pub streams_tool_output: bool,
    pub turn_ids: TurnIds,
}

impl Default for Capabilities {
    fn default() -> Self {
        Self {
            fork: false,
            steer: false,
            resume: false,
            compact: false,
            revert: false,
            questions: false,
            plans: false,
            edit_before_allow: false,
            limits: false,
            cost: false,
            transcript: false,
            streams_tool_output: false,
            turn_ids: TurnIds::None,
        }
    }
}

impl Capabilities {
    pub fn to_json(&self) -> Value {
        json!({
            "fork": self.fork, "steer": self.steer, "resume": self.resume, "compact": self.compact, "revert": self.revert,
            "questions": self.questions, "plans": self.plans, "edit_before_allow": self.edit_before_allow,
            "limits": self.limits, "cost": self.cost, "transcript": self.transcript,
            "streams_tool_output": self.streams_tool_output, "turn_ids": self.turn_ids.as_str(),
        })
    }

    /// Missing flags read as `false` and a missing or unknown `turn_ids` as `None`.
    pub fn from_json(value: &Value) -> Option<Self> {
        value.as_object()?;
        Some(Self {
            fork: flag(value, "fork"),
            steer: flag(value, "steer"),
            resume: flag(value, "resume"),
            compact: flag(value, "compact"),
            revert: flag(value, "revert"),
            questions: flag(value, "questions"),
            plans: flag(value, "plans"),
            edit_before_allow: flag(value, "edit_before_allow"),
            limits: flag(value, "limits"),
            cost: flag(value, "cost"),
            transcript: flag(value, "transcript"),
            streams_tool_output: flag(value, "streams_tool_output"),
            turn_ids: wire(value, "turn_ids", TurnIds::parse).unwrap_or(TurnIds::None),
        })
    }
}

/// `describe`'s answer: who the provider is.
#[derive(Clone, PartialEq, Debug)]
pub struct Describe {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub version: String,
    pub capabilities: Capabilities,
}

impl Describe {
    pub fn to_json(&self) -> Value {
        json!({ "id": self.id, "name": self.name, "icon": self.icon, "version": self.version, "capabilities": self.capabilities.to_json() })
    }

    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self {
            id: text(value, "id")?,
            name: text(value, "name")?,
            icon: text(value, "icon").unwrap_or_default(),
            version: text(value, "version").unwrap_or_default(),
            capabilities: Capabilities::from_json(value.get("capabilities")?)?,
        })
    }
}

/// An account the provider is signed in with, from `accounts`.
#[derive(Clone, PartialEq, Debug)]
pub struct Account {
    pub id: String,
    pub label: String,
    pub email: Option<String>,
    pub plan: Option<String>,
}

impl Account {
    pub fn to_json(&self) -> Value {
        let mut out = json!({ "id": self.id, "label": self.label });
        put(&mut out, "email", self.email.clone());
        put(&mut out, "plan", self.plan.clone());
        out
    }

    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self { id: text(value, "id")?, label: text(value, "label")?, email: text(value, "email"), plan: text(value, "plan") })
    }
}

/// A session in `list_sessions`' answer.
#[derive(Clone, PartialEq, Debug)]
pub struct SessionSummary {
    pub id: String,
    pub title: String,
    pub folder: String,
    /// When it last changed, in ms since 1970.
    pub updated: u64,
    pub parent: Option<String>,
}

impl SessionSummary {
    pub fn to_json(&self) -> Value {
        let mut out = json!({ "id": self.id, "title": self.title, "folder": self.folder, "updated": self.updated });
        put(&mut out, "parent", self.parent.clone());
        out
    }

    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self {
            id: text(value, "id")?,
            title: text(value, "title")?,
            folder: text(value, "folder")?,
            updated: number(value, "updated")?,
            parent: text(value, "parent"),
        })
    }
}

/// `list_sessions`' input.
#[derive(Clone, PartialEq, Debug)]
pub struct ListSessionsIn {
    pub folder: Option<String>,
    pub search: Option<String>,
    pub cursor: Option<String>,
    pub limit: u64,
}

impl ListSessionsIn {
    pub fn to_json(&self) -> Value {
        let mut out = json!({ "limit": self.limit });
        put(&mut out, "folder", self.folder.clone());
        put(&mut out, "search", self.search.clone());
        put(&mut out, "cursor", self.cursor.clone());
        out
    }

    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self { folder: text(value, "folder"), search: text(value, "search"), cursor: text(value, "cursor"), limit: number(value, "limit")? })
    }
}

/// `list_sessions`' answer; `cursor` asks for the next page.
#[derive(Clone, PartialEq, Debug)]
pub struct ListSessionsOut {
    pub sessions: Vec<SessionSummary>,
    pub cursor: Option<String>,
}

impl ListSessionsOut {
    pub fn to_json(&self) -> Value {
        let mut out = json!({});
        put_list(&mut out, "sessions", &self.sessions, SessionSummary::to_json, true);
        put(&mut out, "cursor", self.cursor.clone());
        out
    }

    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self { sessions: list(value, "sessions", SessionSummary::from_json), cursor: text(value, "cursor") })
    }
}

/// An input or answer that is only a session id: `resume`, `interrupt`, `snapshot`, `usage`, and what `start`, `resume`
/// and `fork` answer.
#[derive(Clone, PartialEq, Debug)]
pub struct SessionRef {
    pub session: String,
}

impl SessionRef {
    pub fn to_json(&self) -> Value {
        json!({ "session": self.session })
    }

    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self { session: text(value, "session")? })
    }
}

/// `read_transcript`'s input.
#[derive(Clone, PartialEq, Debug)]
pub struct TranscriptIn {
    pub session: String,
    pub cursor: Option<String>,
}

impl TranscriptIn {
    pub fn to_json(&self) -> Value {
        let mut out = json!({ "session": self.session });
        put(&mut out, "cursor", self.cursor.clone());
        out
    }

    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self { session: text(value, "session")?, cursor: text(value, "cursor") })
    }
}

/// `read_transcript`'s answer: the frames of the stream with final values only. A frame this version doesn't know is
/// left out.
#[derive(Clone, PartialEq, Debug)]
pub struct TranscriptOut {
    pub frames: Vec<Frame>,
    pub cursor: Option<String>,
}

impl TranscriptOut {
    pub fn to_json(&self) -> Value {
        let mut out = json!({});
        put_list(&mut out, "frames", &self.frames, Frame::to_json, true);
        put(&mut out, "cursor", self.cursor.clone());
        out
    }

    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self { frames: list(value, "frames", Frame::from_json), cursor: text(value, "cursor") })
    }
}

/// `snapshot`'s answer: where a session stands now, to catch up after a lost stream. Frames with a `seq` above `seq`
/// follow it.
#[derive(Clone, PartialEq, Debug)]
pub struct Snapshot {
    pub items: Vec<Item>,
    pub status: SessionState,
    pub tasks: Vec<Task>,
    /// The requests still open.
    pub requests: Vec<Request>,
    /// The requests that were answered, cancelled or expired, oldest first, each as it was asked: what the chat shows of a
    /// plan or a question after the person has answered it. A provider may keep only the newest few.
    pub closed: Vec<ClosedRequest>,
    pub seq: u64,
}

/// A request that is no longer open.
#[derive(Clone, PartialEq, Debug)]
pub struct ClosedRequest {
    pub request: Request,
    pub outcome: Outcome,
    /// The option the answer was, when it was one.
    pub option: Option<String>,
}

impl ClosedRequest {
    pub fn to_json(&self) -> Value {
        let mut out = json!({ "request": self.request.to_json(), "outcome": self.outcome.as_str() });
        put(&mut out, "option", self.option.clone());
        out
    }

    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self { request: Request::from_json(value.get("request")?)?, outcome: wire(value, "outcome", Outcome::parse)?, option: text(value, "option") })
    }
}

impl Snapshot {
    pub fn to_json(&self) -> Value {
        let mut out = json!({ "status": self.status.as_str(), "seq": self.seq });
        put_list(&mut out, "items", &self.items, Item::to_json, true);
        put_list(&mut out, "tasks", &self.tasks, Task::to_json, true);
        put_list(&mut out, "requests", &self.requests, Request::to_json, true);
        put_list(&mut out, "closed", &self.closed, ClosedRequest::to_json, false);
        out
    }

    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self {
            items: list(value, "items", Item::from_json),
            status: wire(value, "status", SessionState::parse)?,
            tasks: list(value, "tasks", Task::from_json),
            requests: list(value, "requests", Request::from_json),
            closed: list(value, "closed", ClosedRequest::from_json),
            seq: number(value, "seq")?,
        })
    }
}

/// `start`'s input.
#[derive(Clone, PartialEq, Debug)]
pub struct StartIn {
    pub folder: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub mode: Option<String>,
    pub account: Option<String>,
    /// The first message.
    pub text: Option<String>,
    pub files: Vec<String>,
}

impl StartIn {
    pub fn to_json(&self) -> Value {
        let mut out = json!({ "folder": self.folder });
        put(&mut out, "model", self.model.clone());
        put(&mut out, "effort", self.effort.clone());
        put(&mut out, "mode", self.mode.clone());
        put(&mut out, "account", self.account.clone());
        put(&mut out, "text", self.text.clone());
        if !self.files.is_empty() {
            out["files"] = json!(self.files);
        }
        out
    }

    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self {
            folder: text(value, "folder")?,
            model: text(value, "model"),
            effort: text(value, "effort"),
            mode: text(value, "mode"),
            account: text(value, "account"),
            text: text(value, "text"),
            files: texts(value, "files"),
        })
    }
}

/// `fork`'s input.
#[derive(Clone, PartialEq, Debug)]
pub struct ForkIn {
    pub session: String,
    /// The item to fork before; without it the fork has the whole session.
    pub before: Option<String>,
}

impl ForkIn {
    pub fn to_json(&self) -> Value {
        let mut out = json!({ "session": self.session });
        put(&mut out, "before", self.before.clone());
        out
    }

    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self { session: text(value, "session")?, before: text(value, "before") })
    }
}

/// `send`'s input.
#[derive(Clone, PartialEq, Debug)]
pub struct SendIn {
    pub session: String,
    pub text: String,
    pub files: Vec<String>,
    pub delivery: Delivery,
}

impl SendIn {
    pub fn to_json(&self) -> Value {
        json!({ "session": self.session, "text": self.text, "files": self.files, "delivery": self.delivery.as_str() })
    }

    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self {
            session: text(value, "session")?,
            text: text(value, "text")?,
            files: texts(value, "files"),
            delivery: wire(value, "delivery", Delivery::parse).unwrap_or(Delivery::Queue),
        })
    }
}

/// `send`'s answer, once the message is accepted, not when the turn ends.
#[derive(Clone, PartialEq, Debug)]
pub struct SendOut {
    /// The id of the user message item.
    pub item: String,
}

impl SendOut {
    pub fn to_json(&self) -> Value {
        json!({ "item": self.item })
    }

    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self { item: text(value, "item")? })
    }
}

/// `answer`'s input.
#[derive(Clone, PartialEq, Debug)]
pub struct AnswerIn {
    pub session: String,
    pub request: String,
    /// The `RequestOption::id` picked.
    pub option: String,
    pub feedback: Option<String>,
    /// A question's or form's answers. The contract doesn't give their shape; this carries them as the chat builds
    /// them, an object keyed by `Question::id`.
    pub values: Option<Value>,
}

impl AnswerIn {
    pub fn to_json(&self) -> Value {
        let mut out = json!({ "session": self.session, "request": self.request, "option": self.option });
        put(&mut out, "feedback", self.feedback.clone());
        put(&mut out, "values", self.values.clone());
        out
    }

    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self {
            session: text(value, "session")?,
            request: text(value, "request")?,
            option: text(value, "option")?,
            feedback: text(value, "feedback"),
            values: value.get("values").cloned(),
        })
    }
}

/// `sign_in`'s and `models`' input: the account they are about, or the default one.
#[derive(Clone, PartialEq, Debug)]
pub struct AccountRef {
    pub account: Option<String>,
}

impl AccountRef {
    pub fn to_json(&self) -> Value {
        let mut out = json!({});
        put(&mut out, "account", self.account.clone());
        out
    }

    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self { account: text(value, "account") })
    }
}

/// A model `models` offers.
#[derive(Clone, PartialEq, Debug)]
pub struct Model {
    pub id: String,
    pub label: String,
    /// The efforts it can run at, by name.
    pub efforts: Vec<String>,
    pub default_effort: Option<String>,
    /// The one a new session starts with.
    pub default: bool,
}

impl Model {
    pub fn to_json(&self) -> Value {
        let mut out = json!({ "id": self.id, "label": self.label, "efforts": self.efforts, "default": self.default });
        put(&mut out, "default_effort", self.default_effort.clone());
        out
    }

    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self {
            id: text(value, "id")?,
            label: text(value, "label")?,
            efforts: texts(value, "efforts"),
            default_effort: text(value, "default_effort"),
            default: flag(value, "default"),
        })
    }
}

/// A mode `modes` offers: Claude's Ask first, Plan, Auto; OpenCode's agents; Codex's approval policies.
#[derive(Clone, PartialEq, Debug)]
pub struct Mode {
    pub id: String,
    pub label: String,
    pub description: Option<String>,
}

impl Mode {
    pub fn to_json(&self) -> Value {
        let mut out = json!({ "id": self.id, "label": self.label });
        put(&mut out, "description", self.description.clone());
        out
    }

    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self { id: text(value, "id")?, label: text(value, "label")?, description: text(value, "description") })
    }
}

/// `set`'s input: what to change on a session; what is `None` stays.
#[derive(Clone, PartialEq, Debug)]
pub struct SetIn {
    pub session: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub mode: Option<String>,
}

impl SetIn {
    pub fn to_json(&self) -> Value {
        let mut out = json!({ "session": self.session });
        put(&mut out, "model", self.model.clone());
        put(&mut out, "effort", self.effort.clone());
        put(&mut out, "mode", self.mode.clone());
        out
    }

    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self { session: text(value, "session")?, model: text(value, "model"), effort: text(value, "effort"), mode: text(value, "mode") })
    }
}

/// `commands`' input.
#[derive(Clone, PartialEq, Debug)]
pub struct CommandsIn {
    pub session: Option<String>,
}

impl CommandsIn {
    pub fn to_json(&self) -> Value {
        let mut out = json!({});
        put(&mut out, "session", self.session.clone());
        out
    }

    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self { session: text(value, "session") })
    }
}

/// A slash command `commands` offers.
#[derive(Clone, PartialEq, Debug)]
pub struct Command {
    pub name: String,
    pub description: Option<String>,
    /// What its argument looks like, as `<file>`.
    pub hint: Option<String>,
}

impl Command {
    pub fn to_json(&self) -> Value {
        let mut out = json!({ "name": self.name });
        put(&mut out, "description", self.description.clone());
        put(&mut out, "hint", self.hint.clone());
        out
    }

    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self { name: text(value, "name")?, description: text(value, "description"), hint: text(value, "hint") })
    }
}

/// `diff`'s input; its answer is a list of `FileChange`.
#[derive(Clone, PartialEq, Debug)]
pub struct DiffIn {
    pub session: String,
    /// One turn's diff; without it the whole session's.
    pub turn: Option<String>,
}

impl DiffIn {
    pub fn to_json(&self) -> Value {
        let mut out = json!({ "session": self.session });
        put(&mut out, "turn", self.turn.clone());
        out
    }

    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Self { session: text(value, "session")?, turn: text(value, "turn") })
    }
}

/// Encodes a list as the JSON array a call answers, as `accounts` does.
pub fn list_to_json<T>(entries: &[T], write: fn(&T) -> Value) -> Value {
    Value::Array(entries.iter().map(write).collect())
}

/// Reads the array a list-answering call gives (`accounts`, `models`, `modes`, `commands`, `diff`); entries it can't
/// read are skipped.
pub fn list_from_json<T>(value: &Value, read: fn(&Value) -> Option<T>) -> Vec<T> {
    value.as_array().map(|entries| entries.iter().filter_map(read).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(event: Event) -> Frame {
        Frame { session: "s1".into(), seq: 7, turn: Some("t1".into()), event }
    }

    fn item(body: ItemBody) -> Item {
        Item { id: "i1".into(), status: ItemStatus::Running, parent: Some("p".into()), at: 1000, body, pictures: Vec::new(), after: None }
    }

    fn usage() -> Usage {
        Usage {
            context: Some(ContextUsage { used: 10, window: 200 }),
            tokens: Some(TokenUsage { last: 3, total: 30 }),
            cost: Some(0.5),
            limits: vec![Limit { label: "5h".into(), used: 0.25, resets_at: Some(99) }],
            cache_until: Some(300_000),
        }
    }

    fn request() -> Request {
        Request {
            id: "r1".into(),
            kind: RequestKind::Question,
            item: Some("i1".into()),
            title: "Run it?".into(),
            detail: Some("rm -rf".into()),
            options: vec![
                RequestOption { id: "a".into(), label: "Allow".into(), effect: Effect::AllowOnce, warning: None },
                RequestOption { id: "b".into(), label: "Stop".into(), effect: Effect::DenyAndStop, warning: Some("careful".into()) },
            ],
            questions: vec![Question {
                id: "q".into(),
                header: Some("Pick".into()),
                text: "Which?".into(),
                options: vec![QuestionOption { label: "One".into(), description: Some("first".into()), preview: Some("`one`".into()), value: Some("1".into()) }],
                multiple: true,
                description: Some("Any".into()),
                required: true,
                input: Some(FieldInput::Integer),
            }],
            feedback: true,
            reason: Some("Outside the folder".into()),
            caution: true,
            at: Some(42),
            edit: Some(EditField { key: "command".into(), label: "Command".into(), lines: 3 }),
            url: Some("https://example.com".into()),
        }
    }

    fn round_trip(frame: Frame) -> Value {
        let json = frame.to_json();
        assert_eq!(Frame::from_json(&json), Some(frame));
        json
    }

    #[test]
    fn session_started_frame_round_trips() {
        let json = round_trip(frame(Event::SessionStarted {
            folder: "/w".into(),
            branch: Some("main".into()),
            model: "m".into(),
            mode: "plan".into(),
            account: Some("a".into()),
            parent: Some("s0".into()),
        }));
        assert_eq!(
            json,
            json!({ "session": "s1", "seq": 7, "turn": "t1", "type": "session.started", "folder": "/w", "branch": "main",
                "model": "m", "mode": "plan", "account": "a", "parent": "s0" })
        );
    }

    #[test]
    fn session_title_frame_round_trips() {
        let json = round_trip(frame(Event::SessionTitle { title: "T".into(), chosen: true }));
        assert_eq!(json, json!({ "session": "s1", "seq": 7, "turn": "t1", "type": "session.title", "title": "T", "chosen": true }));
    }

    #[test]
    fn session_status_frame_round_trips() {
        let json = round_trip(frame(Event::SessionStatus { state: SessionState::WaitingApproval, detail: Some("d".into()), retry_at: Some(5) }));
        assert_eq!(
            json,
            json!({ "session": "s1", "seq": 7, "turn": "t1", "type": "session.status", "state": "waiting_approval", "detail": "d", "retry_at": 5 })
        );
        for state in [SessionState::Idle, SessionState::Working, SessionState::WaitingInput, SessionState::Retrying, SessionState::Error] {
            round_trip(frame(Event::SessionStatus { state, detail: None, retry_at: None }));
        }
    }

    #[test]
    fn turn_started_frame_round_trips() {
        let json = round_trip(frame(Event::TurnStarted));
        assert_eq!(json, json!({ "session": "s1", "seq": 7, "turn": "t1", "type": "turn.started" }));
    }

    #[test]
    fn item_updated_frame_round_trips() {
        let json = round_trip(frame(Event::ItemUpdated(item(ItemBody::Plan { markdown: "# p".into() }))));
        assert_eq!(
            json,
            json!({ "session": "s1", "seq": 7, "turn": "t1", "type": "item.updated",
                "item": { "id": "i1", "kind": "plan", "status": "running", "parent": "p", "at": 1000, "markdown": "# p" } })
        );
    }

    #[test]
    fn item_delta_frame_round_trips() {
        let json = round_trip(frame(Event::ItemDelta { id: "i1".into(), field: DeltaField::Thinking, offset: 12, chunk: "hm".into() }));
        assert_eq!(
            json,
            json!({ "session": "s1", "seq": 7, "turn": "t1", "type": "item.delta", "id": "i1", "field": "thinking", "offset": 12, "chunk": "hm" })
        );
    }

    #[test]
    fn request_opened_frame_round_trips() {
        let json = round_trip(frame(Event::RequestOpened(request())));
        assert_eq!(json["type"], "request.opened");
        assert_eq!(json["request"]["kind"], "question");
        assert_eq!(json["request"]["options"][1]["effect"], "deny_and_stop");
        assert_eq!(json["request"]["options"][1]["warning"], "careful");
        assert_eq!(json["request"]["feedback"], true);
        assert_eq!(json["request"]["edit"], json!({ "key": "command", "label": "Command", "lines": 3 }));
        assert_eq!((json["request"]["caution"].clone(), json["request"]["at"].clone()), (json!(true), json!(42)));
        assert_eq!(json["request"]["questions"][0]["input"], "integer");
        assert_eq!(json["request"]["questions"][0]["options"][0]["value"], "1");
    }

    #[test]
    fn request_closed_frame_round_trips() {
        let json = round_trip(frame(Event::RequestClosed { id: "r1".into(), outcome: Outcome::Expired, option: Some("a".into()) }));
        assert_eq!(
            json,
            json!({ "session": "s1", "seq": 7, "turn": "t1", "type": "request.closed", "id": "r1", "outcome": "expired", "option": "a" })
        );
    }

    #[test]
    fn tasks_frame_round_trips() {
        let json = round_trip(frame(Event::Tasks(vec![
            Task { id: "1".into(), text: "a".into(), status: TaskStatus::Running, active: Some("doing a".into()) },
            Task { id: "2".into(), text: "b".into(), status: TaskStatus::Cancelled, active: None },
        ])));
        assert_eq!(
            json,
            json!({ "session": "s1", "seq": 7, "turn": "t1", "type": "tasks",
                "items": [{ "id": "1", "text": "a", "status": "running", "active": "doing a" }, { "id": "2", "text": "b", "status": "cancelled" }] })
        );
    }

    #[test]
    fn usage_frame_round_trips() {
        let json = round_trip(frame(Event::Usage(usage())));
        assert_eq!(
            json,
            json!({ "session": "s1", "seq": 7, "turn": "t1", "type": "usage", "context": { "used": 10, "window": 200 },
                "tokens": { "last": 3, "total": 30 }, "cost": 0.5, "limits": [{ "label": "5h", "used": 0.25, "resets_at": 99 }], "cache_until": 300_000 })
        );
    }

    #[test]
    fn notice_frame_round_trips() {
        let json = round_trip(frame(Event::Notice { level: NoticeLevel::Warning, text: "slow".into(), retry_at: Some(3), id: None, after: None }));
        assert_eq!(
            json,
            json!({ "session": "s1", "seq": 7, "turn": "t1", "type": "notice", "level": "warning", "text": "slow", "retry_at": 3 })
        );
        let placed = round_trip(frame(Event::Notice { level: NoticeLevel::Info, text: "ready".into(), retry_at: None, id: Some("n1".into()), after: Some("c3".into()) }));
        assert_eq!((&placed["id"], &placed["after"]), (&json!("n1"), &json!("c3")));
    }

    #[test]
    fn items_cut_frame_round_trips() {
        let json = round_trip(frame(Event::ItemsCut { after: Some("u2".into()) }));
        assert_eq!(json, json!({ "session": "s1", "seq": 7, "turn": "t1", "type": "items.cut", "after": "u2" }));
        assert!(round_trip(frame(Event::ItemsCut { after: None })).get("after").is_none());
    }

    #[test]
    fn suggestion_frame_round_trips() {
        let json = round_trip(frame(Event::Suggestion { text: Some("run the tests".into()) }));
        assert_eq!(json, json!({ "session": "s1", "seq": 7, "turn": "t1", "type": "suggestion", "text": "run the tests" }));
        round_trip(frame(Event::Suggestion { text: None }));
    }

    #[test]
    fn turn_done_frame_round_trips() {
        let json = round_trip(frame(Event::TurnDone {
            status: TurnStatus::Interrupted,
            error: Some("e".into()),
            duration_ms: 1500,
            usage: Some(Usage { cost: Some(1.0), ..Usage::default() }),
            spend: Some(TurnSpend { input: 1, output: 2, cache_read: 3, cache_write: 4, cost: Some(0.25) }),
        }));
        assert_eq!(
            json,
            json!({ "session": "s1", "seq": 7, "turn": "t1", "type": "turn.done", "status": "interrupted", "error": "e",
                "duration_ms": 1500, "usage": { "cost": 1.0 },
                "spend": { "input": 1, "output": 2, "cache_read": 3, "cache_write": 4, "cost": 0.25 } })
        );
    }

    fn item_round_trip(body: ItemBody) -> Value {
        let item = item(body);
        let json = item.to_json();
        assert_eq!(Item::from_json(&json), Some(item));
        json
    }

    #[test]
    fn user_message_item_round_trips() {
        let json = item_round_trip(ItemBody::UserMessage { text: "hi".into(), files: vec!["a.png".into()], delivery: Delivery::Steer, from_elsewhere: true, from: None });
        assert_eq!(
            json,
            json!({ "id": "i1", "kind": "user_message", "status": "running", "parent": "p", "at": 1000, "text": "hi",
                "files": ["a.png"], "delivery": "steer", "from_elsewhere": true })
        );
    }

    #[test]
    fn assistant_message_item_round_trips() {
        let json = item_round_trip(ItemBody::AssistantMessage { text: "ok".into(), phase: Some(Phase::Commentary) });
        assert_eq!(json["kind"], "assistant_message");
        assert_eq!(json["phase"], "commentary");
    }

    #[test]
    fn reasoning_item_round_trips() {
        let json = item_round_trip(ItemBody::Reasoning { text: Some("t".into()), summary: Some("s".into()), tokens: Some(4), duration_ms: Some(9) });
        assert_eq!(json["kind"], "reasoning");
        assert_eq!(json["duration_ms"], 9);
    }

    #[test]
    fn tool_item_round_trips() {
        let json = item_round_trip(ItemBody::Tool {
            name: "Bash".into(),
            action: ToolAction::Run,
            title: "ls".into(),
            input: json!({ "command": "ls" }),
            output: Some("a".into()),
            exit_code: Some(1),
            summary: Some("listed".into()),
            by_person: false,
        });
        assert_eq!(
            json,
            json!({ "id": "i1", "kind": "tool", "status": "running", "parent": "p", "at": 1000, "name": "Bash", "action": "run",
                "title": "ls", "input": { "command": "ls" }, "output": "a", "exit_code": 1, "summary": "listed" })
        );
        let mine = item_round_trip(ItemBody::Tool {
            name: "Shell".into(),
            action: ToolAction::Run,
            title: "$ ls".into(),
            input: Value::Null,
            output: None,
            exit_code: None,
            summary: None,
            by_person: true,
        });
        assert_eq!(mine["by_person"], true);
    }

    #[test]
    fn file_change_item_round_trips() {
        let json = item_round_trip(ItemBody::FileChange {
            changes: vec![FileChange { path: "a.rs".into(), change: ChangeKind::Rename, patch: "@@".into(), added: 2, removed: 1 }],
        });
        assert_eq!(json["kind"], "file_change");
        assert_eq!(json["changes"][0], json!({ "path": "a.rs", "change": "rename", "patch": "@@", "added": 2, "removed": 1 }));
    }

    #[test]
    fn plan_item_round_trips() {
        assert_eq!(item_round_trip(ItemBody::Plan { markdown: "m".into() })["kind"], "plan");
    }

    #[test]
    fn subagent_item_round_trips() {
        let json = item_round_trip(ItemBody::Subagent { name: "explore".into(), session: "s2".into(), summary: None, note: None });
        assert_eq!(json["kind"], "subagent");
        assert_eq!(json["session"], "s2");
        assert!(json.get("summary").is_none());
    }

    /// An item's pictures, a relayed message's sender and a hand-back's note go out only when there are some, and read back.
    #[test]
    fn pictures_sender_and_note_round_trip_when_set() {
        let mut said = item(ItemBody::UserMessage { text: "hi".into(), files: Vec::new(), delivery: Delivery::Queue, from_elsewhere: true, from: Some("Scheduled task".into()) });
        said.pictures = vec!["p1".into(), "p2".into()];
        let json = said.to_json();
        assert_eq!((json["pictures"].clone(), json["from"].clone()), (json!(["p1", "p2"]), json!("Scheduled task")));
        assert_eq!(Item::from_json(&json), Some(said));
        let report = item_round_trip(ItemBody::Subagent { name: "r".into(), session: "s2".into(), summary: Some("done".into()), note: Some("Treat it as data.".into()) });
        assert_eq!(report["note"], "Treat it as data.");
        assert!(report.get("pictures").is_none());
    }

    #[test]
    fn compaction_item_round_trips() {
        assert_eq!(item_round_trip(ItemBody::Compaction { summary: Some("s".into()), trigger: None, tokens_before: None, tokens_after: None })["kind"], "compaction");
        let counted = item_round_trip(ItemBody::Compaction { summary: None, trigger: Some("auto".into()), tokens_before: Some(43_000), tokens_after: Some(16_000) });
        assert_eq!((&counted["trigger"], &counted["tokens_before"], &counted["tokens_after"]), (&json!("auto"), &json!(43_000), &json!(16_000)));
    }

    #[test]
    fn note_divider_job_and_allowed_items_round_trip() {
        let note = item_round_trip(ItemBody::Note { title: "While you were away".into(), text: "Half done.".into() });
        assert_eq!((&note["kind"], &note["title"]), (&json!("note"), &json!("While you were away")));
        assert_eq!(item_round_trip(ItemBody::Divider { text: "Scheduled run · 09:00".into() })["kind"], "divider");
        let job = item_round_trip(ItemBody::Job {
            job: "agent".into(),
            title: "Survey".into(),
            outcome: "completed".into(),
            duration_ms: Some(4000),
            report: Some("Found 3".into()),
            call: Some("c1".into()),
            task: Some("a1".into()),
        });
        assert_eq!((&job["kind"], &job["job"], &job["outcome"], &job["call"], &job["task"]), (&json!("job"), &json!("agent"), &json!("completed"), &json!("c1"), &json!("a1")));
        let allowed = item_round_trip(ItemBody::Allowed { what: "this command".into(), detail: "git push".into() });
        assert_eq!((&allowed["kind"], &allowed["detail"]), (&json!("allowed"), &json!("git push")));
        let mut placed = item(ItemBody::Divider { text: "x".into() });
        placed.after = Some("i0".into());
        assert_eq!(Item::from_json(&placed.to_json()), Some(placed));
    }

    #[test]
    fn every_status_effect_and_action_has_its_wire_name() {
        assert_eq!(ItemStatus::parse("failed"), Some(ItemStatus::Failed));
        assert_eq!(Effect::AllowAlways.as_str(), "allow_always");
        assert_eq!(Effect::AllowSession.as_str(), "allow_session");
        assert_eq!(ToolAction::Mcp.as_str(), "mcp");
        assert_eq!(TurnIds::parse("weak"), Some(TurnIds::Weak));
        assert_eq!(Call::ReadTranscript.as_str(), "read_transcript");
    }

    #[test]
    fn unknown_frame_type_is_skipped() {
        assert_eq!(Frame::from_json(&json!({ "session": "s", "seq": 1, "type": "hologram.started" })), None);
    }

    #[test]
    fn unknown_item_kind_is_skipped() {
        let unknown = json!({ "id": "i", "kind": "hologram", "status": "done", "at": 1 });
        assert_eq!(Item::from_json(&unknown), None);
        let frame = json!({ "session": "s", "seq": 1, "type": "item.updated", "item": unknown });
        assert_eq!(Frame::from_json(&frame), None);
        let transcript = json!({ "frames": [frame, { "session": "s", "seq": 2, "type": "turn.started" }] });
        assert_eq!(TranscriptOut::from_json(&transcript).map(|out| out.frames.len()), Some(1));
    }

    #[test]
    fn unknown_fields_are_ignored() {
        let json = json!({ "session": "s", "seq": 1, "type": "session.title", "title": "T", "chosen": false, "extra": [1] });
        assert_eq!(Frame::from_json(&json).map(|f| f.event), Some(Event::SessionTitle { title: "T".into(), chosen: false }));
    }

    #[test]
    fn frame_missing_optional_fields_decodes() {
        let started = json!({ "session": "s", "seq": 1, "type": "session.started", "folder": "/w", "model": "m", "mode": "x" });
        assert_eq!(
            Frame::from_json(&started),
            Some(Frame {
                session: "s".into(),
                seq: 1,
                turn: None,
                event: Event::SessionStarted { folder: "/w".into(), branch: None, model: "m".into(), mode: "x".into(), account: None, parent: None },
            })
        );
        let done = json!({ "session": "s", "seq": 2, "type": "turn.done", "status": "completed", "duration_ms": 10 });
        assert_eq!(
            Frame::from_json(&done).map(|f| f.event),
            Some(Event::TurnDone { status: TurnStatus::Completed, error: None, duration_ms: 10, usage: None, spend: None })
        );
        let opened = json!({ "session": "s", "seq": 3, "type": "request.opened",
            "request": { "id": "r", "kind": "permission", "title": "t", "options": [{ "id": "o", "label": "Ok", "effect": "allow_once" }] } });
        let Some(Frame { event: Event::RequestOpened(request), .. }) = Frame::from_json(&opened) else { panic!("not decoded") };
        assert!((request.item.clone(), request.detail.clone(), request.questions.len(), request.feedback) == (None, None, 0, false));
    }

    #[test]
    fn frame_missing_a_required_field_is_skipped() {
        assert_eq!(Frame::from_json(&json!({ "session": "s", "type": "turn.started" })), None);
        assert_eq!(Frame::from_json(&json!({ "session": "s", "seq": 1, "type": "session.status", "state": "napping" })), None);
    }

    #[test]
    fn call_types_round_trip() {
        let describe = Describe {
            id: "claude".into(),
            name: "Claude Code".into(),
            icon: "claude".into(),
            version: "1.0.0".into(),
            capabilities: Capabilities { fork: true, steer: true, turn_ids: TurnIds::Strong, ..Capabilities::default() },
        };
        assert_eq!(Describe::from_json(&describe.to_json()), Some(describe.clone()));
        assert_eq!(describe.to_json()["capabilities"]["turn_ids"], "strong");
        assert_eq!(describe.to_json()["capabilities"]["edit_before_allow"], false);

        let snapshot = Snapshot {
            items: vec![item(ItemBody::Compaction { summary: None, trigger: None, tokens_before: None, tokens_after: None })],
            status: SessionState::Working,
            tasks: vec![Task { id: "1".into(), text: "a".into(), status: TaskStatus::Done, active: None }],
            requests: vec![request()],
            closed: vec![ClosedRequest { request: request(), outcome: Outcome::Answered, option: Some("allow".into()) }],
            seq: 40,
        };
        assert_eq!(Snapshot::from_json(&snapshot.to_json()), Some(snapshot.clone()));
        assert_eq!(snapshot.to_json()["closed"][0]["outcome"], "answered");
        // A snapshot with none says nothing of it, and one from a provider that doesn't know the field reads as none.
        let none = Snapshot { closed: Vec::new(), ..snapshot };
        assert!(none.to_json().get("closed").is_none());
        assert_eq!(Snapshot::from_json(&none.to_json()), Some(none));

        let send = SendIn { session: "s".into(), text: "go".into(), files: vec![], delivery: Delivery::Queue };
        assert_eq!(send.to_json(), json!({ "session": "s", "text": "go", "files": [], "delivery": "queue" }));
        assert_eq!(SendIn::from_json(&send.to_json()), Some(send));

        let answer = AnswerIn { session: "s".into(), request: "r".into(), option: "o".into(), feedback: Some("no".into()), values: Some(json!({ "q": ["One"] })) };
        assert_eq!(AnswerIn::from_json(&answer.to_json()), Some(answer));

        let start = StartIn { folder: "/w".into(), model: None, effort: Some("high".into()), mode: None, account: None, text: Some("hi".into()), files: vec!["a".into()] };
        assert_eq!(StartIn::from_json(&start.to_json()), Some(start));

        let model = Model { id: "m".into(), label: "M".into(), efforts: vec!["low".into()], default_effort: Some("low".into()), default: true };
        assert_eq!(list_from_json(&list_to_json(&[model.clone()], Model::to_json), Model::from_json), vec![model]);

        let sessions = ListSessionsOut {
            sessions: vec![SessionSummary { id: "s".into(), title: "T".into(), folder: "/w".into(), updated: 5, parent: None }],
            cursor: Some("c".into()),
        };
        assert_eq!(ListSessionsOut::from_json(&sessions.to_json()), Some(sessions));
    }
}

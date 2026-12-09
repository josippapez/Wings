//! Parity: each recorded stream fed to `Session`, as the chat hears it, and the `wings.session.v1` frames it tells its
//! conversation (`frames.rs` and `rows.rs`), sent through their JSON to a neutral `Conversation`, compared after every
//! line by what the view draws from each: the rows in order, the open requests, the checklist, usage, and whether a turn
//! runs. The two hold the same, or the test says where they differ.

use wings_plugin::session_provider::{Frame, ItemBody, ItemStatus, NoticeLevel, TurnStatus};

use super::*;
use crate::conversation::{Conversation, Entry};

/// A row of the conversation as the view draws it.
#[derive(Clone, Debug, PartialEq)]
enum Row {
    User { text: String, pictures: usize },
    /// `live` while it is still being written.
    Assistant { text: String, live: bool },
    Reasoning { text: String, ms: u64 },
    Pictures(usize),
    Tool { id: String, name: String, title: String, status: &'static str, output: Option<String>, pictures: usize },
    Shell { title: String, output: Option<String> },
    Report { from: String, name: String, text: String, note: Option<String> },
    Error(String),
    Notice(String),
    Stopped,
    /// A turn's end with its time. What it spent isn't compared: the contract's `tokens` is one number.
    Worked(u64),
    Divider(String),
    Note(String, String),
    Finished(String),
    Allowed(String, String),
    Plan(String),
    FileChange(usize),
}

/// An open request: its id, kind and title. Where its card goes isn't compared: the session draws it in the rows where
/// it was asked, a request names the call it is about.
#[derive(Clone, Debug, PartialEq)]
struct Asking(String, &'static str, String);

/// A checklist entry: id, text, state, and what it reads as while it runs when that isn't its text.
#[derive(Clone, Debug, PartialEq)]
struct Todo(String, String, &'static str, Option<String>);

#[derive(Debug, PartialEq)]
struct View {
    rows: Vec<Row>,
    requests: Vec<Asking>,
    tasks: Vec<Todo>,
    /// (label, percent, resets at ms), by label.
    limits: Vec<(String, u64, Option<u64>)>,
    context: Option<(u64, u64)>,
    cost: Option<f64>,
    working: bool,
}

fn of_session(s: &Session) -> View {
    let mut rows: Vec<Row> = s
        .items
        .iter()
        .filter_map(|item| {
            Some(match item {
                Item::User(text) => Row::User { text: text.clone(), pictures: 0 },
                Item::UserImages(text, pictures) => Row::User { text: text.clone(), pictures: pictures.len() },
                Item::Text(text) => Row::Assistant { text: text.clone(), live: false },
                Item::Images(pictures) => Row::Pictures(pictures.len()),
                Item::Tool(tool) => Row::Tool {
                    id: tool.id.clone(),
                    name: tool.name.clone(),
                    title: tool.summary.clone(),
                    status: match &tool.output {
                        None if s.interrupted.contains(&tool.id) => "stopped",
                        None => "running",
                        Some((_, false)) => "done",
                        Some((_, true)) => "failed",
                    },
                    output: tool.output.as_ref().map(|(output, _)| output.clone()),
                    pictures: tool.images.len(),
                },
                // A card in the conversation, compared as an open request.
                Item::Ask(_) => return None,
                Item::Error(text) => Row::Error(text.clone()),
                Item::Shell(tool) => Row::Shell { title: tool.summary.clone(), output: tool.output.as_ref().map(|(output, _)| output.clone()) },
                Item::Stopped => Row::Stopped,
                Item::Note(title, text) => Row::Note(title.clone(), text.clone()),
                Item::Finished(done) => Row::Finished(done.title()),
                Item::Worked(ms, _) => Row::Worked(*ms),
                Item::Divider(text) => Row::Divider(text.clone()),
                Item::Notice(text) => Row::Notice(text.clone()),
                Item::Allowed(what, said) => Row::Allowed(what.clone(), said.clone()),
                Item::Thought(text, ms) => Row::Reasoning { text: text.clone(), ms: *ms },
                Item::Report(report) => Row::Report { from: report.from.clone(), name: report.name.clone(), text: report.text.clone(), note: report.note.clone() },
            })
        })
        .collect();
    if !s.live.is_empty() {
        rows.push(Row::Assistant { text: s.live.clone(), live: true });
    }
    let asks = s.items.iter().filter_map(|item| match item {
        Item::Ask(ask) if ask.answer.is_none() => {
            // The card's heading, as `view.rs` drew it from the session.
            let (kind, title) = match ask.tool.as_str() {
                "AskUserQuestion" => ("question", "Claude has a question".to_owned()),
                "ExitPlanMode" => ("plan", "Claude's plan".to_owned()),
                _ => ("permission", super::frames::ask_title(&ask.tool, &ask.input)),
            };
            Some(Asking(ask.request.clone(), kind, title))
        }
        _ => None,
    });
    let forms = s.ops.elicitations.iter().map(|asked| Asking(asked.request.clone(), "form", format!("Request from {}", asked.server)));
    let mut limits: Vec<_> = s.limits.iter().map(|(label, used, resets)| (label.to_string(), *used, resets.map(|at| at as u64))).collect();
    limits.sort();
    View {
        rows,
        requests: asks.chain(forms).collect(),
        tasks: s
            .todos
            .iter()
            .map(|todo| {
                let status = match todo.progress {
                    Progress::Pending => "pending",
                    Progress::Active => "running",
                    Progress::Done => "done",
                };
                Todo(todo.id.clone(), todo.text.clone(), status, Some(todo.active.clone()).filter(|active| *active != todo.text))
            })
            .collect(),
        limits,
        context: s.context,
        cost: Some(s.cost).filter(|cost| *cost > 0.0),
        working: s.working,
    }
}

fn of_conversation(c: &Conversation) -> View {
    let rows = c
        .entries
        .iter()
        .filter_map(|entry| {
            Some(match entry {
                Entry::Item(item) => match &item.body {
                    ItemBody::UserMessage { text, from: Some(from), .. } => Row::Note(from.clone(), text.clone()),
                    ItemBody::UserMessage { text, .. } => Row::User { text: text.clone(), pictures: item.pictures.len() },
                    ItemBody::AssistantMessage { text, .. } if text.is_empty() && !item.pictures.is_empty() => Row::Pictures(item.pictures.len()),
                    ItemBody::AssistantMessage { text, .. } => Row::Assistant { text: text.clone(), live: matches!(item.status, ItemStatus::Pending | ItemStatus::Running) },
                    ItemBody::Reasoning { text, duration_ms, .. } => Row::Reasoning { text: cut(text.as_deref().unwrap_or_default(), OUTPUT_KEPT), ms: duration_ms.unwrap_or(0) },
                    ItemBody::Tool { title, output, by_person: true, .. } => Row::Shell { title: title.clone(), output: output.clone() },
                    ItemBody::Tool { name, title, output, .. } => Row::Tool {
                        id: item.id.clone(),
                        name: name.clone(),
                        title: title.clone(),
                        status: match item.status {
                            ItemStatus::Pending | ItemStatus::Running => "running",
                            status => status.as_str(),
                        },
                        output: output.clone(),
                        pictures: item.pictures.len(),
                    },
                    ItemBody::Subagent { name, session, summary, note } => Row::Report { from: session.clone(), name: name.clone(), text: summary.clone().unwrap_or_default(), note: note.clone() },
                    ItemBody::FileChange { changes } => Row::FileChange(changes.len()),
                    ItemBody::Plan { markdown } => Row::Plan(markdown.clone()),
                    ItemBody::Compaction { trigger, tokens_before, tokens_after, .. } => Row::Divider(crate::notices::compacted(trigger.as_deref(), *tokens_before, *tokens_after)),
                    ItemBody::Note { title, text } => Row::Note(title.clone(), text.clone()),
                    ItemBody::Divider { text } => Row::Divider(text.clone()),
                    ItemBody::Job { job, title, outcome, .. } => {
                        let kind = match job.as_str() {
                            "agent" => "Agent",
                            "command" => "Command",
                            "monitor" => "Monitor",
                            _ => "Task",
                        };
                        Row::Finished(Finished { task: String::new(), call: String::new(), kind, description: title.clone(), status: outcome.clone(), took: None, report: String::new() }.title())
                    }
                    ItemBody::Allowed { what, detail } => Row::Allowed(what.clone(), detail.clone()),
                },
                Entry::Notice { level: NoticeLevel::Error, text, .. } => Row::Error(text.clone()),
                Entry::Notice { text, .. } => Row::Notice(text.clone()),
                Entry::TurnEnded { status: TurnStatus::Failed, error, .. } => Row::Error(error.clone().unwrap_or_default()),
                Entry::TurnEnded { status: TurnStatus::Interrupted, .. } => Row::Stopped,
                Entry::TurnEnded { duration_ms, .. } => return (*duration_ms > 0).then_some(Row::Worked(*duration_ms)),
            })
        })
        .collect();
    let mut limits: Vec<_> = c.usage.limits.iter().map(|limit| (limit.label.clone(), limit.used.round() as u64, limit.resets_at)).collect();
    limits.sort();
    View {
        rows,
        requests: c.requests.iter().map(|request| Asking(request.id.clone(), request.kind.as_str(), request.title.clone())).collect(),
        tasks: c.tasks.iter().map(|task| Todo(task.id.clone(), task.text.clone(), task.status.as_str(), task.active.clone().filter(|active| *active != task.text))).collect(),
        limits,
        context: c.usage.context.map(|context| (context.used, context.window)),
        cost: c.usage.cost,
        working: c.working(),
    }
}

/// What is in `a` (the session's) or `b` (the conversation's) and not the other, in order, by their longest common run.
fn differ<T: PartialEq + std::fmt::Debug>(what: &str, a: &[T], b: &[T]) -> Vec<String> {
    let mut common = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            common[i][j] = if a[i] == b[j] { common[i + 1][j + 1] + 1 } else { common[i + 1][j].max(common[i][j + 1]) };
        }
    }
    let (mut i, mut j, mut said) = (0, 0, Vec::new());
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            (i, j) = (i + 1, j + 1);
        } else if j == b.len() || (i < a.len() && common[i + 1][j] >= common[i][j + 1]) {
            said.push(format!("{what} only in session: {:?}", a[i]));
            i += 1;
        } else {
            said.push(format!("{what} only in conversation: {:?}", b[j]));
            j += 1;
        }
    }
    said
}

fn differences(s: &View, c: &View) -> Vec<String> {
    let mut said = differ("row", &s.rows, &c.rows);
    said.extend(differ("request", &s.requests, &c.requests));
    said.extend(differ("task", &s.tasks, &c.tasks));
    said.extend(differ("limit", &s.limits, &c.limits));
    let mut field = |name: &str, a: String, b: String| {
        if a != b {
            said.push(format!("{name}: session {a}, conversation {b}"));
        }
    };
    field("context", format!("{:?}", s.context), format!("{:?}", c.context));
    field("cost", format!("{:?}", s.cost), format!("{:?}", c.cost));
    field("working", s.working.to_string(), c.working.to_string());
    said
}

/// The two sides of one chat: the session the chat keeps, and a conversation made from the frames it told, read back
/// from their JSON.
struct Pair {
    session: Session,
    conversation: Conversation,
    /// How many of the session's frames the conversation has.
    read: usize,
    step: usize,
    /// Each difference once, from the step it first showed.
    seen: Vec<String>,
    said: Vec<String>,
}

impl Pair {
    fn new() -> Self {
        Self { session: Session::default(), conversation: Conversation::default(), read: 0, step: 0, seen: Vec::new(), said: Vec::new() }
    }

    fn hear(&mut self, line: &Value) {
        self.session.hear(line);
        self.compare();
    }

    fn compare(&mut self) {
        self.step += 1;
        for frame in &self.session.told[self.read..] {
            // As a chat in another plugin would get it: through its JSON.
            self.conversation.frame(Frame::from_json(&frame.to_json()).expect("a frame reads back"));
        }
        self.read = self.session.told.len();
        assert_eq!(of_conversation(&self.session.conversation), of_conversation(&self.conversation), "line {}: the session's own conversation", self.step);
        let session_requests = of_session(&self.session).requests;
        let mut waiting: Vec<&str> = session_requests.iter().map(|Asking(id, ..)| id.as_str()).collect();
        let mut open: Vec<&str> = self.conversation.requests.iter().map(|request| request.id.as_str()).collect();
        (waiting.sort(), open.sort());
        assert_eq!(waiting, open, "line {}: the cards waiting and the requests open", self.step);
        for difference in differences(&of_session(&self.session), &of_conversation(&self.conversation)) {
            if !self.seen.contains(&difference) {
                self.said.push(format!("line {}: {difference}", self.step));
                self.seen.push(difference);
            }
        }
    }

    fn expect(&self, fixture: &str) {
        assert!(self.said.is_empty(), "{fixture}: the session and its conversation differ:\n{:#?}", self.said);
    }
}

fn feed(stream: &str) -> Pair {
    let mut pair = Pair::new();
    for line in stream.lines().filter(|line| !line.trim().is_empty()) {
        pair.hear(&serde_json::from_str(line).unwrap());
    }
    pair
}

macro_rules! parity {
    ($($name:ident)*) => {$(
        #[test]
        fn $name() {
            feed(include_str!(concat!("../../../../claude-code/parse/tests/", stringify!($name), ".jsonl"))).expect(stringify!($name));
        }
    )*};
}

parity! {
    turn
    image_turn
    handback
    failed_command
    plugins
    setup
    notices
    mods_probe
    replies
}

#[test]
fn usage() {
    feed(include_str!("../../../../claude-code/parse/tests/usage.json")).expect("usage");
}

/// What the recordings hold none of: a message sent from the chat, the checklist, a call that asks first, and a turn you
/// stop.
#[test]
fn asking_a_checklist_and_a_stopped_turn() {
    let call = |id: &str, name: &str, input: Value| json!({ "type": "assistant", "message": { "id": format!("m-{id}"), "content": [{ "type": "tool_use", "id": id, "name": name, "input": input }] } });
    let mut pair = Pair::new();
    pair.session.send("count to 400", &[], 1, 1);
    pair.compare();
    for line in [
        json!({ "type": "system", "subtype": "status", "status": "requesting" }),
        call("c1", "TodoWrite", json!({ "todos": [{ "content": "Read", "activeForm": "Reading", "status": "completed" }, { "content": "Fix", "activeForm": "Fixing", "status": "in_progress" }] })),
        call("c2", "TaskCreate", json!({ "subject": "Test" })),
        json!({ "type": "user", "uuid": "u-c2", "message": { "content": [{ "type": "tool_result", "tool_use_id": "c2", "content": "Task #3 created successfully: Test" }] } }),
        call("c3", "Bash", json!({ "command": "rm -rf build" })),
        json!({ "type": "control_request", "request_id": "r1", "request": { "subtype": "can_use_tool", "tool_name": "Bash", "tool_use_id": "c3", "input": { "command": "rm -rf build" }, "permission_suggestions": [] } }),
    ] {
        pair.hear(&line);
    }
    pair.session.interrupt(2);
    pair.compare();
    for line in [
        json!({ "type": "control_cancel_request", "request_id": "r1" }),
        json!({ "type": "user", "message": { "role": "user", "content": [{ "type": "text", "text": "[Request interrupted by user]" }] } }),
        json!({ "type": "result", "subtype": "error_during_execution", "is_error": true, "errors": ["[ede_diagnostic] result_type=user last_content_type=n/a stop_reason=null"] }),
    ] {
        pair.hear(&line);
    }
    pair.expect("asking_a_checklist_and_a_stopped_turn");
}

/// `/clear` empties the checklist, with a task's "while running" wording and one TaskCreate made, on both sides.
#[test]
fn a_clear_empties_the_checklist() {
    let call = |id: &str, name: &str, input: Value| json!({ "type": "assistant", "message": { "id": format!("m-{id}"), "content": [{ "type": "tool_use", "id": id, "name": name, "input": input }] } });
    let mut pair = Pair::new();
    for line in [
        call("c1", "TodoWrite", json!({ "todos": [{ "content": "Fix", "activeForm": "Fixing", "status": "in_progress" }] })),
        call("c2", "TaskCreate", json!({ "subject": "Test", "activeForm": "Testing" })),
        json!({ "type": "user", "uuid": "u-c2", "message": { "content": [{ "type": "tool_result", "tool_use_id": "c2", "content": "Task #2 created successfully: Test" }] } }),
        call("c3", "TaskUpdate", json!({ "taskId": "2", "status": "in_progress", "activeForm": "Testing it" })),
    ] {
        pair.hear(&line);
    }
    assert_eq!(of_conversation(&pair.conversation).tasks, vec![Todo("1".into(), "Fix".into(), "running", Some("Fixing".into())), Todo("2".into(), "Test".into(), "running", Some("Testing it".into()))]);
    pair.hear(&json!({ "type": "conversation_reset", "new_conversation_id": "s2" }));
    assert!(pair.conversation.tasks.is_empty());
    pair.expect("a_clear_empties_the_checklist");
}

/// Every kind of row the session makes of its own, beside the messages the frames make, in one stream: a note and the line
/// where a task ended in one message with your words, a `!` command and what it printed, an action you allowed, a notice
/// under the call it is about, a round a schedule started, a background command's end, a compaction, errors of the
/// chat's, a rewind and a fresh start. The conversation holds each in its place, and holds no more after the cuts.
#[test]
fn every_row_the_session_makes_is_in_its_place() {
    let call = |id: &str, name: &str, input: Value| json!({ "type": "assistant", "message": { "id": format!("m-{id}"), "content": [{ "type": "tool_use", "id": id, "name": name, "input": input }] } });
    let user = |uuid: &str, texts: &[&str]| {
        let content: Vec<Value> = texts.iter().map(|text| json!({ "type": "text", "text": text })).collect();
        json!({ "type": "user", "uuid": uuid, "message": { "role": "user", "content": content } })
    };
    let mut pair = Pair::new();
    pair.session.now = 1_795_000_000_000;
    for line in [
        user("u1", &["<task-notification><task-id>a1</task-id><tool-use-id>c0</tool-use-id><status>completed</status><summary>Agent \"Survey\" finished</summary><result>Found 3</result></task-notification>", "Go on"]),
        user("u2", &["<system-reminder>The build is red</system-reminder>", "Fix it"]),
        user("u3", &["<bash-input>ls</bash-input>"]),
        user("u4", &["<bash-stdout>a.rs</bash-stdout><bash-stderr></bash-stderr>"]),
        user("u5", &["Auto mode blocked this command:\n\n```\ngit push\n```\n\nI meant it and approve it: go ahead and retry it."]),
        call("c1", "Bash", json!({ "command": "rm -rf build" })),
        json!({ "type": "system", "subtype": "permission_denied", "tool_name": "Bash", "tool_use_id": "c1", "decision_reason_type": "classifier", "decision_reason": "It deletes files" }),
        json!({ "type": "assistant", "message": { "id": "m-r1", "content": [{ "type": "text", "text": "Done." }] } }),
        // A round a schedule started, in a turn: no frame says a round runs before its turn does.
        json!({ "type": "system", "subtype": "status", "status": "requesting" }),
        json!({ "type": "command_lifecycle", "command_uuid": "l1", "state": "started", "wakeup_source": "cron" }),
        json!({ "type": "command_lifecycle", "command_uuid": "l1", "state": "completed" }),
        json!({ "type": "result", "subtype": "success", "is_error": false, "duration_ms": 1200, "result": "Done.", "usage": { "input_tokens": 3, "output_tokens": 40 } }),
        json!({ "type": "system", "subtype": "background_tasks_changed", "tasks": [{ "task_id": "b1", "task_type": "local_bash", "description": "Run the tests" }] }),
        json!({ "type": "system", "subtype": "task_notification", "task_id": "b1", "tool_use_id": "toolu_b1", "status": "completed", "summary": "Background command \"Run the tests\" completed (exit code 0)" }),
        json!({ "type": "system", "subtype": "compact_boundary", "compact_metadata": { "trigger": "auto", "pre_tokens": 120_000, "post_tokens": 18_000 } }),
        json!({ "type": "system", "subtype": "api_retry", "attempt": 1, "retry_delay_ms": 500 }),
        json!({ "type": "system", "subtype": "informational", "content": "Reminder: lunch" }),
    ] {
        pair.hear(&line);
    }
    pair.session.say(Item::Error("Couldn't attach pictures: too big".into()));
    pair.compare();
    // One of yours that a rewind dropped, and the rows after it, go from both.
    pair.hear(&json!({ "type": "user", "uuid": "u6", "parentUuid": "p5", "message": { "role": "user", "content": "Try another way" } }));
    pair.hear(&json!({ "type": "assistant", "message": { "id": "m-r2", "content": [{ "type": "text", "text": "Trying." }] } }));
    pair.hear(&json!({ "type": "user", "uuid": "u7", "parentUuid": "p5", "message": { "role": "user", "content": "Never mind" } }));
    let kinds: Vec<Row> = of_session(&pair.session).rows;
    for kind in ["Note", "Finished", "Shell", "Allowed", "Notice", "Divider", "Error", "Worked"] {
        assert!(kinds.iter().any(|row| format!("{row:?}").starts_with(kind)), "no {kind} row in {kinds:#?}");
    }
    assert!(!kinds.contains(&Row::User { text: "Try another way".into(), pictures: 0 }), "{kinds:#?}");
    pair.hear(&json!({ "type": "conversation_reset", "new_conversation_id": "s2" }));
    assert!(pair.conversation.entries.is_empty(), "{:#?}", pair.conversation.entries);
    pair.expect("every_row_the_session_makes_is_in_its_place");
}

/// A call the session tells again (its row changed) keeps the input the conversation has of it, and the view's model of
/// the call, made from the entry, follows the change.
#[test]
fn a_call_told_again_keeps_its_input_and_its_drawn_row_follows() {
    let mut session = Session::default();
    session.take_in(&json!({ "type": "assistant", "message": { "id": "m1", "content": [{ "type": "tool_use", "id": "t1", "name": "Bash", "input": { "command": "make build" } }] } }));
    let at = session.items.iter().position(|item| matches!(item, Item::Tool(_))).unwrap();
    if let Item::Tool(tool) = &mut session.items[at] {
        tool.output = Some(("built".into(), false));
    }
    session.said_again(at);
    let input = session.conversation.item("t1").map(|item| match &item.body {
        wings_plugin::session_provider::ItemBody::Tool { input, .. } => input.clone(),
        _ => Value::Null,
    });
    assert_eq!(input, Some(json!({ "command": "make build" })));
    let Item::Tool(tool) = &session.items[at] else { unreachable!() };
    let Some(crate::session::Row::Call(drawn)) = session.row_at(at) else { panic!("no call drawn at {at}") };
    assert_eq!(drawn, tool, "drawn from the entry, as the session has it");
    assert!(!std::ptr::eq(drawn, tool));
}

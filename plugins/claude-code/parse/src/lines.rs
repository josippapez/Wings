//! Reading the lines `claude -p --output-format stream-json` prints, and the entries of a transcript, into `Event`s
//! (`event.rs`): what each kind of line says that a chat or a provider acts on, in the order it takes them.

use std::borrow::Cow;

use serde_json::Value;
use wings_plugin::format::parse_time;

use crate::{
    Check, LIMITS, Model, RELOAD, RENAME, UNNAMED, commands, texts, unwrapped, INITIALIZE, MODELS, USAGE, CONTEXT, USAGE_VIEW, CONTEXT_VIEW, REWIND_CHECK, REWIND_FILES, REWIND_CONVERSATION,
    ask::{caution, reason},
    dialogs::{AutoFallback, Consent},
    elicitation::Elicitation,
    event::{Block, Event, LiveTask, Permission, Revert, Window},
    images,
    said::{local_failure, printed, sent_by, unmarked},
    signature,
    spend::{AgentProgress, bills_per_token},
    usage::{ContextDetail, Usage},
};

/// Where the agent's message is that its blocks belong to, for their items' ids. Claude Code prints each block of a
/// message as a line of its own (all with the message's id, live and in a transcript alike), so a block's index is how
/// many blocks of its message came before it, on any line.
#[derive(Debug, Default)]
pub struct Blocks {
    /// The message whose blocks come now: its id, else its line's uuid.
    message: String,
    /// How many of its blocks came so far.
    seen: usize,
    /// Messages that named neither, which only lines written by hand are.
    unnamed: u64,
}

impl Blocks {
    /// An agent's message's line came: `id` its message id, else `uuid` its line's. A new message counts from 0.
    fn message(&mut self, id: Option<&str>, uuid: Option<&str>) {
        let message = match id.or(uuid) {
            Some(named) => named.to_owned(),
            None => {
                self.unnamed += 1;
                format!("#{}", self.unnamed)
            }
        };
        if message != self.message {
            (self.message, self.seen) = (message, 0);
        }
    }

    /// The item id of the message's next block: `<message>/<index>`.
    fn next(&mut self) -> String {
        self.seen += 1;
        format!("{}/{}", self.message, self.seen - 1)
    }
}

/// The events in one line Claude Code printed, or one transcript entry: what its kinds that an `Event` stands for say, in
/// the order the chat takes them, else the line itself. `blocks` is where the agent's message is, read on.
pub fn events<'a>(line: &'a Value, blocks: &mut Blocks) -> Vec<Event<'a>> {
    let text = |key: &str| line[key].as_str().unwrap_or_default().to_owned();
    let subtype = line["subtype"].as_str().unwrap_or_default();
    match (line["type"].as_str().unwrap_or_default(), subtype) {
        // The session's name as Claude Code keeps it in the transcript, as Wings' session lists name it.
        ("custom-title", _) => line["customTitle"].as_str().map(str::trim).filter(|title| !title.is_empty()).map(|text| Event::Title { text: text.to_owned(), chosen: true }).into_iter().collect(),
        ("ai-title", _) => line["aiTitle"].as_str().map(str::trim).filter(|title| !title.is_empty()).map(|text| Event::Title { text: text.to_owned(), chosen: false }).into_iter().collect(),
        ("system", "init") => vec![Event::Started {
            id: line["session_id"].as_str().map(str::to_owned),
            model: line["model"].as_str().map(str::to_owned),
            mode: line["permissionMode"].as_str().map(str::to_owned),
            // Only an API key bills per token: a claude.ai login is "none", as is a cloud provider.
            per_token: line["apiKeySource"].as_str().is_some_and(bills_per_token),
            effort_rewrites_cache: line["per_turn_effort_active"].as_bool().map(|active| !active),
        }],
        // A /loop's or a scheduled task's round starts with no message of yours: only `wakeup_source` says so.
        ("command_lifecycle", _) => vec![Event::Lifecycle { uuid: text("command_uuid"), state: text("state"), scheduled: line["wakeup_source"].is_string() }],
        ("system", "thinking_tokens") => vec![Event::Thinking { tokens: line["estimated_tokens"].as_u64().unwrap_or(0) }],
        ("system", "session_state_changed") => vec![Event::State(text("state"))],
        ("system", "background_tasks_changed") => {
            let live = line["tasks"].as_array().into_iter().flatten().filter_map(|entry| {
                let text = |key: &str| entry[key].as_str().unwrap_or_default().to_owned();
                Some(LiveTask { id: entry["task_id"].as_str()?.to_owned(), kind: text("task_type"), description: text("description"), started: entry["start_time"].as_u64(), ambient: entry["ambient"] == true })
            });
            vec![Event::Tasks(live.collect())]
        }
        // Claude Code says how much is used when that changes, as when you hit a limit. The chat itself only asks when you
        // send something, so without this it showed what was used at your last message.
        ("rate_limit_event", _) => {
            let windows = &line["rate_limit_info"]["unifiedWindows"];
            let used = LIMITS.iter().filter_map(|(label, key)| Some(Window { label, used: windows[*key]["utilization"].as_f64()? * 100.0, resets: windows[*key]["resetsAt"].as_f64().map(|at| at * 1000.0) }));
            vec![Event::Limits(used.collect())]
        }
        // It comes after the turn's result, and goes once anything else starts.
        ("prompt_suggestion", _) => vec![Event::Suggestion(line["suggestion"].as_str().filter(|text| !text.trim().is_empty()).map(str::to_owned))],
        // Claude Code no longer needs the answer: the turn was stopped, or another client answered.
        ("control_cancel_request", _) => line["request_id"].as_str().map(|id| Event::Cancelled { request: id.to_owned() }).into_iter().collect(),
        ("control_request", _) if line["request"]["subtype"] == "can_use_tool" => {
            let request = &line["request"];
            vec![Event::Permission(Permission {
                request: text("request_id"),
                call: request["tool_use_id"].as_str().map(str::to_owned),
                agent: request["agent_id"].as_str().map(str::to_owned),
                tool: request["tool_name"].as_str().unwrap_or("a tool").to_owned(),
                input: request["input"].clone(),
                // Claude Code says when a rule for this ask would be broader than the ask itself. One for `wings run` always is:
                // it would allow every command on every computer you added.
                rules: if request["suppress_always_allow_rule"] == true || request["input"]["command"].as_str().is_some_and(crate::runs_elsewhere) { Vec::new() } else { request["permission_suggestions"].as_array().cloned().unwrap_or_default() },
                reason: reason(request),
                caution: caution(request),
                waits: request["non_blocking"] != true,
            })]
        }
        // An MCP server asks you for details or to open a link, and Claude Code waits for the answer.
        ("control_request", _) if line["request"]["subtype"] == "elicitation" => Elicitation::parse(line).map(Event::Elicitation).into_iter().collect(),
        // A refusal Claude Code can try again on another model asks what to do: retry, edit the message or give up.
        // A model on usage credits, or auto mode's billed classifier: the other kinds the chat declares.
        ("control_request", _) if line["request"]["subtype"] == "request_user_dialog" => match crate::refusal::Refusal::parse(line) {
            Some(asked) => vec![Event::Refusal(asked)],
            None => match (Consent::parse(line), AutoFallback::parse(line)) {
                (Some(asked), _) => vec![Event::Consent(asked)],
                (None, Some(asked)) => vec![Event::Fallback(asked)],
                (None, None) => Vec::new(),
            },
        },
        _ => message(line, blocks),
    }
}

/// The events in a line of the conversation itself: messages, their blocks, results, a task's course, the replies to the
/// chat's own requests. A line of any other kind says nothing the chat shows, and has none.
fn message<'a>(line: &'a Value, blocks: &mut Blocks) -> Vec<Event<'a>> {
    let at = || line["timestamp"].as_str().and_then(parse_time);
    let queued = line["attachment"]["type"] == "queued_command";
    let uuid = || line["uuid"].as_str().map(str::to_owned);
    match line["type"].as_str().unwrap_or_default() {
        // A subagent's report to this chat. Claude Code adds it in the session's name (`isMeta` in the transcript), and it
        // is read before the arms that skip such lines.
        "user" if line["origin"]["handback"] == true => handed_back(&line["origin"], at()),
        // The same report when it came while Claude worked: the transcript keeps it as an attachment of that turn.
        "attachment" if queued && line["attachment"]["origin"]["handback"] == true => handed_back(&line["attachment"]["origin"], at()),
        // A message you sent while Claude worked, or a task's notice, as a session read back has it: the transcript
        // keeps it as an attachment of the turn that read it, not as a message. What another agent sent stays out.
        // A prompt that came from somewhere else than you (a peer session, a channel, a scheduled task) is shown with its
        // sender named, in a transcript as an attachment of the turn that read it.
        "attachment" if queued && sent_by(&line["attachment"], &line["attachment"]["prompt"]).is_some() => {
            sent_by(&line["attachment"], &line["attachment"]["prompt"]).map(|(from, said)| Event::Relayed { from, said, uuid: uuid() }).into_iter().collect()
        }
        "attachment" if queued => {
            let queued = &line["attachment"];
            let yours = matches!(queued["origin"]["kind"].as_str(), None | Some("human"));
            // One Wings passed on from another agent is `unclassified`, and the chat shows it as it did when it came.
            let passed_on = queued["origin"]["kind"] == "unclassified";
            match queued["commandMode"].as_str() {
                Some("prompt") if yours || passed_on => vec![Event::Attached { content: &queued["prompt"], uuid: uuid() }],
                Some("task-notification") => vec![Event::Attached { content: &queued["prompt"], uuid: uuid() }],
                _ => Vec::new(),
            }
        }
        "user" if sent_by(line, &line["message"]["content"]).is_some() => sent_by(line, &line["message"]["content"]).map(|(from, said)| Event::Relayed { from, said, uuid: uuid() }).into_iter().collect(),
        // A slash command and what it printed, as a transcript keeps them: the stream prints the output as a reply.
        "system" if line["subtype"] == "local_command" => {
            let content = &line["content"];
            if content.as_str().is_some_and(|said| said.trim_start().starts_with("<local-command-stdout>")) {
                content.as_str().and_then(printed).map(|text| Event::Said { item: uuid().unwrap_or_default(), text, at: at() }).into_iter().collect()
            } else {
                vec![Event::Attached { content, uuid: uuid() }]
            }
        }
        "system" if line["subtype"] == "task_progress" => vec![Event::TaskProgress { task: line["task_id"].as_str().map(str::to_owned), call: line["tool_use_id"].as_str().map(str::to_owned), progress: agent_progress(line) }],
        "system" if line["subtype"] == "task_started" => vec![Event::TaskStarted { task: line["task_id"].as_str().unwrap_or_default().to_owned(), call: line["tool_use_id"].as_str().map(str::to_owned) }],
        "system" if line["subtype"] == "task_updated" || line["subtype"] == "task_notification" => {
            let task = line["task_id"].as_str();
            let status = line["patch"]["status"].as_str().or(line["status"].as_str()).filter(|status| ["completed", "failed", "stopped", "killed"].contains(status));
            let mut events = Vec::new();
            if let (Some(task), Some(status)) = (task, status) {
                events.push(Event::TaskEnded { task: task.to_owned(), status: status.to_owned() });
            }
            if let (true, Some(task), Some(status)) = (line["subtype"] == "task_notification", task, line["status"].as_str()) {
                events.push(Event::TaskNotice {
                    task: task.to_owned(),
                    status: status.to_owned(),
                    summary: line["summary"].as_str().unwrap_or_default().to_owned(),
                    report: line["summary_is_report"] == true,
                    call: line["tool_use_id"].as_str().map(str::to_owned),
                });
            }
            events
        }
        "control_response" => reply(&line["response"]),
        "stream_event" => stream(&line["event"]),
        // A local command that failed, which Claude Code prints as a message of Claude's of the model `<synthetic>`.
        "assistant" if local_failure(line).is_some() => local_failure(line).map(Event::Failure).into_iter().collect(),
        // An API error, which a transcript keeps as a reply.
        "assistant" if line["isApiErrorMessage"] == true => {
            let said = texts(line["message"]["content"].as_array().map(Vec::as_slice).unwrap_or_default()).join("\n");
            (!said.trim().is_empty()).then(|| Event::Failure(said.trim().to_owned())).into_iter().collect()
        }
        "assistant" => {
            let message = &line["message"];
            let mut events = vec![Event::Assistant { id: message["id"].as_str().map(str::to_owned), model: message["model"].as_str().map(str::to_owned), usage: &message["usage"], at: at() }];
            blocks.message(message["id"].as_str(), line["uuid"].as_str());
            for (index, block) in message["content"].as_array().into_iter().flatten().enumerate() {
                // Every block takes its place in the message, also one the chat doesn't show.
                let item = blocks.next();
                match block["type"].as_str().unwrap_or_default() {
                    // What Claude Code writes itself to close a turn nobody answered.
                    "text" if message["model"] == "<synthetic>" && block["text"] == NOT_ANSWERED => {}
                    "text" => events.push(Event::Said { item, text: block["text"].as_str().unwrap_or_default().trim().to_owned(), at: at() }),
                    "thinking" if narrates(line, index, block) => {
                        events.push(Event::Said { item, text: block["thinking"].as_str().unwrap_or_default().trim().to_owned(), at: at() })
                    }
                    "thinking" => events.push(Event::Thought {
                        item,
                        text: block["thinking"].as_str().unwrap_or_default().trim().to_owned(),
                        took: line["thinking_duration_ms"].as_u64().or(line["thinkingDurationMs"].as_u64()),
                    }),
                    // A call is its own item, by its call id.
                    "tool_use" => events.push(Event::ToolStarted {
                        // A gateway can send a call with no name, which Claude Code answers with an error.
                        name: block["name"].as_str().filter(|name| !name.trim().is_empty()).unwrap_or(UNNAMED).to_owned(),
                        id: block["id"].as_str().unwrap_or_default().to_owned(),
                        input: &block["input"],
                        at: at(),
                    }),
                    "image" => events.push(Event::Pictures { item, pictures: images::of_block(block).into_iter().collect() }),
                    _ => {}
                }
            }
            events
        }
        "last-prompt" if line["rewound"] == true => line["cutUuid"].as_str().map(|uuid| Event::Rewound { uuid: uuid.to_owned() }).into_iter().collect(),
        // Claude Code echoes each message of yours it reads when it runs with `--replay-user-messages`.
        "user" if line["isReplay"] == true => vec![Event::Echo { uuid: line["uuid"].as_str().unwrap_or_default().to_owned(), content: &line["message"]["content"], yours: matches!(line["origin"]["kind"].as_str(), None | Some("human")) }],
        // The summary a compacted conversation goes on from is in your name in a transcript, but isn't yours.
        "user" if line["isCompactSummary"] == true => {
            if line["isSynthetic"] == true { Vec::new() } else { vec![Event::Compacted { uuid: uuid() }] }
        }
        // What Claude Code adds in a turn on its own, like a skill's text once the Skill tool loads it (`isSynthetic` as it
        // prints it, `isMeta` in the transcript), isn't yours to see as a message.
        "user" if (line["isMeta"] != true && line["isSynthetic"] != true) || (line["isMeta"] == true && unmarked(&line["message"]["content"]).is_some()) => {
            let content = match unmarked(&line["message"]["content"]) {
                Some(unmarked) => Cow::Owned(unmarked),
                None => Cow::Borrowed(&line["message"]["content"]),
            };
            // Claude Code prints a tool's structured result as `tool_use_result`, and a transcript keeps it as `toolUseResult`.
            let (result, replayed) = match &line["tool_use_result"] {
                live if live.is_object() => (live, false),
                _ => (&line["toolUseResult"], line["toolUseResult"].is_object()),
            };
            let mut events = vec![Event::UserMessage { content, uuid: line["uuid"].as_str().map(str::to_owned), parent: line["parentUuid"].as_str().map(str::to_owned), result, replayed }];
            for block in line["message"]["content"].as_array().into_iter().flatten().filter(|block| block["type"] == "tool_result") {
                let output = match &block["content"] {
                    Value::String(text) => text.clone(),
                    // ToolSearch answers with the tools it found, by name.
                    Value::Array(parts) => parts.iter().filter_map(|part| part["text"].as_str().or(part["tool_name"].as_str())).collect::<Vec<_>>().join("\n"),
                    _ => String::new(),
                };
                events.push(Event::ToolOutput {
                    id: block["tool_use_id"].as_str().unwrap_or_default().to_owned(),
                    output: unwrapped(&output).into_owned(),
                    // A Read of an image, a screenshot or an MCP tool gives pictures back as image blocks.
                    images: block["content"].as_array().into_iter().flatten().filter(|part| part["type"] == "image").take(images::PER_RESULT).filter_map(images::of_block).collect(),
                    failed: block["is_error"] == true,
                    at: at(),
                });
            }
            events
        }
        "result" => vec![Event::TurnDone {
            failed: !only_declined(line) && (line["is_error"] == true || line["subtype"].as_str().is_some_and(|subtype| subtype != "success")),
            said: line["result"].as_str().map(str::to_owned).or_else(|| line["errors"].as_array().map(|errors| texts(errors).join("\n"))),
            retryable: crate::retry::retryable(line),
            credential_ends: line["credential_expires_at"].as_str().and_then(parse_time),
            answered: line["user_message_uuids"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect(),
            usage: &line["usage"],
            cost_total: line["total_cost_usd"].as_f64(),
            took_ms: line["duration_ms"].as_f64().filter(|_| line["num_turns"] != 0),
        }],
        _ => Vec::new(),
    }
}

/// Whether the `result` line's only error is Claude Code's own diagnostic that the model declined, which it prints when you
/// chose to edit the message. The refusal has its own card and note by then.
fn only_declined(line: &Value) -> bool {
    let errors = texts(line["errors"].as_array().map(Vec::as_slice).unwrap_or_default());
    !errors.is_empty() && errors.iter().all(|error| error.starts_with("[ede_diagnostic]") && error.contains("stop_reason=refusal"))
}

/// The reply Claude Code writes in Claude's name when a turn ends with none.
const NOT_ANSWERED: &str = "No response requested.";

/// Whether the `thinking` block at `index` of `line`'s message holds what Claude said between its calls, not what it
/// thought: the API sends some of those words as a `thinking` block. The stream lists them in `narration_block_indexes`,
/// and a transcript has only the block's signature to tell them by.
fn narrates(line: &Value, index: usize, block: &Value) -> bool {
    let listed = line["narration_block_indexes"].as_array().is_some_and(|listed| listed.iter().any(|at| at.as_u64() == Some(index as u64)));
    listed || block["signature"].as_str().is_some_and(signature::is_narration)
}

/// A subagent's report, as the `origin` of the line that carries it says it. None when it has no text.
fn handed_back(origin: &Value, at: Option<f64>) -> Vec<Event<'_>> {
    let text = origin["handbackReportText"].as_str().map(str::trim).unwrap_or_default();
    if text.is_empty() {
        return Vec::new();
    }
    let text_of = |key: &str| origin[key].as_str().unwrap_or_default().to_owned();
    vec![Event::HandedBack {
        from: text_of("from"),
        name: text_of("name"),
        text: text.to_owned(),
        note: origin["handbackNote"].as_str().map(str::trim).filter(|note| !note.is_empty()).map(str::to_owned),
        call: text_of("handbackToolUseId"),
        at,
    }]
}

/// The events in one of the stream's partial messages (`stream_event`).
fn stream(event: &Value) -> Vec<Event<'_>> {
    match event["type"].as_str().unwrap_or_default() {
        "content_block_start" => {
            let block = &event["content_block"];
            vec![Event::BlockStarted(match block["type"].as_str() {
                Some("tool_use") => Block::Tool(block["name"].as_str().unwrap_or(UNNAMED).to_owned()),
                Some("thinking") => Block::Thinking,
                Some("text") => Block::Text,
                _ => Block::Other,
            })]
        }
        "content_block_stop" => vec![Event::BlockStopped],
        "content_block_delta" if event["delta"]["type"] == "input_json_delta" => vec![Event::ToolInput(event["delta"]["partial_json"].as_str().unwrap_or_default().to_owned())],
        "message_start" => vec![Event::RequestSent { id: event["message"]["id"].as_str().map(str::to_owned), usage: &event["message"]["usage"] }],
        "message_delta" => vec![Event::UsageUpdate(&event["usage"])],
        "content_block_delta" if event["delta"]["type"] == "text_delta" => vec![Event::TextDelta(event["delta"]["text"].as_str().unwrap_or_default().to_owned())],
        _ => Vec::new(),
    }
}

/// How far a subagent has got, from a `task_progress` line.
fn agent_progress(line: &Value) -> AgentProgress {
    let usage = &line["usage"];
    let said = |key: &str| line[key].as_str().map(str::trim).filter(|said| !said.is_empty()).map(str::to_owned);
    AgentProgress {
        tokens: usage["total_tokens"].as_u64().unwrap_or(0),
        tool_uses: usage["tool_uses"].as_u64().unwrap_or(0),
        duration_ms: usage["duration_ms"].as_u64().unwrap_or(0),
        kind: said("subagent_type"),
        last_tool: said("last_tool_name"),
        summary: said("summary"),
    }
}


/// The models an `initialize` answer lists.
fn models(listed: &Value) -> Vec<Model> {
    let text = |value: &Value, key: &str| value[key].as_str().unwrap_or_default().to_owned();
    listed
        .as_array()
        .into_iter()
        .flatten()
        .map(|model| Model {
            value: text(model, "value"),
            name: text(model, "displayName"),
            efforts: model["supportedEffortLevels"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect(),
            resolved: text(model, "resolvedModel"),
            fast: model["supportsFastMode"] == true,
            description: text(model, "description"),
            overflow: model["overflow"] == true,
        })
        .collect()
}

/// What Claude Code's answer to one of the chat's own requests says, by the request it answers: an event where the
/// session format has a kind for it, else `Extension` for the parts that made the request.
fn reply(response: &Value) -> Vec<Event<'_>> {
    let answer = &response["response"];
    let id = response["request_id"].as_str().unwrap_or_default();
    let failed = response["subtype"] == "error";
    let why = || answer["error"].as_str().or(response["error"].as_str()).unwrap_or("Claude Code didn't say why.").to_owned();
    // The windows of a `get_usage` answer's `rate_limits` (percent used, ISO reset time). An answer can come without them:
    // the limits shown stay.
    let windows = |limits: &Value| {
        LIMITS.iter().filter_map(|(label, key)| Some(Window { label, used: limits[*key]["utilization"].as_f64()?, resets: limits[*key]["resets_at"].as_str().and_then(parse_time) })).collect::<Vec<_>>()
    };
    // A dialog's answer, or what Claude Code said when it failed.
    let view = || match failed {
        true => Err(response["error"].as_str().unwrap_or("Claude Code didn't answer.").to_owned()),
        false => Ok(answer),
    };
    let mut events = Vec::new();
    match id {
        INITIALIZE => {
            events.push(Event::Models(models(&answer["models"])));
            events.push(Event::Commands(commands(&answer["commands"])));
        }
        MODELS if !failed => return vec![Event::Models(models(&answer["models"]))],
        // A reload brings the commands as they are now: a plugin's skills come and go with it.
        RELOAD if response["subtype"] == "success" => events.push(Event::Commands(commands(&answer["commands"]))),
        USAGE => return vec![Event::LimitsRead(windows(&answer["rate_limits"]))],
        CONTEXT => return answer["totalTokens"].as_u64().zip(answer["maxTokens"].as_u64()).map(|(used, most)| Event::ContextRead { used, most }).into_iter().collect(),
        USAGE_VIEW => return vec![Event::UsageView(view().map(|answer| (Usage::parse(answer), windows(&answer["rate_limits"]))))],
        CONTEXT_VIEW => return vec![Event::ContextView(view().map(ContextDetail::parse))],
        REWIND_FILES => return vec![Event::Reverted { what: Revert::Files, failed: (answer["canRewind"] != true).then(why), busy: false, target: None, prefill: None }],
        REWIND_CONVERSATION => {
            return vec![Event::Reverted {
                what: Revert::Conversation,
                failed: (answer["rewound"] != true).then(why),
                busy: answer["reason"] == "turn_running",
                target: answer["targetMessageUuid"].as_str().map(str::to_owned),
                prefill: answer["prefillText"].as_str().map(str::to_owned),
            }];
        }
        _ => {}
    }
    if let Some(uuid) = id.strip_prefix(REWIND_CHECK) {
        let check = match answer["canRewind"] == true {
            true => Ok(Check {
                files: answer["filesChanged"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect(),
                added: answer["insertions"].as_u64().unwrap_or(0),
                removed: answer["deletions"].as_u64().unwrap_or(0),
            }),
            false => Err(why()),
        };
        return vec![Event::RevertCheck { uuid: uuid.to_owned(), check }];
    }
    if let Some(request) = id.strip_prefix(RENAME).and_then(|n| n.parse::<u32>().ok()) {
        let why = response["error"].as_str().or(answer["error"].as_str()).unwrap_or("Claude Code didn't say why.").to_owned();
        return vec![Event::Renamed { request, failed: failed.then_some(why) }];
    }
    events.push(Event::Extension { id: id.to_owned(), response });
    events
}

/// The call a `task_progress` line is for and how far its agent has got. None for a line that names no call.
pub fn progress_of(line: &Value) -> Option<(String, AgentProgress)> {
    line["tool_use_id"].as_str().map(|call| (call.to_owned(), agent_progress(line)))
}

/// What each recorded Claude Code stream in `tests/` turns into, as the events its lines make, one per row under the
/// line's number. `UPDATE_GOLDENS=1` writes them again; look at the diff before keeping it.
#[cfg(test)]
mod tests {
    use super::*;

    const GOLDENS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/goldens");

    fn golden(fixture: &str, stream: &str) {
        let mut events = String::new();
        let mut blocks = Blocks::default();
        for (line_at, line) in stream.lines().filter(|line| !line.trim().is_empty()).enumerate() {
            let line: Value = serde_json::from_str(line).unwrap();
            events.push_str(&format!("line {}\n", line_at + 1));
            for event in super::events(&line, &mut blocks) {
                events.push_str(&format!("  {event:?}\n"));
            }
        }
        let path = format!("{GOLDENS}/{fixture}.events.txt");
        if std::env::var_os("UPDATE_GOLDENS").is_some() {
            std::fs::create_dir_all(GOLDENS).unwrap();
            std::fs::write(&path, &events).unwrap();
            return;
        }
        let want = std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("{path} is missing: run with UPDATE_GOLDENS=1"));
        assert!(want == events, "{fixture}.events.txt changed: run with UPDATE_GOLDENS=1 and read the diff");
    }

    macro_rules! goldens {
        ($($name:ident),*) => {$(
            #[test]
            fn $name() {
                golden(stringify!($name), include_str!(concat!("../tests/", stringify!($name), ".jsonl")));
            }
        )*};
    }

    goldens!(turn, image_turn, handback, failed_command, plugins, setup, notices, mods_probe, replies);

    /// The `/usage` answer, one line in a `.json` file.
    #[test]
    fn usage() {
        golden("usage", include_str!("../tests/usage.json"));
    }
}

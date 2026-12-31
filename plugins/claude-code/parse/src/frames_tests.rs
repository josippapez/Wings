use serde_json::{Value, json};
use wings_plugin::session_provider::{Effect, Event as Wire, FieldInput, Frame, ItemBody, ItemStatus, Outcome, RequestKind, TaskStatus, TurnStatus};

use crate::frames::{Frames, describe};

fn lines(stream: &str) -> Vec<Value> {
    stream.lines().filter(|line| !line.trim().is_empty()).map(|line| serde_json::from_str(line).unwrap()).collect()
}

fn frames(lines: &[Value]) -> Vec<Frame> {
    let mut provider = Frames::new("/work");
    lines.iter().flat_map(|line| provider.line(line, 0)).collect()
}

/// The ids of the items the frames send, each once, in the order they first come.
fn item_ids(frames: &[Frame]) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for frame in frames {
        if let Wire::ItemUpdated(item) = &frame.event
            && !ids.contains(&item.id)
        {
            ids.push(item.id.clone());
        }
    }
    ids
}

/// The live stream with its partial messages, and the transcript a resumed session reads back, which keeps only the
/// conversation's own entries: the same items, by the same ids, and the text streamed live goes to the item it becomes.
#[test]
fn a_replayed_turn_sends_the_items_the_live_one_did() {
    let live = lines(include_str!("../tests/turn.jsonl"));
    let transcript: Vec<Value> = live
        .iter()
        .filter(|line| line["type"] == "assistant" || line["type"] == "user")
        .map(|line| {
            let mut entry = line.clone();
            if let Some(result) = entry.as_object_mut().and_then(|entry| entry.remove("tool_use_result")) {
                entry["toolUseResult"] = result;
            }
            entry
        })
        .collect();
    let (live, replayed) = (frames(&live), frames(&transcript));
    let ids = item_ids(&live);
    assert_eq!(ids, ["toolu_01PQFGJCuZRyDiWjCATE1ktf", "msg_011ChABAidYE9VoxUV6NqBbL/1"]);
    assert_eq!(item_ids(&replayed), ids);
    // The deltas build the text the whole message then says, at the offsets they go to.
    let mut streamed = String::new();
    for frame in &live {
        if let Wire::ItemDelta { id, offset, chunk, .. } = &frame.event {
            assert_eq!((id.as_str(), *offset), ("msg_011ChABAidYE9VoxUV6NqBbL/1", streamed.len() as u64));
            streamed.push_str(chunk);
        }
    }
    let said = live.iter().find_map(|frame| match &frame.event {
        Wire::ItemUpdated(item) if item.id == ids[1] => match &item.body {
            ItemBody::AssistantMessage { text, .. } => Some(text.clone()),
            _ => None,
        },
        _ => None,
    });
    assert_eq!(said.as_deref(), Some(streamed.as_str()));
    // The call goes out running, then whole again with what it printed.
    let call: Vec<_> = live.iter().filter_map(|frame| if let Wire::ItemUpdated(item) = &frame.event { Some(item) } else { None }).filter(|item| item.id == ids[0]).collect();
    assert_eq!(call.iter().map(|item| item.status).collect::<Vec<_>>(), [ItemStatus::Running, ItemStatus::Done]);
    assert!(matches!(&call[1].body, ItemBody::Tool { name, title, output: Some(output), .. } if name == "Bash" && title == "ls" && output.starts_with("err.txt")));
    assert!(live.iter().all(|frame| frame.session == "1fccd556-e115-4d47-9a08-f291a83a5457"));
    assert!(live.windows(2).all(|pair| pair[1].seq == pair[0].seq + 1));
}

/// A message with no id of its own is named after the last item that has one, and a hand-back read twice, live and from
/// the transcript, is one item that doesn't move that name on.
#[test]
fn an_item_without_an_id_is_named_after_the_one_before() {
    let said = |text: &str| json!({ "type": "user", "message": { "content": text } });
    let named = json!({ "type": "user", "uuid": "u1", "message": { "content": "first" } });
    let handback = json!({ "type": "user", "isMeta": true, "uuid": "h", "message": { "content": "report" },
        "origin": { "kind": "peer", "from": "a1", "name": "reviewer", "handback": true, "handbackReportText": "Done.", "handbackToolUseId": "call_1" } });
    let ids = |lines: &[Value]| item_ids(&frames(lines));
    assert_eq!(ids(&[said("a"), said("b")]), ["start+1", "start+2"]);
    assert_eq!(ids(&[named.clone(), said("a"), handback.clone(), said("b"), handback.clone(), said("c")]), ["u1", "u1+1", "call_1/report", "call_1/report+1", "call_1/report+2"]);
    // Read back with the second hand-back left out, the names are the same.
    assert_eq!(ids(&[named, said("a"), handback, said("b"), said("c")]), ["u1", "u1+1", "call_1/report", "call_1/report+1", "call_1/report+2"]);
    // Only tool results, and what Claude Code adds in your name, are no message of yours.
    let results = json!({ "type": "user", "uuid": "u2", "message": { "content": [{ "type": "tool_result", "tool_use_id": "c", "content": "ok" }] } });
    let notice = said("<task-notification><task-id>t</task-id><status>completed</status><summary>Agent \"x\" finished</summary></task-notification>");
    assert!(frames(&[results, notice]).is_empty());
}

/// A call that waits for you opens a request with the card's answers by what they do, and Claude Code's cancel closes it.
#[test]
fn a_permission_opens_a_request_and_its_cancel_closes_it() {
    let ask = |tool: &str, input: Value, rules: Value| {
        json!({ "type": "control_request", "request_id": "r1", "request": { "subtype": "can_use_tool", "tool_name": tool, "tool_use_id": "c1", "input": input, "permission_suggestions": rules } })
    };
    let opened = |line: Value| match frames(&[line]).remove(0).event {
        Wire::RequestOpened(request) => request,
        other => panic!("{other:?}"),
    };
    let effects = |request: &wings_plugin::session_provider::Request| request.options.iter().map(|option| option.effect).collect::<Vec<_>>();
    let run = opened(ask("Bash", json!({ "command": "rm -rf build" }), json!([{ "rule": 1 }])));
    assert_eq!((run.kind, run.item.as_deref(), run.title.as_str()), (RequestKind::Permission, Some("c1"), "Claude wants to run a command"));
    assert_eq!(run.edit.as_ref().map(|edit| (edit.key.as_str(), edit.label.as_str(), edit.lines)), Some(("command", "Command", 3)));
    assert_eq!(effects(&run), [Effect::Deny, Effect::AllowOnce, Effect::AllowAlways]);
    assert_eq!(effects(&opened(ask("Bash", json!({ "command": "ls" }), json!([])))), [Effect::Deny, Effect::AllowOnce]);
    // Never for a command on another computer: the rule would allow every command there.
    let odd = ["wings 2>/dev/null run gaming-pc dir", "wings > log 2>&1 run gaming-pc dir", "wings run>/dev/null gaming-pc dir", "\"C:\\Program Files\\Wings\\wings.exe\" run gaming-pc dir", "cat <(wings run gaming-pc dir)", "echo '>' ; wings run gaming-pc dir"];
    assert!(odd.iter().all(|there| crate::runs_elsewhere(there)) && !crate::runs_elsewhere("wings tasks log text='tests run'"));
    for there in ["wings run gaming-pc 'dir'", "cd app && rtk Wings copy a gaming-pc:b", "bash -c \"/opt/wings run gaming-pc dir\""] {
        assert_eq!(effects(&opened(ask("Bash", json!({ "command": there }), json!([{ "rule": 1 }])))), [Effect::Deny, Effect::AllowOnce], "{there}");
    }
    let question = opened(ask("AskUserQuestion", json!({ "questions": [{ "question": "Which?", "header": "Pick", "multiSelect": true, "options": [{ "label": "A" }] }] }), json!([])));
    assert_eq!((question.kind, question.questions[0].id.as_str(), question.questions[0].multiple), (RequestKind::Question, "Which?", true));
    let plan = opened(ask("ExitPlanMode", json!({ "plan": "# Plan" }), json!([])));
    assert_eq!((plan.kind, plan.detail.as_deref(), plan.options.len()), (RequestKind::Plan, Some("# Plan"), 4));
    let cancel = json!({ "type": "control_cancel_request", "request_id": "r1" });
    let sent = frames(&[ask("Bash", json!({ "command": "ls" }), json!([])), cancel.clone()]);
    assert!(matches!(&sent[1].event, Wire::RequestClosed { id, .. } if id == "r1"));
    // A cancel for a request no frame opened says nothing.
    assert!(frames(&[cancel]).is_empty());
}

/// An MCP server's form goes out with its fields as questions (the choices with the values the answer carries), a link as
/// `url`, and one the chat can't show with why as a warning and no option that goes ahead; an answer closes it once, and a
/// `/clear` closes the calls still waiting to be allowed.
#[test]
fn a_form_its_answer_and_a_clear_close_as_requests() {
    let elicit = |request: Value| json!({ "type": "control_request", "request_id": "e1", "request": request });
    let opened = |line: Value| match frames(&[line]).remove(0).event {
        Wire::RequestOpened(request) => request,
        other => panic!("{other:?}"),
    };
    let form = opened(elicit(json!({ "subtype": "elicitation", "mcp_server_name": "shop", "message": "Pick one.", "mode": "form",
        "requested_schema": { "type": "object", "properties": { "flavour": { "type": "string", "title": "Flavour", "enum": ["vanilla"], "enumNames": ["Vanilla"] }, "scoops": { "type": "integer", "title": "Scoops", "description": "How many" } }, "required": ["flavour"] } })));
    assert_eq!((form.kind, form.title.as_str(), form.detail.as_deref()), (RequestKind::Form, "Request from shop", Some("Pick one.")));
    assert_eq!(form.options.iter().map(|option| (option.label.as_str(), option.effect)).collect::<Vec<_>>(), [("Cancel", Effect::Other), ("Decline", Effect::Deny), ("Submit", Effect::AllowOnce)]);
    let (flavour, scoops) = (&form.questions[0], &form.questions[1]);
    assert_eq!((flavour.id.as_str(), flavour.required, flavour.options[0].label.as_str(), flavour.options[0].value.as_deref()), ("flavour", true, "Vanilla", Some("vanilla")));
    assert_eq!((scoops.input, scoops.description.as_deref(), scoops.required), (Some(FieldInput::Integer), Some("How many"), false));
    let link = opened(elicit(json!({ "subtype": "elicitation", "mcp_server_name": "shop", "message": "Sign in.", "mode": "url", "url": "https://shop.test/in" })));
    assert_eq!((link.url.as_deref(), link.options.last().map(|option| option.label.as_str())), (Some("https://shop.test/in"), Some("Open and continue")));
    let odd = opened(elicit(json!({ "subtype": "elicitation", "mcp_server_name": "shop", "message": "?", "mode": "telepathy" })));
    assert!(odd.caution && odd.reason.is_some() && odd.options.iter().all(|option| option.effect != Effect::AllowOnce), "{odd:?}");
    let mut provider = Frames::new("/work");
    provider.line(&elicit(json!({ "subtype": "elicitation", "mcp_server_name": "shop", "message": "Pick one.", "mode": "url", "url": "https://shop.test/in" })), 0);
    let closed = provider.answered("e1", Some("accept".into()));
    assert!(matches!(&closed[..], [Frame { event: Wire::RequestClosed { id, outcome: Outcome::Answered, option: Some(option) }, .. }] if id == "e1" && option == "accept"), "{closed:?}");
    assert!(provider.answered("e1", None).is_empty(), "closed once");
    // A `/clear` takes the calls it asked to allow with it, as the session drops their cards; a server's form waits on.
    provider.line(&elicit(json!({ "subtype": "elicitation", "mcp_server_name": "shop", "message": "Again.", "mode": "url", "url": "https://shop.test/in" })), 0);
    provider.line(&json!({ "type": "control_request", "request_id": "r1", "request": { "subtype": "can_use_tool", "tool_name": "Bash", "input": { "command": "ls" } } }), 0);
    let cleared = provider.line(&json!({ "type": "conversation_reset", "new_conversation_id": "s2" }), 0);
    let closed: Vec<&str> = cleared.iter().filter_map(|frame| if let Wire::RequestClosed { id, outcome: Outcome::Cancelled, .. } = &frame.event { Some(id.as_str()) } else { None }).collect();
    assert_eq!(closed, ["r1"], "{cleared:?}");
}

/// The checklist goes out whole each time a call changes it; a created task once its output gives its number.
#[test]
fn the_checklist_follows_the_calls_that_change_it() {
    let call = |id: &str, name: &str, input: Value| json!({ "type": "assistant", "message": { "id": format!("m-{id}"), "content": [{ "type": "tool_use", "id": id, "name": name, "input": input }] } });
    let answer = |id: &str, output: &str| json!({ "type": "user", "uuid": format!("u-{id}"), "message": { "content": [{ "type": "tool_result", "tool_use_id": id, "content": output }] } });
    let sent = frames(&[
        call("c1", "TodoWrite", json!({ "todos": [{ "content": "Read", "status": "completed" }, { "content": "Fix", "status": "in_progress" }] })),
        call("c2", "TaskCreate", json!({ "subject": "Test" })),
        answer("c2", "Task #3 created successfully: Test"),
        call("c3", "TaskUpdate", json!({ "taskId": "1", "status": "deleted" })),
    ]);
    let lists: Vec<Vec<(String, TaskStatus)>> = sent
        .iter()
        .filter_map(|frame| match &frame.event {
            Wire::Tasks(tasks) => Some(tasks.iter().map(|task| (task.text.clone(), task.status)).collect()),
            _ => None,
        })
        .collect();
    let entry = |text: &str, status| (text.to_owned(), status);
    assert_eq!(
        lists,
        [
            vec![entry("Read", TaskStatus::Done), entry("Fix", TaskStatus::Running)],
            vec![entry("Read", TaskStatus::Done), entry("Fix", TaskStatus::Running), entry("Test", TaskStatus::Pending)],
            vec![entry("Fix", TaskStatus::Running), entry("Test", TaskStatus::Pending)],
        ]
    );
}

/// A turn starts at its first request, once however many it makes, and one you stopped ends interrupted, not failed.
#[test]
fn a_turn_starts_once_and_a_stopped_one_ends_interrupted() {
    let requesting = json!({ "type": "system", "subtype": "status", "status": "requesting" });
    let failed = json!({ "type": "result", "subtype": "error_during_execution", "is_error": true, "errors": ["[ede_diagnostic] stop_reason=null"] });
    let mut provider = Frames::new("/work");
    let mut events = |line: &Value| provider.line(line, 0).into_iter().map(|frame| frame.event).collect::<Vec<_>>();
    assert_eq!(events(&requesting), [Wire::TurnStarted]);
    assert!(events(&requesting).is_empty());
    let ended = |events: Vec<Wire>| match &events[..] {
        [Wire::TurnDone { status, error, .. }] => (*status, error.clone()),
        other => panic!("{other:?}"),
    };
    assert_eq!(ended(events(&failed)), (TurnStatus::Failed, Some("[ede_diagnostic] stop_reason=null".into())));
    let declined = json!({ "type": "result", "subtype": "error_during_execution", "is_error": true, "errors": ["[ede_diagnostic] result_type=user last_content_type=n/a stop_reason=refusal"] });
    assert_eq!(ended(events(&declined)), (TurnStatus::Completed, None));
    assert_eq!(events(&requesting), [Wire::TurnStarted]);
    provider.interrupt();
    assert_eq!(ended(provider.line(&failed, 0).into_iter().map(|frame| frame.event).collect()), (TurnStatus::Interrupted, None));
}

#[test]
fn describe_names_claude_code_and_what_it_can_do() {
    let described = describe("2.1.330");
    assert_eq!((described.id.as_str(), described.icon.as_str(), described.version.as_str()), ("claude", "claude", "2.1.330"));
    assert!(described.capabilities.revert && !described.capabilities.streams_tool_output);
}

//! The provider against what `opencode acp` 2.5.1 really said: `fixtures/live.jsonl` is a session recorded in a scratch
//! folder (a short reply, a model set, a file write allowed at its card, one rejected, the mode set) and `fixtures/load.jsonl`
//! the same session loaded by a new program. The OpenCode project there asks before it edits. Each fixture line is
//! `{dir, msg}`: `out` what the client wrote, `in` what OpenCode printed. The tests make the chat's calls the `out` lines
//! stand for, check the provider writes the same JSON-RPC, and hand it the `in` lines.

use super::*;
use acp::testing::{self, first_key};
use serde_json::{Value, json};
use std::{cell::RefCell, rc::Rc};
use wings_plugin::{host::testing as host_testing, task::{self, block_on}};

type Calls = Rc<RefCell<Vec<(String, Value)>>>;

const SESSION: &str = "ses_demo000000001";
const FOLDER: &str = "/work/demo";

fn fixture(text: &str) -> Vec<(bool, Value)> {
    text.lines().map(|line| {
        let line: Value = serde_json::from_str(line).unwrap();
        (line["dir"] == "out", line["msg"].clone())
    }).collect()
}

fn live() -> Vec<(bool, Value)> {
    fixture(include_str!("../fixtures/live.jsonl"))
}

async fn call(method: &str, params: &Value) -> Result<Value, String> {
    testing::use_profile(&PROFILE);
    testing::call(method, params).await
}

/// Answers every call with null, except `processes`, and keeps them.
fn record(left: Value) -> Calls {
    let calls = Calls::default();
    let kept = calls.clone();
    host_testing::answer(move |method, params| {
        kept.borrow_mut().push((method.to_owned(), params.clone()));
        Ok(if method == "processes" { left.clone() } else { Value::Null })
    });
    calls
}

/// Runs the provider call in the background, as Wings does, and hands back where its answer lands.
fn calling(method: &str, params: Value) -> Rc<RefCell<Option<Result<Value, String>>>> {
    let answer = Rc::new(RefCell::new(None));
    let kept = answer.clone();
    let method = method.to_owned();
    task::spawn(async move {
        let result = call(&method, &params).await;
        *kept.borrow_mut() = Some(result);
    });
    block_on(async {});
    answer
}

fn call_now(method: &str, params: Value) -> Result<Value, String> {
    let answer = calling(method, params);
    let answer = answer.borrow_mut().take();
    answer.expect("the call answered")
}

/// The id Wings sends a program's output under, from the token of the call that started it.
fn id_of(calls: &Calls, method: &str) -> u32 {
    let calls = calls.borrow();
    let token = calls.iter().rev().find(|(name, _)| name == method).unwrap().1["token"].as_str().unwrap().to_owned();
    token.trim_start_matches("process-").parse().unwrap()
}

/// Wings hands the frame a line the program printed, as it does a real one.
fn print(id: u32, line: &Value) {
    host_testing::deliver("output", id, line);
    block_on(async {});
}

fn frames(calls: &Calls) -> Vec<Value> {
    calls.borrow().iter().filter(|(method, _)| method == "sendFrame").map(|(_, params)| params["frame"].clone()).collect()
}

/// What the provider wrote to the program, line by line.
fn written(calls: &Calls) -> Vec<Value> {
    let calls = calls.borrow();
    let writes = calls.iter().filter(|(method, _)| method == "processWrite").flat_map(|(_, params)| params["text"].as_str().unwrap().lines().map(str::to_owned).collect::<Vec<_>>());
    writes.map(|line| serde_json::from_str(&line).unwrap()).collect()
}

fn kinds(frames: &[Value]) -> Vec<String> {
    frames.iter().map(|frame| frame["type"].as_str().unwrap().to_owned()).collect()
}

/// Starts a session as the chat does, with the opening `in` lines (initialize's and session/new's answers).
fn started(calls: &Calls, script: &[(bool, Value)]) -> u32 {
    let answer = calling("start", json!({ "folder": FOLDER }));
    let id = id_of(calls, "spawn");
    script.iter().take(4).filter(|(out, _)| !out).for_each(|(_, msg)| print(id, msg));
    assert_eq!(answer.borrow_mut().take(), Some(Ok(json!({ "session": SESSION }))));
    id
}

/// Plays the fixture's lines from `from` up to (not with) `until`: makes the chat's call each `out` line stands for, checks
/// the provider wrote the same, and prints each `in` line.
fn play(calls: &Calls, id: u32, script: &[(bool, Value)], from: usize, until: usize) {
    for (out, msg) in &script[from..until] {
        if !out {
            print(id, msg);
            continue;
        }
        let before = written(calls).len();
        let params = &msg["params"];
        if msg["method"] == "session/prompt" {
            let text = params["prompt"][0]["text"].as_str().unwrap();
            call_now("send", json!({ "session": SESSION, "text": text, "files": [], "delivery": "queue" })).unwrap();
        } else if msg["method"] == "session/set_config_option" {
            let key = match params["configId"].as_str().unwrap() {
                "thought_level" => "effort",
                other => other,
            };
            call_now("set", json!({ "session": SESSION, key: params["value"] })).unwrap();
        } else if msg["result"]["outcome"]["outcome"] == "selected" {
            let request = format!("perm-{}", msg["id"]);
            call_now("answer", json!({ "session": SESSION, "request": request, "option": msg["result"]["outcome"]["optionId"] })).unwrap();
        } else {
            continue;
        }
        let wrote = written(calls)[before..].to_vec();
        assert!(wrote.contains(msg), "the provider wrote {wrote:?}, OpenCode was sent {msg}");
    }
}

fn line_of(script: &[(bool, Value)], what: impl Fn(&Value) -> bool) -> usize {
    script.iter().position(|(out, msg)| *out && what(msg)).unwrap()
}

fn prompt_line(script: &[(bool, Value)], id: &str) -> usize {
    line_of(script, |msg| msg["id"] == id)
}

#[test]
fn a_start_runs_opencode_acp_with_the_form_capability_and_lists_its_models_and_agents() {
    let calls = record(Value::Null);
    let script = live();
    started(&calls, &script);
    let spawn = calls.borrow().iter().find(|(method, _)| method == "spawn").unwrap().1.clone();
    assert_eq!((&spawn["program"], &spawn["args"], &spawn["cwd"], &spawn["survive"]), (&json!("opencode"), &json!(["acp"]), &json!(FOLDER), &json!(true)));
    // The opening lines are the ones written in the recorded run: initialize with the elicitation form capability, then session/new.
    let opening: Vec<Value> = spawn["input"].as_str().unwrap().lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    assert_eq!(opening, vec![script[0].1.clone(), script[2].1.clone()]);
    // OpenCode answers no `modes`: its agents are the `mode` config option, and its thinking levels `effort`.
    let modes = call_now("modes", json!({})).unwrap();
    assert_eq!(modes.as_array().unwrap().iter().map(|mode| mode["id"].clone()).collect::<Vec<_>>(), [json!("build"), json!("plan")]);
    let models = call_now("models", json!({})).unwrap();
    assert_eq!((&models[0]["id"], &models[0]["default"], &models[1]["default"]), (&json!("claude-agent/haiku"), &json!(true), &json!(false)));
    assert_eq!(models[0]["efforts"][0], "low");
    // What OpenCode says it offers in `initialize` is what `describe` says.
    let described = call_now("describe", json!({})).unwrap();
    assert_eq!((&described["capabilities"]["fork"], &described["capabilities"]["questions"], &described["capabilities"]["resume"]), (&json!(true), &json!(true), &json!(true)));
}

#[test]
fn a_streamed_reply_comes_as_deltas_and_ends_the_turn_with_its_spend_and_cost() {
    let calls = record(Value::Null);
    let script = live();
    let id = started(&calls, &script);
    play(&calls, id, &script, 4, prompt_line(&script, "prompt-5"));
    let sent = frames(&calls);
    assert_eq!(kinds(&sent), ["session.started", "turn.started", "item.updated", "item.updated", "item.delta", "usage", "item.updated", "turn.done", "session.title"]);
    assert_eq!((&sent[0]["model"], &sent[0]["mode"], &sent[0]["folder"]), (&json!("claude-agent/haiku"), &json!("build"), &json!(FOLDER)));
    assert_eq!(sent[2]["item"]["text"], "say hi in five words");
    assert_eq!((&sent[4]["field"], &sent[4]["chunk"]), (&json!("text"), &json!("Hi there, good to see you!")));
    assert_eq!(sent[5]["context"], json!({ "used": 33781, "window": 1000000 }));
    assert_eq!(sent[5]["cost"], 0.0);
    let done = &sent[7];
    assert_eq!((&done["status"], &done["spend"]), (&json!("completed"), &json!({ "input": 2, "output": 12, "cache_read": 33035, "cache_write": 732 })));
    assert_eq!(sent[8]["title"], "Greeting in five words");
    // The model went out as `session/set_config_option` by the option's own id, which `play` checked against the recording.
}

#[test]
fn a_write_waits_on_its_card_and_goes_on_when_allowed_or_fails_when_rejected() {
    let calls = record(Value::Null);
    let script = live();
    let id = started(&calls, &script);
    play(&calls, id, &script, 4, line_of(&script, |msg| msg["id"] == 0 && msg["result"].is_object()));
    let card = frames(&calls).into_iter().find(|frame| frame["type"] == "request.opened").unwrap();
    let request = &card["request"];
    assert_eq!((&request["id"], &request["kind"], &request["item"], &request["title"], &request["detail"]), (&json!("perm-0"), &json!("permission"), &json!("toolu_01LQzMaMTYpGh5H5LhFDiGXH"), &json!("OpenCode wants to edit a file"), &json!("/work/demo/hello.txt")));
    assert_eq!(request["options"], json!([{ "id": "once", "label": "Allow once", "effect": "allow_once" }, { "id": "always", "label": "Always allow", "effect": "allow_always" }, { "id": "reject", "label": "Reject", "effect": "deny" }]));
    assert!(call_now("answer", json!({ "session": SESSION, "request": "perm-0", "option": "allow" })).is_err(), "an option OpenCode didn't offer");

    // Allow: the answer OpenCode got in the recorded run (a numeric id, kept as it came), then the call is done.
    let before = frames(&calls).len();
    play(&calls, id, &script, line_of(&script, |msg| msg["id"] == 0 && msg["result"].is_object()), prompt_line(&script, "prompt-6"));
    let after = frames(&calls)[before..].to_vec();
    assert_eq!((&after[0]["type"], &after[0]["outcome"], &after[0]["option"]), (&json!("request.closed"), &json!("answered"), &json!("once")));
    let done = after.iter().rev().find(|frame| frame["item"]["kind"] == "tool").unwrap();
    assert_eq!((&done["item"]["status"], &done["item"]["output"]), (&json!("done"), &json!("Created file successfully: hello.txt")));
    assert!(frames(&calls).iter().any(|frame| frame["item"]["kind"] == "reasoning"), "the model's reasoning is an item of its own");
    assert_eq!(after.last().unwrap()["status"], "completed");

    // Reject: the call fails with OpenCode's reason, and OpenCode ends the turn.
    let before = frames(&calls).len();
    play(&calls, id, &script, prompt_line(&script, "prompt-6"), line_of(&script, |msg| msg["id"] == "mode-7"));
    let after = frames(&calls)[before..].to_vec();
    let closed = after.iter().find(|frame| frame["type"] == "request.closed").unwrap();
    assert_eq!((&closed["id"], &closed["option"]), (&json!("perm-1"), &json!("reject")));
    let failed = after.iter().rev().find(|frame| frame["item"]["kind"] == "tool").unwrap();
    assert_eq!((&failed["item"]["status"], &failed["item"]["output"]), (&json!("failed"), &json!("The user declined this tool call")));
    assert_eq!(after.last().unwrap()["status"], "interrupted");
}

#[test]
fn the_mode_is_set_through_its_config_option_and_the_chat_is_told_what_came_back() {
    let calls = record(Value::Null);
    let script = live();
    let id = started(&calls, &script);
    play(&calls, id, &script, 4, line_of(&script, |msg| msg["id"] == "mode-7"));
    let before = frames(&calls).len();
    play(&calls, id, &script, line_of(&script, |msg| msg["id"] == "mode-7"), script.len());
    let after = frames(&calls)[before..].to_vec();
    assert_eq!((kinds(&after), &after[0]["mode"]), (vec!["session.started".to_owned()], &json!("plan")));
}

#[test]
fn a_resume_loads_the_session_and_tells_the_chat_its_conversation() {
    let calls = record(Value::Null);
    let script = fixture(include_str!("../fixtures/load.jsonl"));
    assert!(call_now("resume", json!({ "session": SESSION })).is_err(), "a session that doesn't run needs its folder");
    let answer = calling("resume", json!({ "session": SESSION, "folder": FOLDER }));
    let id = id_of(&calls, "spawn");
    let spawn = calls.borrow().iter().rev().find(|(method, _)| method == "spawn").unwrap().1.clone();
    let opening: Vec<Value> = spawn["input"].as_str().unwrap().lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    assert_eq!(opening, vec![script[0].1.clone(), script[2].1.clone()], "initialize, then session/load as the recorded run sent them");
    let load_answered = script.iter().position(|(out, msg)| !out && msg["id"] == "load-2").unwrap();
    script[..=load_answered].iter().filter(|(out, _)| !out).for_each(|(_, msg)| print(id, msg));
    assert_eq!(answer.borrow_mut().take(), Some(Ok(json!({ "session": SESSION }))));
    let sent = frames(&calls);
    assert_eq!(sent[0]["type"], "session.started");
    let said: Vec<String> = sent.iter().filter(|frame| frame["type"] == "item.updated" && !matches!(frame["item"]["status"].as_str(), Some("running" | "pending"))).map(|frame| frame["item"]["kind"].as_str().unwrap().to_owned()).collect();
    assert_eq!(said, ["user_message", "assistant_message", "user_message", "reasoning", "tool", "assistant_message", "user_message", "tool"]);
    let tools: Vec<Value> = sent.iter().filter(|frame| frame["item"]["kind"] == "tool").map(|frame| frame["item"]["status"].clone()).collect();
    assert!(tools.contains(&json!("done")) && tools.last().unwrap() == "failed", "the allowed write is done and the rejected one failed: {tools:?}");
    assert_eq!(sent.last().unwrap()["mode"], "plan", "the load's answer names the mode it was left in");

    // A chat that follows it anew while it runs is told the same conversation, deltas folded into whole items.
    let before = sent.len();
    call_now("resume", json!({ "session": SESSION })).unwrap();
    let told = frames(&calls)[before..].to_vec();
    assert_eq!(told.last().unwrap()["seq"], sent.last().unwrap()["seq"], "numbered to end where the session stands");
    assert!(told.iter().all(|frame| frame["type"] != "item.delta"));
}

#[test]
fn a_session_opencode_refuses_for_want_of_a_sign_in_says_so_and_stops_it() {
    let calls = record(Value::Null);
    let answer = calling("start", json!({ "folder": FOLDER }));
    let id = id_of(&calls, "spawn");
    print(id, &json!({ "jsonrpc": "2.0", "id": "new-2", "error": { "code": -32000, "message": "Authentication required: provider authentication required", "data": {} } }));
    assert_eq!(answer.borrow_mut().take(), Some(Err("OpenCode isn't signed in. Run `opencode auth login` in a terminal, then try again.".into())));
    assert!(calls.borrow().iter().any(|(method, _)| method == "processStop"));
}

#[test]
fn signing_in_opens_opencodes_login_in_a_terminal_in_the_chats_folder_or_says_the_command() {
    let calls = record(Value::Null);
    let said = call_now("sign_in", json!({ "folder": FOLDER })).unwrap();
    assert_eq!(said["done"], false);
    let opened = calls.borrow().iter().find(|(method, _)| method == "openPane").unwrap().1.clone();
    assert_eq!((&opened["command"], &opened["cwd"], &opened["placement"]), (&json!("opencode auth login"), &json!(FOLDER), &json!("tab")));
    // No folder to open it in: the person is told what to run.
    let said = call_now("sign_in", json!({})).unwrap();
    assert!(said["notice"].as_str().unwrap().contains("`opencode auth login`"), "{said}");
}

/// A picture pasted in the chat went nowhere: the chat sent only the words. It goes to OpenCode, which takes pictures, as an
/// image block, and your message's item holds its id so the chat shows it.
#[test]
fn a_picture_goes_with_the_message_as_an_image() {
    let calls = record(Value::Null);
    started(&calls, &live());
    let picture = json!({ "id": "p1", "media_type": "image/png", "data": "iVBORw0KGgo=" });
    call_now("send", json!({ "session": SESSION, "text": "what is this?", "files": [], "pictures": [picture], "delivery": "queue" })).unwrap();
    let prompt = written(&calls).into_iter().rev().find(|line| line["method"] == "session/prompt").unwrap();
    assert_eq!(prompt["params"]["prompt"], json!([{ "type": "text", "text": "what is this?" }, { "type": "image", "mimeType": "image/png", "data": "iVBORw0KGgo=" }]));
    let sent = frames(&calls).into_iter().rev().find(|frame| frame["item"]["kind"] == "user_message").unwrap();
    assert_eq!(sent["item"]["pictures"], json!(["p1"]));
}

/// An agent whose `initialize` doesn't say it takes pictures is never sent one: the send is refused and says so.
#[test]
fn an_agent_that_takes_no_pictures_refuses_a_message_with_one() {
    let calls = record(Value::Null);
    let mut script = live();
    for (_, msg) in &mut script {
        if let Some(capabilities) = msg["result"]["agentCapabilities"]["promptCapabilities"].as_object_mut() {
            capabilities.remove("image");
        }
    }
    started(&calls, &script);
    let picture = json!({ "id": "p1", "media_type": "image/png", "data": "iVBORw0KGgo=" });
    let refused = call_now("send", json!({ "session": SESSION, "text": "what is this?", "files": [], "pictures": [picture], "delivery": "queue" }));
    assert_eq!(refused, Err("OpenCode doesn't take pictures".to_owned()));
    assert!(!written(&calls).iter().any(|line| line["method"] == "session/prompt"));
}

#[test]
fn a_program_that_ends_midway_fails_its_turn_and_takes_no_more_messages() {
    let calls = record(Value::Null);
    let script = live();
    started(&calls, &script);
    call_now("send", json!({ "session": SESSION, "text": "hi", "files": [], "delivery": "queue" })).unwrap();
    testing::end(&first_key(), Ok(json!({ "code": 1, "stderr": "panic: lost the connection\n" })));
    let done = frames(&calls).last().unwrap().clone();
    assert_eq!((&done["type"], &done["status"], &done["error"]), (&json!("turn.done"), &json!("failed"), &json!("OpenCode stopped: panic: lost the connection")));
    assert_eq!(call_now("send", json!({ "session": SESSION, "text": "again", "files": [] })), Err(testing::not_running(SESSION)));
}

/// After a restart the next main takes the program over, and a card still open is answered through it.
#[test]
fn a_program_left_by_the_main_before_is_taken_over_and_its_open_card_can_be_answered() {
    let calls = record(Value::Null);
    let script = live();
    let id = started(&calls, &script);
    let card = line_of(&script, |msg| msg["id"] == 0 && msg["result"].is_object());
    play(&calls, id, &script, 4, card);
    let before = frames(&calls);
    let note = calls.borrow().iter().rev().find(|(method, _)| method == "processNote").unwrap().1["note"].clone();
    let printed: Vec<Value> = script[..card].iter().filter(|(out, _)| !out).map(|(_, msg)| msg.clone()).collect();
    testing::forget_runs();

    let left = json!([{ "id": "left-0", "program": "opencode", "args": ["acp"], "cwd": FOLDER, "kept": printed.len(), "session": SESSION, "note": note }]);
    let calls = record(left);
    block_on(testing::adopt_left());
    let id = id_of(&calls, "adopt");
    printed.iter().for_each(|line| print(id, line));
    let quiet = note["seq"].as_u64().unwrap();
    let again = frames(&calls);
    assert!(again.iter().all(|frame| frame["seq"].as_u64().unwrap() > quiet), "the chat isn't sent what it had");
    assert_eq!(again.last().unwrap()["type"], before.last().unwrap()["type"]);
    call_now("answer", json!({ "session": SESSION, "request": "perm-0", "option": "once" })).unwrap();
    assert_eq!(written(&calls).last().unwrap(), &json!({ "jsonrpc": "2.0", "id": 0, "result": { "outcome": { "outcome": "selected", "optionId": "once" } } }));
}

/// A program of another agent isn't taken over.
#[test]
fn only_its_own_programs_are_taken_over() {
    testing::use_profile(&PROFILE);
    let calls = record(json!([{ "id": "left-0", "program": "agy", "args": ["acp"], "cwd": FOLDER, "kept": 0, "session": SESSION, "note": { "key": "agy-1", "session": SESSION, "folder": FOLDER } }]));
    block_on(testing::adopt_left());
    assert!(!calls.borrow().iter().any(|(method, _)| method == "adopt"));
}

//! The provider against what `agy acp` 1.5.27 really said: `fixtures/live.jsonl` is a session recorded in a scratch folder
//! (a short reply, a file write allowed, one denied, a command cancelled at its permission card, a reply cancelled midway)
//! and `fixtures/load.jsonl` the same session loaded by a new program. Each fixture line is `{dir, msg}`: `out` what the
//! client wrote, `in` what agy printed. The tests make the chat's calls the `out` lines stand for, check the provider
//! writes the same JSON-RPC, and hand it the `in` lines.

use super::*;
use acp::testing::{self, adopt_left, first_key, forget_runs, not_running, stop_if_released};
use serde_json::{Value, json};
use std::{cell::RefCell, rc::Rc};
use wings_plugin::{host::testing as host_testing, task::{self, block_on}};

type Calls = Rc<RefCell<Vec<(String, Value)>>>;

async fn call(method: &str, params: &Value) -> Result<Value, String> {
    testing::use_profile(&PROFILE);
    testing::call(method, params).await
}

const SESSION: &str = "70f9b67f-849a-4e09-aacb-447e9473a545";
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

/// Plays the fixture's lines from `from` up to (not with) the client line `until`: makes the chat's call each `out` line
/// stands for, checks the provider wrote the same, and prints each `in` line.
fn play(calls: &Calls, id: u32, script: &[(bool, Value)], from: usize, until: usize) {
    for (out, msg) in &script[from..until] {
        if !out {
            print(id, msg);
            continue;
        }
        let before = written(calls).len();
        if msg["method"] == "session/prompt" {
            let text = msg["params"]["prompt"][0]["text"].as_str().unwrap();
            call_now("send", json!({ "session": SESSION, "text": text, "files": [], "delivery": "queue" })).unwrap();
        } else if msg["result"]["outcome"]["outcome"] == "selected" {
            let request = format!("perm-{}", msg["id"].as_str().unwrap());
            call_now("answer", json!({ "session": SESSION, "request": request, "option": msg["result"]["outcome"]["optionId"] })).unwrap();
        } else if msg["method"] == "session/cancel" {
            call_now("interrupt", json!({ "session": SESSION })).unwrap();
        } else {
            // The cancelled answers to the cards: `interrupt` wrote them with its cancel.
            continue;
        }
        let wrote = written(calls)[before..].to_vec();
        assert!(wrote.contains(msg), "the provider wrote {wrote:?}, agy was sent {msg}");
    }
}

/// The index of the `nth` client line that matches `what`.
fn line_of(script: &[(bool, Value)], what: impl Fn(&Value) -> bool) -> usize {
    script.iter().position(|(out, msg)| *out && what(msg)).unwrap()
}

fn prompt_line(script: &[(bool, Value)], id: &str) -> usize {
    line_of(script, |msg| msg["id"] == id)
}

#[test]
fn a_start_runs_agy_acp_in_the_folder_and_answers_the_acp_session() {
    let calls = record(Value::Null);
    let script = live();
    started(&calls, &script);
    let spawn = calls.borrow().iter().find(|(method, _)| method == "spawn").unwrap().1.clone();
    assert_eq!((&spawn["program"], &spawn["args"], &spawn["cwd"], &spawn["survive"]), (&json!("agy"), &json!(["acp"]), &json!(FOLDER), &json!(true)));
    // The opening lines are the ones written to agy in the recorded run: initialize, with no client capabilities, then
    // session/new.
    let opening: Vec<Value> = spawn["input"].as_str().unwrap().lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    assert_eq!(opening, vec![script[0].1.clone(), script[2].1.clone()]);
    assert!(frames(&calls).is_empty(), "the chat follows the session only once start answers");
    assert_eq!(call_now("modes", json!({})).unwrap().as_array().unwrap().iter().map(|mode| mode["id"].clone()).collect::<Vec<_>>(), [json!("default"), json!("accept-edits"), json!("auto"), json!("plan")]);
    assert_eq!(call_now("models", json!({})).unwrap()[0]["id"], "gemini-4-hydrogen");
    assert_eq!(call_now("models", json!({})).unwrap()[0]["efforts"], json!(["low", "medium", "high", "xhigh"]));
}

#[test]
fn a_streamed_reply_comes_as_deltas_and_ends_the_turn_with_its_spend() {
    let calls = record(Value::Null);
    let script = live();
    let id = started(&calls, &script);
    play(&calls, id, &script, 4, prompt_line(&script, "prompt-4"));
    let sent = frames(&calls);
    assert_eq!(kinds(&sent), ["session.started", "turn.started", "item.updated", "usage", "session.title", "item.updated", "item.delta", "usage", "item.updated", "turn.done"]);
    assert_eq!((&sent[0]["model"], &sent[0]["mode"], &sent[0]["folder"]), (&json!("gemini-4-hydrogen"), &json!("default"), &json!(FOLDER)));
    assert_eq!((&sent[2]["item"]["kind"], &sent[2]["item"]["text"]), (&json!("user_message"), &json!("say hi in five words")));
    assert_eq!(sent[4]["title"], "Saying Hello In Five Words");
    assert_eq!((&sent[6]["field"], &sent[6]["chunk"], &sent[6]["offset"]), (&json!("text"), &json!("Hi, nice to meet you!"), &json!(0)));
    assert_eq!((&sent[8]["item"]["status"], &sent[8]["item"]["text"]), (&json!("done"), &json!("Hi, nice to meet you!")));
    assert_eq!(sent[7]["context"], json!({ "used": 10263, "window": 1048576 }));
    let done = &sent[9];
    assert_eq!((&done["status"], &done["spend"]), (&json!("completed"), &json!({ "input": 10113, "output": 150, "cache_read": 0, "cache_write": 0 })));
    let seqs: Vec<u64> = sent.iter().map(|frame| frame["seq"].as_u64().unwrap()).collect();
    assert_eq!(seqs, (1..=10).collect::<Vec<_>>());
}

#[test]
fn a_tool_call_waits_on_its_card_and_goes_on_when_allowed_or_fails_when_denied() {
    let calls = record(Value::Null);
    let script = live();
    let id = started(&calls, &script);
    play(&calls, id, &script, 4, line_of(&script, |msg| msg["id"] == "1" && msg["result"].is_object()));
    let card = frames(&calls).into_iter().find(|frame| frame["type"] == "request.opened").unwrap();
    let request = &card["request"];
    assert_eq!((&request["id"], &request["kind"], &request["item"]), (&json!("perm-1"), &json!("permission"), &json!("call_13225924738499627602")));
    assert_eq!((&request["title"], &request["detail"]), (&json!("Antigravity wants to edit a file"), &json!("/work/demo/hello.txt")));
    assert_eq!(request["options"], json!([{ "id": "allow", "label": "Allow", "effect": "allow_once" }, { "id": "deny", "label": "Deny", "effect": "deny" }]));
    let tool = frames(&calls).into_iter().rev().find(|frame| frame["item"]["kind"] == "tool").unwrap();
    assert_eq!((&tool["item"]["name"], &tool["item"]["action"], &tool["item"]["status"]), (&json!("write_file"), &json!("edit"), &json!("pending")));
    assert!(call_now("answer", json!({ "session": SESSION, "request": "perm-1", "option": "always" })).is_err(), "an option agy didn't offer");

    // Allow: the answer agy got in the recorded run, then the call is done with its diff.
    let before = frames(&calls).len();
    play(&calls, id, &script, line_of(&script, |msg| msg["id"] == "1" && msg["result"].is_object()), prompt_line(&script, "prompt-5"));
    let after = frames(&calls)[before..].to_vec();
    assert_eq!((&after[0]["type"], &after[0]["outcome"], &after[0]["option"]), (&json!("request.closed"), &json!("answered"), &json!("allow")));
    let done = after.iter().rev().find(|frame| frame["item"]["kind"] == "tool").unwrap();
    assert_eq!((&done["item"]["status"], &done["item"]["output"]), (&json!("done"), &json!("--- /work/demo/hello.txt\n+++ /work/demo/hello.txt\n+hello")));
    let reply = after.iter().rev().find(|frame| frame["item"]["kind"] == "assistant_message").unwrap();
    assert_eq!(reply["item"]["text"], "Created [hello.txt](file:///work/demo/hello.txt) containing `hello`.");

    // Deny: the call fails with agy's reason.
    let before = frames(&calls).len();
    play(&calls, id, &script, prompt_line(&script, "prompt-5"), prompt_line(&script, "prompt-6"));
    let after = frames(&calls)[before..].to_vec();
    let closed = after.iter().find(|frame| frame["type"] == "request.closed").unwrap();
    assert_eq!((&closed["id"], &closed["option"]), (&json!("perm-2"), &json!("deny")));
    let failed = after.iter().rev().find(|frame| frame["item"]["kind"] == "tool").unwrap();
    assert_eq!(failed["item"]["status"], "failed");
    assert!(failed["item"]["output"].as_str().unwrap().contains("user denied permission for write_file"));
    assert_eq!(after.last().unwrap()["status"], "completed");
}

#[test]
fn stop_cancels_the_card_and_the_turn_ends_interrupted() {
    let calls = record(Value::Null);
    let script = live();
    let id = started(&calls, &script);
    play(&calls, id, &script, 4, prompt_line(&script, "prompt-6"));
    let before = frames(&calls).len();
    let writes = written(&calls).len();
    play(&calls, id, &script, prompt_line(&script, "prompt-6"), prompt_line(&script, "prompt-7"));
    // Stop wrote the cancelled answer to the card with the cancel, as the recorded run did.
    let wrote = written(&calls)[writes..].to_vec();
    assert_eq!(wrote[1..], [json!({ "jsonrpc": "2.0", "id": "3", "result": { "outcome": { "outcome": "cancelled" } } }), json!({ "jsonrpc": "2.0", "method": "session/cancel", "params": { "sessionId": SESSION } })]);
    let after = frames(&calls)[before..].to_vec();
    let closed = after.iter().find(|frame| frame["type"] == "request.closed").unwrap();
    assert_eq!((&closed["id"], &closed["outcome"]), (&json!("perm-3"), &json!("cancelled")));
    assert_eq!(after.iter().rev().find(|frame| frame["item"]["kind"] == "tool").unwrap()["item"]["status"], "failed");
    assert_eq!(after.last().unwrap()["status"], "interrupted");

    // Stop midway through a reply: the reply so far stays, the turn ends interrupted.
    let before = frames(&calls).len();
    play(&calls, id, &script, prompt_line(&script, "prompt-7"), script.len());
    let after = frames(&calls)[before..].to_vec();
    let reply = after.iter().rev().find(|frame| frame["type"] == "item.updated" && frame["item"]["kind"] == "assistant_message").unwrap();
    assert!(reply["item"]["text"].as_str().unwrap().starts_with("1\n2\n3\n"));
    assert_eq!(reply["item"]["status"], "done");
    assert_eq!(after.last().unwrap()["status"], "interrupted");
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
    let items: Vec<(String, String)> = sent.iter().filter(|frame| frame["type"] == "item.updated" && frame["item"]["status"] != "running").map(|frame| (frame["item"]["kind"].as_str().unwrap().to_owned(), frame["item"]["id"].as_str().unwrap().to_owned())).collect();
    let said: Vec<&str> = items.iter().map(|(kind, _)| kind.as_str()).collect();
    assert_eq!(said, ["user_message", "assistant_message", "user_message", "tool", "assistant_message", "user_message", "tool", "user_message", "tool", "user_message", "assistant_message"]);
    let tools: Vec<Value> = sent.iter().filter(|frame| frame["item"]["kind"] == "tool").map(|frame| frame["item"]["status"].clone()).collect();
    assert_eq!(tools, [json!("done"), json!("failed"), json!("failed")]);
    // The chat draws a call with no output as still running: `ls -la`, stopped at its card, gave back nothing.
    let outputs: Vec<Value> = sent.iter().filter(|frame| frame["item"]["kind"] == "tool").map(|frame| frame["item"]["output"].clone()).collect();
    assert_eq!(outputs[2], json!(""), "a finished call says what it gave back, nothing included");
    assert_eq!(sent.last().unwrap()["mode"], "default", "the load's answer names the mode");

    // A chat that follows it anew while it runs is told the same conversation, deltas folded into whole items.
    let before = sent.len();
    call_now("resume", json!({ "session": SESSION })).unwrap();
    let told = frames(&calls)[before..].to_vec();
    assert_eq!(told.last().unwrap()["seq"], sent.last().unwrap()["seq"], "numbered to end where the session stands");
    assert!(told.iter().all(|frame| frame["type"] != "item.delta"));
    assert_eq!(told.iter().filter(|frame| frame["type"] == "item.updated").count(), items.len());
}

#[test]
fn a_program_that_ends_midway_fails_its_turn_and_takes_no_more_messages() {
    let calls = record(Value::Null);
    let script = live();
    started(&calls, &script);
    call_now("send", json!({ "session": SESSION, "text": "hi", "files": [], "delivery": "queue" })).unwrap();
    let key = first_key();
    testing::end(&key, Ok(json!({ "code": 1, "stderr": "panic: lost the connection\n" })));
    let done = frames(&calls).last().unwrap().clone();
    assert_eq!((&done["type"], &done["status"], &done["error"]), (&json!("turn.done"), &json!("failed"), &json!("Antigravity stopped: panic: lost the connection")));
    assert_eq!(call_now("send", json!({ "session": SESSION, "text": "again", "files": [] })), Err(not_running(SESSION)));
}

#[test]
fn a_start_agy_refuses_for_want_of_a_sign_in_says_so_and_stops_it() {
    let calls = record(Value::Null);
    let answer = calling("start", json!({ "folder": FOLDER }));
    let id = id_of(&calls, "spawn");
    print(id, &json!({ "jsonrpc": "2.0", "id": "new-2", "error": { "code": -32000, "message": "Authentication required" } }));
    assert_eq!(answer.borrow_mut().take(), Some(Err("Antigravity isn't signed in. Run agy in a terminal once to sign in, then try again.".into())));
    assert!(calls.borrow().iter().any(|(method, _)| method == "processStop"));
}

/// After a restart the next main takes the program over: Wings replays what it printed, the note brings what the person
/// did, the frames come out as they did, the chat isn't sent again what it had when the note was kept, and what comes
/// after goes on with the same numbers.
#[test]
fn a_program_left_by_the_main_before_is_taken_over_without_sending_the_chat_its_frames_again() {
    // The main before: a session with the first reply, then a message sent whose turn runs.
    let calls = record(Value::Null);
    let script = live();
    let id = started(&calls, &script);
    let second = prompt_line(&script, "prompt-4");
    play(&calls, id, &script, 4, second + 3);
    let before: Vec<Value> = frames(&calls);
    let note = calls.borrow().iter().rev().find(|(method, _)| method == "processNote").unwrap().1["note"].clone();
    let printed: Vec<Value> = script[..second + 3].iter().filter(|(out, _)| !out).map(|(_, msg)| msg.clone()).collect();
    // That main is gone, and with it what watched its program.
    forget_runs();

    let left = json!([{ "id": "left-0", "program": "agy", "args": ["acp"], "cwd": FOLDER, "kept": printed.len(), "session": SESSION, "note": note }]);
    let calls = record(left);
    block_on(adopt_left());
    let id = id_of(&calls, "adopt");
    printed.iter().for_each(|line| print(id, line));
    // What came after the note the main before kept is sent again, numbered as it was, which the chat drops as replays.
    let quiet = note["seq"].as_u64().unwrap();
    let again = frames(&calls);
    assert!(!again.is_empty() && again[0]["seq"].as_u64().unwrap() == quiet + 1, "{again:?}");
    let shape = |frame: &Value| {
        let mut frame = frame.clone();
        frame["item"]["at"] = Value::Null;
        frame
    };
    let had: Vec<Value> = before.iter().filter(|frame| frame["seq"].as_u64().unwrap() > quiet).map(shape).collect();
    assert_eq!(again.iter().map(shape).collect::<Vec<_>>(), had);
    // The turn goes on: agy's next lines come with the numbers after the chat's last.
    play(&calls, id, &script, second + 3, line_of(&script, |msg| msg["id"] == "1" && msg["result"].is_object()));
    let after = frames(&calls)[again.len()..].to_vec();
    assert_eq!(after[0]["seq"].as_u64().unwrap(), before.last().unwrap()["seq"].as_u64().unwrap() + 1);
    assert_eq!(after.last().unwrap()["type"], "request.opened");
    call_now("answer", json!({ "session": SESSION, "request": "perm-1", "option": "allow" })).unwrap();
    assert_eq!(written(&calls).last().unwrap(), &json!({ "jsonrpc": "2.0", "id": "1", "result": { "outcome": { "outcome": "selected", "optionId": "allow" } } }));
}

#[test]
fn a_released_program_stops_after_the_grace_unless_a_chat_goes_on_with_it() {
    let calls = record(Value::Null);
    started(&calls, &live());
    assert_eq!(call_now("release", json!({ "session": SESSION })), Ok(Value::Null));
    call_now("resume", json!({ "session": SESSION })).unwrap();
    stop_if_released(SESSION, 0);
    assert!(!calls.borrow().iter().any(|(method, _)| method == "processStop"), "a chat goes on with it");
    assert_eq!(call_now("release", json!({ "session": SESSION })), Ok(Value::Null));
    stop_if_released(SESSION, 0);
    assert!(calls.borrow().iter().any(|(method, _)| method == "processStop"));
}

/// The frames the whole recorded session comes to, as `fixtures/frames.jsonl` holds them: the chat's Antigravity test
/// draws that file, so the two sides read the same frames. `WINGS_UPDATE_FRAMES=1` writes it anew.
#[test]
fn the_recorded_session_comes_to_the_frames_the_chat_test_draws() {
    let calls = record(Value::Null);
    let script = live();
    let id = started(&calls, &script);
    play(&calls, id, &script, 4, script.len());
    let made: String = frames(&calls).iter().map(|frame| frame.to_string() + "\n").collect();
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/frames.jsonl");
    if std::env::var_os("WINGS_UPDATE_FRAMES").is_some() {
        std::fs::write(path, &made).unwrap();
    }
    assert_eq!(made, std::fs::read_to_string(path).unwrap_or_default());
}

/// `agy acp --login` ends when the person is signed in: the call answers `done` then, and the last line it printed when it
/// didn't.
#[test]
fn signing_in_runs_agy_login_and_says_whether_it_ended_signed_in() {
    let ran = Rc::new(RefCell::new(Vec::new()));
    let (kept, code) = (ran.clone(), Rc::new(RefCell::new(0)));
    let answer = code.clone();
    host_testing::answer(move |method, params| {
        kept.borrow_mut().push((method.to_owned(), params.clone()));
        Ok(json!({ "code": *answer.borrow(), "stdout": "", "stderr": "Login cancelled\n" }))
    });
    assert_eq!(call_now("sign_in", json!({ "folder": FOLDER })), Ok(json!({ "done": true })));
    let (method, params): (String, Value) = ran.borrow()[0].clone();
    assert_eq!((method.as_str(), &params["program"], &params["args"]), ("exec", &json!("agy"), &json!(["acp", "--login"])));
    *code.borrow_mut() = 1;
    assert_eq!(call_now("sign_in", json!({ "folder": FOLDER })), Err("Login cancelled".into()));
}

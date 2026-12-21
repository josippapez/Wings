//! A chat on a provider that streams only `wings.session.v1` frames, as any agent but Claude Code does: the page draws the
//! turn from them alone, and what you do on it goes back as the contract's calls.

use super::{State, with};
use serde_json::{Value, json};
use std::{cell::RefCell, rc::Rc};
use wings_plugin::host;

const PROVIDER: &str = "test-agent/agent";

type Calls = Rc<RefCell<Vec<(String, Value)>>>;

/// Wings with the provider installed: its `start` answers the session `s1`. Every call is kept.
fn wings() -> Calls {
    let calls = Calls::default();
    let kept = calls.clone();
    host::testing::answer(move |method, params| {
        kept.borrow_mut().push((method.to_owned(), params.clone()));
        Ok(match (method, params["method"].as_str()) {
            ("callProvider", Some("start")) => json!({ "session": "s1" }),
            _ => Value::Null,
        })
    });
    calls
}

/// Wings hands the page the provider's frames, as a batch of the session it follows.
fn frames(frames: &[Value]) {
    let batch: Vec<Value> = frames.iter().map(|frame| json!({ "provider": PROVIDER, "frame": frame })).collect();
    host::testing::deliver("sessionFrames", 0, &Value::Array(batch));
    wings_plugin::task::block_on(async {});
}

fn page() -> String {
    with(|c| wings_plugin::ui::tree_json(crate::view::chat_page(c)).to_string())
}

/// The provider calls the chat made, as (method, params).
fn called(calls: &Calls) -> Vec<(String, Value)> {
    calls.borrow().iter().filter(|(method, params)| method == "callProvider" && params["provider"] == PROVIDER).map(|(_, params)| (params["method"].as_str().unwrap_or_default().to_owned(), params["params"].clone())).collect()
}

fn frame(seq: u64, kind: &str, more: Value) -> Value {
    let mut frame = json!({ "session": "s1", "seq": seq, "type": kind });
    frame.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    frame
}

#[test]
fn a_turn_told_only_in_shared_frames_shows_in_the_chat_and_its_answers_go_back_as_calls() {
    let calls = wings();
    crate::link::listen();
    wings_plugin::task::block_on(super::open_with(json!({ "cwd": "/work/shop", "provider": PROVIDER }), json!({})));
    assert_eq!(called(&calls).first(), Some(&("start".to_owned(), json!({ "folder": "/work/shop" }))));
    assert!(calls.borrow().iter().any(|(method, params)| method == "followSession" && params == &json!({ "provider": PROVIDER, "session": "s1" })));
    assert_eq!(with(|c| c.state == State::Running), true);

    let tool = |status: &str, output: Option<&str>| {
        let mut item = json!({ "id": "t1", "kind": "tool", "status": status, "at": 1_000, "name": "run_shell", "action": "run", "title": "cargo test", "input": { "command": "cargo test" } });
        if let Some(output) = output {
            item["output"] = output.into();
        }
        item
    };
    frames(&[
        frame(1, "session.started", json!({ "folder": "/work/shop", "model": "agent-1", "mode": "default" })),
        frame(2, "turn.started", json!({})),
        frame(3, "item.updated", json!({ "item": { "id": "u1", "kind": "user_message", "status": "done", "at": 1_000, "text": "Fix the failing test", "files": [], "delivery": "queue", "from_elsewhere": false } })),
        frame(4, "item.delta", json!({ "id": "a1", "field": "text", "offset": 0, "chunk": "Looking at" })),
        frame(5, "item.delta", json!({ "id": "a1", "field": "text", "offset": 10, "chunk": " the test." })),
        frame(6, "item.updated", json!({ "item": tool("running", None) })),
        frame(7, "request.opened", json!({ "request": {
            "id": "r1", "kind": "permission", "item": "t1", "title": "The agent wants to run a command", "detail": "cargo test --workspace", "feedback": true,
            "options": [
                { "id": "once", "label": "Allow", "effect": "allow_once" },
                { "id": "always", "label": "Always allow", "effect": "allow_always" },
                { "id": "no", "label": "Deny", "effect": "deny" }
            ]
        } })),
    ]);
    let shown = page();
    for said in ["Fix the failing test", "Looking at the test.", "The agent wants to run a command", "cargo test --workspace", "Allow"] {
        assert!(shown.contains(said), "{said:?} isn't on the page: {shown}");
    }
    assert!(with(|c| c.session.working), "a turn runs");

    // Allow goes back as the contract's answer, with the option that allows once.
    super::allow("r1", false);
    wings_plugin::task::block_on(async {});
    assert_eq!(called(&calls).last(), Some(&("answer".to_owned(), json!({ "session": "s1", "request": "r1", "option": "once" }))));

    frames(&[
        frame(8, "request.closed", json!({ "id": "r1", "outcome": "answered", "option": "once" })),
        frame(9, "item.updated", json!({ "item": tool("done", Some("test result: ok. 12 passed")) })),
        frame(10, "tasks", json!({ "items": [
            { "id": "1", "text": "Run the tests", "status": "done" },
            { "id": "2", "text": "Fix the rounding bug", "status": "running", "active": "Fixing the rounding bug" }
        ] })),
        frame(11, "item.updated", json!({ "item": { "id": "a1", "kind": "assistant_message", "status": "done", "at": 2_000, "text": "Looking at the test." } })),
        frame(12, "item.updated", json!({ "item": { "id": "a2", "kind": "assistant_message", "status": "done", "at": 3_000, "text": "Fixed: the test passes now." } })),
        frame(13, "usage", json!({ "context": { "used": 50_000, "window": 200_000 }, "cost": 0.12 })),
        frame(14, "turn.done", json!({ "status": "completed", "duration_ms": 4_200 })),
    ]);
    let shown = page();
    for said in ["Fix the failing test", "Fixed: the test passes now.", "The checklist: 1 of 2 done", "This chat 25%", "Worked for 4s"] {
        assert!(shown.contains(said), "{said:?} isn't on the page: {shown}");
    }
    assert!(shown.contains("Looking at the test.") && !shown.contains("cargo test --workspace"), "the finished turn folds its steps, and its note stays on the trail: {shown}");
    assert!(!shown.contains("The agent wants to run a command"), "the card went once it was answered: {shown}");
    assert!(with(|c| !c.session.working && c.session.context == Some((50_000, 200_000))));
    assert_eq!(with(|c| c.session.id.clone()).as_deref(), Some("s1"));

    // What you type goes as `send`, and Stop as `interrupt`.
    with(|c| c.draft = "Now the docs".into());
    super::send();
    wings_plugin::task::block_on(async {});
    assert_eq!(called(&calls).last(), Some(&("send".to_owned(), json!({ "session": "s1", "text": "Now the docs", "files": [], "pictures": [], "delivery": "queue" }))));
    super::stop();
    wings_plugin::task::block_on(async {});
    assert_eq!(called(&calls).last(), Some(&("interrupt".to_owned(), json!({ "session": "s1" }))));
    assert!(!calls.borrow().iter().any(|(method, _)| method == "processWrite"), "nothing is written as Claude Code's lines");
}

const ANTIGRAVITY_SESSION: &str = "70f9b67f-849a-4e09-aacb-447e9473a545";

/// The frames the Antigravity plugin makes of a session recorded with `agy acp`: its own test checks it makes these.
fn antigravity_frames() -> Vec<Value> {
    include_str!("../../../../antigravity/rust/fixtures/frames.jsonl").lines().map(|line| serde_json::from_str(line).unwrap()).collect()
}

/// Wings with the Antigravity plugin on: its `start` answers the recorded session. Every call is kept.
fn antigravity() -> Calls {
    let calls = Calls::default();
    let kept = calls.clone();
    host::testing::answer(move |method, params| {
        kept.borrow_mut().push((method.to_owned(), params.clone()));
        Ok(match (method, params["method"].as_str()) {
            ("callProvider", Some("start" | "resume")) => json!({ "session": ANTIGRAVITY_SESSION }),
            _ => Value::Null,
        })
    });
    calls
}

fn antigravity_batch(frames: &[Value]) {
    let batch: Vec<Value> = frames.iter().map(|frame| json!({ "provider": crate::link::ANTIGRAVITY, "frame": frame })).collect();
    host::testing::deliver("sessionFrames", 0, &Value::Array(batch));
    wings_plugin::task::block_on(async {});
}

#[test]
fn an_antigravity_session_shows_in_the_chat_and_its_card_is_answered_through_the_plugin() {
    let calls = antigravity();
    crate::link::listen();
    wings_plugin::task::block_on(super::open_with(json!({ "cwd": "/work/demo", "provider": crate::link::ANTIGRAVITY }), json!({})));
    let provider_calls = |calls: &Calls| -> Vec<(String, Value)> {
        calls.borrow().iter().filter(|(method, params)| method == "callProvider" && params["provider"] == crate::link::ANTIGRAVITY).map(|(_, params)| (params["method"].as_str().unwrap_or_default().to_owned(), params["params"].clone())).collect()
    };
    assert_eq!(provider_calls(&calls).first(), Some(&("start".to_owned(), json!({ "folder": "/work/demo" }))));

    let frames = antigravity_frames();
    let card = frames.iter().position(|frame| frame["type"] == "request.opened").unwrap();
    antigravity_batch(&frames[..=card]);
    let shown = page();
    for said in ["say hi in five words", "Hi, nice to meet you!", "Create a file named hello.txt", "Antigravity wants to edit a file", "/work/demo/hello.txt", "Allow", "Deny"] {
        assert!(shown.contains(said), "{said:?} isn't on the page: {shown}");
    }
    super::allow("perm-1", false);
    wings_plugin::task::block_on(async {});
    assert_eq!(provider_calls(&calls).last(), Some(&("answer".to_owned(), json!({ "session": ANTIGRAVITY_SESSION, "request": "perm-1", "option": "allow" }))));

    antigravity_batch(&frames[card + 1..]);
    let shown = page();
    for said in ["Created [hello.txt]", "Count slowly from 1 to 200", "Run the shell command"] {
        assert!(shown.contains(said), "{said:?} isn't on the page: {shown}");
    }
    assert!(!shown.contains("Antigravity wants to"), "every card went once it closed: {shown}");
    assert!(with(|c| !c.session.working && c.session.id.as_deref() == Some(ANTIGRAVITY_SESSION)));
    assert_eq!(with(|c| c.session.title.clone()).as_deref(), Some("Saying Hello In Five Words"));
}

/// A tab that opens again on its saved Antigravity session follows it before it asks to go on with it, and names its
/// folder: the plugin loads the session there and tells the chat its conversation as it does.
#[test]
fn an_antigravity_chat_that_opens_again_follows_its_session_before_it_goes_on_with_it() {
    let calls = antigravity();
    crate::link::listen();
    wings_plugin::task::block_on(super::open_with(json!({ "cwd": "/work/demo", "provider": crate::link::ANTIGRAVITY }), json!({ "sessionId": ANTIGRAVITY_SESSION, "cwd": "/work/demo" })));
    let order: Vec<String> = calls.borrow().iter().filter(|(method, params)| method == "followSession" || (method == "callProvider" && params["provider"] == crate::link::ANTIGRAVITY)).map(|(method, params)| params["method"].as_str().unwrap_or(method).to_owned()).collect();
    assert_eq!(order, ["followSession", "resume", "models"], "the models are asked for once it goes on");
    let resume = calls.borrow().iter().find(|(method, params)| method == "callProvider" && params["method"] == "resume").unwrap().1["params"].clone();
    assert_eq!(resume, json!({ "session": ANTIGRAVITY_SESSION, "folder": "/work/demo" }));
}

/// An Antigravity chat opened with a prompt (`open_chat`) sends it once the session starts, as your first message.
#[test]
fn an_antigravity_chat_opened_with_a_prompt_sends_it_once_its_session_starts() {
    let calls = antigravity();
    crate::link::listen();
    wings_plugin::task::block_on(super::open_with(json!({ "cwd": "/work/demo", "provider": crate::link::ANTIGRAVITY, "prompt": "Review the retry work", "relayed": true }), json!({})));
    let order: Vec<(String, Value)> = calls.borrow().iter().filter(|(method, params)| method == "callProvider" && params["provider"] == crate::link::ANTIGRAVITY).map(|(_, params)| (params["method"].as_str().unwrap_or_default().to_owned(), params["params"].clone())).collect();
    assert_eq!(order[0].0, "start");
    assert_eq!(order[1], ("send".to_owned(), json!({ "session": ANTIGRAVITY_SESSION, "text": "Review the retry work", "files": [], "delivery": "queue" })));
    assert_eq!(order.iter().filter(|(method, _)| method == "send").count(), 1, "sent once");
}

/// An Antigravity chat tells Wings to draw the Antigravity mark on its card in the agents list.
#[test]
fn an_antigravity_chat_names_its_mark_for_the_agents_list() {
    let calls = antigravity();
    crate::link::listen();
    wings_plugin::task::block_on(super::open_with(json!({ "cwd": "/work/demo", "provider": crate::link::ANTIGRAVITY }), json!({})));
    antigravity_batch(&antigravity_frames()[..2]);
    let reported = calls.borrow().iter().rev().find(|(method, params)| method == "setAgent" && !params["agent"].is_null()).map(|(_, params)| params["agent"]["mark"].clone());
    assert_eq!(reported, Some(json!("antigravity")));
}

/// Opens a chat on the provider with a permission card `r1` offering `options` as (id, effect).
fn with_card(options: &[(&str, &str)]) -> Calls {
    let calls = wings();
    crate::link::listen();
    wings_plugin::task::block_on(super::open_with(json!({ "cwd": "/work/shop", "provider": PROVIDER }), json!({})));
    let options: Vec<Value> = options.iter().map(|(id, effect)| json!({ "id": id, "label": id, "effect": effect })).collect();
    frames(&[
        frame(1, "session.started", json!({ "folder": "/work/shop", "model": "agent-1", "mode": "default" })),
        frame(2, "request.opened", json!({ "request": { "id": "r1", "kind": "permission", "title": "Run a command", "options": options } })),
    ]);
    calls
}

#[test]
fn a_deny_picks_the_option_that_denies_and_stops_never_the_first_option() {
    let calls = with_card(&[("go", "allow_once"), ("stop", "deny_and_stop")]);
    super::deny("r1");
    wings_plugin::task::block_on(async {});
    assert_eq!(called(&calls).last(), Some(&("answer".to_owned(), json!({ "session": "s1", "request": "r1", "option": "stop" }))));
}

#[test]
fn a_deny_with_no_option_that_denies_sends_no_answer_and_says_so() {
    let calls = with_card(&[("go", "allow_once")]);
    super::deny("r1");
    wings_plugin::task::block_on(async {});
    assert!(!called(&calls).iter().any(|(method, _)| method == "answer"), "nothing is answered: {:?}", called(&calls));
    let said = with(|c| matches!(c.session.items.last(), Some(crate::session::Item::Error(said)) if said == "Test-agent offers no option to deny this"));
    assert!(said, "the chat says there is no such option");
}

/// What only Claude Code has (an output style, fast mode) goes nowhere for a provider's session: no call, and no "Claude Code
/// didn't get that" error under the chat.
#[test]
fn a_claude_only_action_on_a_providers_session_is_refused_quietly() {
    let calls = with_card(&[("go", "allow_once")]);
    let before = called(&calls);
    super::pick_style("concise");
    super::toggle_fast();
    wings_plugin::task::block_on(async {});
    assert_eq!(called(&calls), before);
    assert!(with(|c| !c.session.items.iter().any(|item| matches!(item, crate::session::Item::Error(_)))));
}

/// An Antigravity chat speaks of Antigravity, and wears its mark, not Claude's: the message box says whom it replies to and
/// the header's ring has the provider's sparkles as a star, where Claude Code's chat has three strokes.
#[test]
fn an_antigravity_chat_replies_to_antigravity_and_wears_no_claude_mark() {
    antigravity();
    host::testing::answer(|method, params| {
        Ok(match (method, params["method"].as_str()) {
            ("providers", _) => json!([{ "provider": crate::link::ANTIGRAVITY, "plugin": "antigravity", "id": "agy", "name": "Antigravity", "icon": "sparkles" }]),
            ("callProvider", Some("start" | "resume")) => json!({ "session": ANTIGRAVITY_SESSION }),
            _ => Value::Null,
        })
    });
    crate::link::listen();
    wings_plugin::task::block_on(super::open_with(json!({ "cwd": "/work/demo", "provider": crate::link::ANTIGRAVITY }), json!({})));
    let frames = antigravity_frames();
    let card = frames.iter().position(|frame| frame["type"] == "request.opened").unwrap();
    antigravity_batch(&frames[..=card]);
    with(|c| c.session.conversation.usage.context = Some(wings_plugin::session_provider::ContextUsage { used: 40, window: 100 }));
    let shown = page();
    assert!(shown.contains("Reply to Antigravity…"), "{shown}");
    assert!(!shown.contains("Reply to Claude"), "{shown}");
    assert!(shown.contains("\"label\":\"Account and limits\""), "the ring stands for the context: {shown}");
    assert!(shown.contains("\"mark\":\"antigravity\""), "the ring wears Antigravity's own mark: {shown}");
    assert!(!shown.contains("[\"line\",{\"strokeWidth\""), "no strokes of Claude's mark: {shown}");
}

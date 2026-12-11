//! The provider against what Cursor's docs say `cursor-agent acp` does (https://cursor.com/docs/cli/acp): there is no
//! recording, as the CLI isn't installed where this was built, so the lines are written by hand from the docs: `authenticate`
//! with `cursor_login` between `initialize` and `session/new`, modes in `modes`, the model as a config option, and the
//! blocking `cursor/*` requests.

use super::*;
use acp::testing;
use serde_json::{Value, json};
use std::{cell::RefCell, rc::Rc};
use wings_plugin::{host::testing as host_testing, task::{self, block_on}};

type Calls = Rc<RefCell<Vec<(String, Value)>>>;

const FOLDER: &str = "/work/demo";

async fn call(method: &str, params: &Value) -> Result<Value, String> {
    testing::use_profile(&PROFILE);
    testing::call(method, params).await
}

fn record() -> Calls {
    let calls = Calls::default();
    let kept = calls.clone();
    host_testing::answer(move |method, params| {
        kept.borrow_mut().push((method.to_owned(), params.clone()));
        Ok(Value::Null)
    });
    calls
}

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

fn print(calls: &Calls, line: &Value) {
    let calls = calls.borrow();
    let token = calls.iter().rev().find(|(name, _)| name == "spawn").unwrap().1["token"].as_str().unwrap().to_owned();
    drop(calls);
    host_testing::deliver("output", token.trim_start_matches("process-").parse().unwrap(), line);
    block_on(async {});
}

fn written(calls: &Calls) -> Vec<Value> {
    let calls = calls.borrow();
    let writes = calls.iter().filter(|(method, _)| method == "processWrite").flat_map(|(_, params)| params["text"].as_str().unwrap().lines().map(str::to_owned).collect::<Vec<_>>());
    writes.map(|line| serde_json::from_str(&line).unwrap()).collect()
}

fn frames(calls: &Calls) -> Vec<Value> {
    calls.borrow().iter().filter(|(method, _)| method == "sendFrame").map(|(_, params)| params["frame"].clone()).collect()
}

/// A session started the way Cursor's docs say it goes: each step waits for the answer to the one before.
fn started(calls: &Calls) {
    let answer = calling("start", json!({ "folder": FOLDER }));
    let spawn = calls.borrow().iter().find(|(method, _)| method == "spawn").unwrap().1.clone();
    assert_eq!((&spawn["program"], &spawn["args"]), (&json!("cursor-agent"), &json!(["acp"])));
    let opening: Vec<Value> = spawn["input"].as_str().unwrap().lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    assert_eq!(opening.len(), 1, "only initialize goes first");
    assert_eq!(opening[0]["params"]["clientCapabilities"], json!({ "_meta": { "parameterizedModelPicker": true } }));

    print(calls, &json!({ "jsonrpc": "2.0", "id": "init-1", "result": { "protocolVersion": 1, "agentCapabilities": { "loadSession": true }, "authMethods": [{ "id": "cursor_login", "name": "Cursor Login" }] } }));
    let wrote = written(calls);
    assert_eq!(wrote.last().unwrap(), &json!({ "jsonrpc": "2.0", "id": "auth-1", "method": "authenticate", "params": { "methodId": "cursor_login", "_meta": null } }));
    assert_eq!(wrote.len(), 1, "no session before the answer to authenticate");

    print(calls, &json!({ "jsonrpc": "2.0", "id": "auth-1", "result": {} }));
    let wrote = written(calls);
    assert_eq!((&wrote[1]["method"], &wrote[1]["params"]["cwd"]), (&json!("session/new"), &json!(FOLDER)));
    print(calls, &json!({ "jsonrpc": "2.0", "id": "new-2", "result": {
        "sessionId": "cur-1",
        "modes": { "currentModeId": "agent", "availableModes": [{ "id": "agent", "name": "Agent" }, { "id": "plan", "name": "Plan" }, { "id": "ask", "name": "Ask" }] },
        "configOptions": [
            { "id": "model", "name": "Model", "category": "model", "type": "select", "currentValue": "auto", "options": [{ "value": "auto", "name": "Auto" }, { "value": "gpt-5", "name": "GPT-5" }] },
            { "id": "fast", "name": "Fast", "category": "model_option", "type": "select", "currentValue": "off", "options": [{ "value": "off", "name": "Off" }] }
        ]
    } }));
    assert_eq!(answer.borrow_mut().take(), Some(Ok(json!({ "session": "cur-1" }))));
}

#[test]
fn a_start_authenticates_with_cursor_login_before_it_asks_for_a_session() {
    let calls = record();
    started(&calls);
    let modes = call_now("modes", json!({})).unwrap();
    assert_eq!(modes.as_array().unwrap().iter().map(|mode| mode["id"].clone()).collect::<Vec<_>>(), [json!("agent"), json!("plan"), json!("ask")]);
    assert_eq!(call_now("models", json!({})).unwrap()[1]["id"], "gpt-5");
    // Modes go through `session/set_mode`, the model through its own config option.
    call_now("set", json!({ "session": "cur-1", "mode": "plan", "model": "gpt-5" })).unwrap();
    let wrote = written(&calls);
    assert_eq!(wrote[2]["method"], "session/set_mode");
    assert_eq!(wrote[2]["params"], json!({ "sessionId": "cur-1", "modeId": "plan" }));
    assert_eq!((&wrote[3]["method"], &wrote[3]["params"]["configId"], &wrote[3]["params"]["value"]), (&json!("session/set_config_option"), &json!("model"), &json!("gpt-5")));
    assert_eq!(frames(&calls)[0]["mode"], "agent");
}

#[test]
fn a_plan_cursor_asks_to_approve_is_a_card_whose_answer_goes_back_in_its_shape() {
    let calls = record();
    started(&calls);
    call_now("send", json!({ "session": "cur-1", "text": "plan it", "files": [], "delivery": "queue" })).unwrap();
    print(&calls, &json!({ "jsonrpc": "2.0", "id": 11, "method": "cursor/create_plan", "params": { "toolCallId": "c1", "name": "Tabs", "plan": "1. Fix.", "todos": [{ "id": "a", "content": "Fix", "status": "pending" }] } }));
    let card = frames(&calls).into_iter().find(|frame| frame["type"] == "request.opened").unwrap();
    assert_eq!((&card["request"]["id"], &card["request"]["kind"]), (&json!("plan-11"), &json!("plan")));
    call_now("answer", json!({ "session": "cur-1", "request": "plan-11", "option": "approve" })).unwrap();
    assert_eq!(written(&calls).last().unwrap(), &json!({ "jsonrpc": "2.0", "id": 11, "result": { "outcome": { "outcome": "accepted" } } }));
    // A request nobody knows is refused, not left hanging.
    print(&calls, &json!({ "jsonrpc": "2.0", "id": 12, "method": "cursor/unheard_of", "params": {} }));
    assert_eq!(written(&calls).last().unwrap()["error"]["code"], -32601);
}

#[test]
fn signing_in_opens_cursor_agent_login_in_a_terminal() {
    let calls = record();
    assert_eq!(call_now("sign_in", json!({ "folder": FOLDER })).unwrap()["done"], false);
    let opened = calls.borrow().iter().find(|(method, _)| method == "openPane").unwrap().1.clone();
    assert_eq!((&opened["command"], &opened["cwd"]), (&json!("cursor-agent login"), &json!(FOLDER)));
}

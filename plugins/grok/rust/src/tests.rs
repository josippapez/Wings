//! The provider against what xAI's docs say `grok agent stdio` does (https://docs.x.ai, Headless & scripting): there is no
//! recording, as Grok Build isn't installed where this was built, so the lines are written by hand from the docs: `initialize`
//! lists the sign-in methods, `authenticate` with `cached_token` (headless) comes before `session/new`, and the turn's usage is
//! in the prompt answer's `_meta.usage`.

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

fn print(calls: &Calls, line: &Value) {
    let token = calls.borrow().iter().rev().find(|(name, _)| name == "spawn").unwrap().1["token"].as_str().unwrap().to_owned();
    host_testing::deliver("output", token.trim_start_matches("process-").parse().unwrap(), line);
    block_on(async {});
}

fn written(calls: &Calls) -> Vec<Value> {
    let calls = calls.borrow();
    let writes = calls.iter().filter(|(method, _)| method == "processWrite").flat_map(|(_, params)| params["text"].as_str().unwrap().lines().map(str::to_owned).collect::<Vec<_>>());
    writes.map(|line| serde_json::from_str(&line).unwrap()).collect()
}

fn init(methods: Value, meta: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": "init-1", "result": { "protocolVersion": 1, "agentCapabilities": { "loadSession": true }, "authMethods": methods, "_meta": meta, "agentInfo": { "name": "grok", "version": "1.0.0" } } })
}

#[test]
fn a_start_authenticates_with_the_cached_token_before_it_asks_for_a_session() {
    let calls = record();
    let answer = calling("start", json!({ "folder": FOLDER }));
    let spawn = calls.borrow().iter().find(|(method, _)| method == "spawn").unwrap().1.clone();
    assert_eq!((&spawn["program"], &spawn["args"]), (&json!("grok"), &json!(["agent", "stdio", "--no-auto-update"])));
    print(&calls, &init(json!([{ "id": "xai.api_key" }, { "id": "cached_token" }, { "id": "grok.com" }]), json!({ "defaultAuthMethodId": "grok.com" })));
    assert_eq!(written(&calls)[0]["params"], json!({ "methodId": "cached_token", "_meta": { "headless": true } }));
    print(&calls, &json!({ "jsonrpc": "2.0", "id": "auth-1", "result": {} }));
    assert_eq!(written(&calls)[1]["method"], "session/new");
    print(&calls, &json!({ "jsonrpc": "2.0", "id": "new-2", "result": { "sessionId": "grok-1", "modes": { "currentModeId": "default", "availableModes": [{ "id": "default", "name": "Default" }] }, "configOptions": [
        { "id": "model", "name": "Model", "category": "model", "type": "select", "currentValue": "grok-build", "options": [{ "value": "grok-build", "name": "Grok Build" }] },
        { "id": "reasoning_effort", "name": "Reasoning", "category": "thought_level", "type": "select", "currentValue": "medium", "options": [{ "value": "low", "name": "Low" }, { "value": "medium", "name": "Medium" }] }
    ] } }));
    assert_eq!(answer.borrow_mut().take(), Some(Ok(json!({ "session": "grok-1" }))));
    // The effort is the option of that category, by its own id.
    let models = call_now_models();
    assert_eq!((&models[0]["efforts"], &models[0]["default_effort"]), (&json!(["low", "medium"]), &json!("medium")));
    let set = calling("set", json!({ "session": "grok-1", "effort": "low" }));
    assert!(set.borrow().is_some());
    let wrote = written(&calls);
    assert_eq!(wrote.last().unwrap()["params"], json!({ "sessionId": "grok-1", "configId": "reasoning_effort", "value": "low" }));
}

fn call_now_models() -> Value {
    let answer = calling("models", json!({}));
    let answer = answer.borrow_mut().take();
    answer.unwrap().unwrap()
}

#[test]
fn without_a_cached_token_the_default_method_is_used_and_without_either_nobody_is_signed_in() {
    let calls = record();
    calling("start", json!({ "folder": FOLDER }));
    print(&calls, &init(json!([{ "id": "grok.com" }]), json!({ "defaultAuthMethodId": "grok.com" })));
    assert_eq!(written(&calls)[0]["params"]["methodId"], "grok.com");

    let calls = record();
    let answer = calling("start", json!({ "folder": FOLDER }));
    print(&calls, &init(json!([{ "id": "xai.api_key" }]), json!({})));
    assert_eq!(answer.borrow_mut().take(), Some(Err("Grok isn't signed in. Run `grok login` in a terminal, then try again.".into())));
    assert!(calls.borrow().iter().any(|(method, _)| method == "processStop"));
}

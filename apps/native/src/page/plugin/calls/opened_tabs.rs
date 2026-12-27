//! `openView`'s `for`: a plugin opens a tab for the agent whose tool call it is answering, and only then.

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::page::{
    plugin::{
        ClaudeCaller,
        testing::{Rig, Seen, WAIT},
    },
    runtime::{
        Reply,
        fake::{self, Cx, Guest},
    },
};

/// A main whose tool `open` asks for a tab `for` the caller (`mode` "caller"), for another one ("other"), or answers at once and
/// asks for one for the caller a moment later ("later"), and answers the tool with what Wings said.
struct Asker {
    asked: HashMap<u32, u32>,
}

impl Guest for Asker {
    fn deliver(&mut self, cx: &mut Cx<'_>, kind: &str, id: u32, text: &str) {
        match kind {
            "tool" => {
                let call: Value = serde_json::from_str(text).unwrap();
                let pane = call["paneId"].as_str().unwrap_or_default().to_owned();
                let ask = |cx: &mut Cx<'_>, caller: &str| cx.call("openView", json!({ "id": "chat", "as": "tab", "for": caller }));
                match call["arguments"]["mode"].as_str() {
                    Some("caller") => drop(self.asked.insert(ask(cx, &pane), id)),
                    Some("other") => drop(self.asked.insert(ask(cx, "tab-99"), id)),
                    _ => {
                        cx.call("toolDone", json!({ "token": id, "text": "done", "isError": false }));
                        cx.save("pane", &json!(pane));
                        cx.later(10);
                    }
                }
            }
            "resolve" | "reject" => match self.asked.remove(&id) {
                Some(token) => drop(cx.call("toolDone", json!({ "token": token, "text": format!("{kind} {text}"), "isError": false }))),
                // The answer to `openView` after the tool was answered; what comes back for `toolDone` and `save` is no news.
                None if kind == "reject" => cx.save("late", &json!(format!("{kind} {text}"))),
                None => {}
            },
            _ => {}
        }
    }

    fn timer(&mut self, cx: &mut Cx<'_>, _: u32) {
        let pane = cx.link().storage(crate::page::runtime::Store::Get("pane".into())).unwrap();
        let pane: String = serde_json::from_str(&pane).unwrap();
        cx.call("openView", json!({ "id": "chat", "as": "tab", "for": pane }));
    }
}

fn rig() -> Rig {
    let rig = Rig::new(json!({ "contributes": { "views": [{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"] }] } }), vec![]);
    rig.host.start_main(&fake::source("main", || Box::new(Asker { asked: HashMap::new() })), |_| {}).unwrap();
    rig
}

/// What the plugin answered Claude for its tool `open`, once its main is up.
fn open(rig: &Rig, mode: &str) -> String {
    let caller = ClaudeCaller { pane_id: Some("tab-7".into()), project: Value::Null, session: Value::Null };
    let started = std::time::Instant::now();
    loop {
        let (reply, answer) = Reply::channel();
        rig.host.run_for_claude("open", json!({ "mode": mode }), &caller, false, reply);
        match answer.wait(WAIT).expect("the plugin answers") {
            Ok(json) => return serde_json::from_str::<Value>(&json).unwrap()["text"].as_str().unwrap().to_owned(),
            Err(still) if still.contains("still starting") && started.elapsed() < WAIT => std::thread::sleep(std::time::Duration::from_millis(20)),
            Err(error) => panic!("{error}"),
        }
    }
}

fn opened(rig: &Rig) -> Vec<crate::page::plugin::OpenView> {
    rig.env.seen().into_iter().filter_map(|seen| if let Seen::OpenView(open) = seen { Some(open) } else { None }).collect()
}

#[test]
fn for_goes_on_to_the_app_while_the_plugin_answers_that_caller() {
    let rig = rig();
    assert_eq!(open(&rig, "caller"), "resolve null");
    let open = opened(&rig);
    assert_eq!(open.len(), 1);
    assert_eq!((open[0].id.as_str(), open[0].place.as_str(), open[0].for_caller.as_deref()), ("chat", "tab", Some("tab-7")));
}

#[test]
fn for_is_refused_outside_a_tool_call_from_that_caller() {
    let rig = rig();
    let refused = open(&rig, "other");
    assert!(refused.starts_with("reject ") && refused.contains("only while it answers a tool call from it"), "{refused}");
    // The call is over by the time main asks for the caller's tab, so that is refused too.
    assert_eq!(open(&rig, "later"), "done");
    let deadline = std::time::Instant::now() + WAIT;
    let late = loop {
        if let Some(late) = rig.root.saved("probe", "late") {
            break late;
        }
        assert!(std::time::Instant::now() < deadline, "main never heard of the refusal");
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    assert!(late.as_str().unwrap().starts_with("reject ") && late.as_str().unwrap().contains("only while it answers"), "{late}");
    assert!(opened(&rig).is_empty(), "nothing was opened");
}

#[test]
fn show_tab_goes_on_to_the_app_only_from_a_tab_page_that_takes_tabs() {
    use crate::page::plugin::{FrameState, StatePlace, testing::Caller};
    let state = FrameState::new(StatePlace::Tab, None, |_| Ok(()));
    let taking = Rig::new(json!({ "contributes": { "ui": ["tabs"] } }), vec![]);
    let page = Caller::in_tab(&taking.host, state.clone());
    assert_eq!(page.call("showTab", json!({ "tab": "12" })), Ok(Value::Null));
    assert_eq!(taking.env.seen(), [Seen::ShowTab("probe".into(), state.frame().unwrap(), 12)]);
    assert!(page.call("showTab", json!({ "tab": 12 })).is_err(), "a tab id is a string");
    assert!(taking.refuses("showTab", json!({ "tab": "12" })).contains("only from a page shown as a tab"));
    let quiet = Rig::new(json!({}), vec![]);
    let page = Caller::in_tab(&quiet.host, state);
    assert!(page.call("showTab", json!({ "tab": "12" })).unwrap_err().contains("doesn't declare tabs"));
    assert!(quiet.env.seen().is_empty());
}

/// `placeTab` moves a tab only right after a click in the page: Wings never moves Claude's browser or switches tabs by itself.
/// A tab it names is one the page opened, from a plugin that takes tabs; without one it is the page's own.
#[test]
fn place_tab_goes_on_to_the_app_only_after_a_click() {
    use crate::page::plugin::{FrameState, StatePlace, testing::Caller};
    let state = FrameState::new(StatePlace::Tab, None, |_| Ok(()));
    let quiet = Rig::new(json!({}), vec![]);
    let page = Caller::in_tab(&quiet.host, state.clone());
    let frame = state.frame().unwrap();
    assert!(page.call("placeTab", json!({ "to": "own" })).unwrap_err().contains("only right after you click"));
    assert_eq!(page.call_after_click("placeTab", json!({ "to": "own" })), Ok(Value::Null));
    assert_eq!(page.call_after_click("placeTab", json!({ "to": "opener" })), Ok(Value::Null));
    assert_eq!(page.call_after_click("placeTab", json!({ "to": "away" })), Ok(Value::Null));
    assert!(page.call_after_click("placeTab", json!({ "to": "elsewhere" })).is_err());
    assert!(page.call_after_click("placeTab", json!({ "tab": "12", "to": "beside" })).unwrap_err().contains("doesn't declare tabs"));
    assert_eq!(quiet.env.seen(), [Seen::PlaceTab("probe".into(), frame, None, "own".into()), Seen::PlaceTab("probe".into(), frame, None, "opener".into()), Seen::PlaceTab("probe".into(), frame, None, "away".into())]);
    let taking = Rig::new(json!({ "contributes": { "ui": ["tabs"] } }), vec![]);
    let page = Caller::in_tab(&taking.host, FrameState::new(StatePlace::Tab, None, |_| Ok(())));
    assert!(page.call_after_click("placeTab", json!({ "tab": 12, "to": "beside" })).is_err(), "a tab id is a string");
    assert_eq!(page.call_after_click("placeTab", json!({ "tab": "12", "to": "beside" })), Ok(Value::Null));
    assert!(matches!(&taking.env.seen()[..], [Seen::PlaceTab(_, _, Some(12), to)] if to == "beside"));
}

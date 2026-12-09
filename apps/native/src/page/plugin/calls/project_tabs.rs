//! `showProjectTab`, `undockProjectTab`, `closeProjectTab` and `openPalette`: a tab's page switches to a tab of its
//! project, gives back a terminal docked in it, closes a tab, or opens the palette, only right after your click or key in it, and only when its plugin
//! declares `projectTabs`.

use serde_json::{Value, json};

use crate::page::plugin::{
    FrameState, StatePlace,
    testing::{Caller, Rig, Seen},
};

fn allowed() -> Rig {
    Rig::new(json!({ "permissions": { "projectTabs": true } }), vec![])
}

#[test]
fn show_project_tab_goes_on_to_the_app_only_after_a_click() {
    let state = FrameState::new(StatePlace::Tab, None, |_| Ok(()));
    let rig = allowed();
    let page = Caller::in_tab(&rig.host, state.clone());
    let refused = page.call("showProjectTab", json!({ "tab": "4" })).unwrap_err();
    assert!(refused.contains("only right after you click"), "{refused}");
    assert!(rig.env.seen().is_empty(), "nothing was switched without a click");
    assert_eq!(page.call_after_click("showProjectTab", json!({ "tab": "4" })), Ok(Value::Null));
    assert_eq!(rig.env.seen(), [Seen::ShowProjectTab("probe".into(), state.frame().unwrap(), 4)]);
    // The click is used up by the call it let through.
    assert!(page.call("showProjectTab", json!({ "tab": "4" })).is_err());
    assert!(page.call_after_click("showProjectTab", json!({ "tab": 4 })).is_err(), "a tab id is a string");
    let main = rig.refuses("showProjectTab", json!({ "tab": "4" }));
    assert!(main.contains("only right after you click"), "{main}");
}

#[test]
fn open_palette_goes_on_to_the_app_with_its_query_only_after_a_click() {
    let rig = allowed();
    let page = Caller::in_tab(&rig.host, FrameState::new(StatePlace::Tab, None, |_| Ok(())));
    assert!(page.call("openPalette", json!({ "query": "build" })).unwrap_err().contains("only right after you click"));
    assert!(rig.env.seen().is_empty());
    assert_eq!(page.call_after_click("openPalette", json!({ "query": "build" })), Ok(Value::Null));
    assert_eq!(page.call_after_click("openPalette", json!({})), Ok(Value::Null));
    assert_eq!(rig.env.seen(), [Seen::OpenPalette("build".into()), Seen::OpenPalette(String::new())]);
}

#[test]
fn both_are_refused_when_the_plugin_does_not_declare_project_tabs() {
    let rig = Rig::new(json!({ "contributes": { "ui": ["tabs"] } }), vec![]);
    let page = Caller::in_tab(&rig.host, FrameState::new(StatePlace::Tab, None, |_| Ok(())));
    let refused = page.call_after_click("showProjectTab", json!({ "tab": "4" })).unwrap_err();
    assert!(refused.contains("doesn't declare projectTabs"), "{refused}");
    let refused = page.call_after_click("openPalette", json!({ "query": "x" })).unwrap_err();
    assert!(refused.contains("doesn't declare projectTabs"), "{refused}");
    assert!(rig.env.seen().is_empty());
}

#[test]
fn undock_project_tab_goes_on_to_the_app_only_after_a_click_and_with_project_tabs() {
    let state = FrameState::new(StatePlace::Tab, None, |_| Ok(()));
    let rig = allowed();
    let page = Caller::in_tab(&rig.host, state.clone());
    let refused = page.call("undockProjectTab", json!({ "tab": "4" })).unwrap_err();
    assert!(refused.contains("only right after you click"), "{refused}");
    assert!(rig.env.seen().is_empty());
    assert_eq!(page.call_after_click("undockProjectTab", json!({ "tab": "4" })), Ok(Value::Null));
    assert_eq!(rig.env.seen(), [Seen::UndockProjectTab("probe".into(), state.frame().unwrap(), 4)]);

    let rig = Rig::new(json!({ "contributes": { "ui": ["tabs"] } }), vec![]);
    let page = Caller::in_tab(&rig.host, FrameState::new(StatePlace::Tab, None, |_| Ok(())));
    let refused = page.call_after_click("undockProjectTab", json!({ "tab": "4" })).unwrap_err();
    assert!(refused.contains("doesn't declare projectTabs"), "{refused}");
    assert!(rig.env.seen().is_empty());
}

#[test]
fn close_project_tab_goes_on_to_the_app_only_after_a_click_and_with_project_tabs() {
    let state = FrameState::new(StatePlace::Tab, None, |_| Ok(()));
    let rig = allowed();
    let page = Caller::in_tab(&rig.host, state.clone());
    let refused = page.call("closeProjectTab", json!({ "tab": "4" })).unwrap_err();
    assert!(refused.contains("close a tab only right after you click"), "{refused}");
    assert!(rig.env.seen().is_empty(), "nothing was closed without a click");
    assert_eq!(page.call_after_click("closeProjectTab", json!({ "tab": "4" })), Ok(Value::Null));
    assert_eq!(rig.env.seen(), [Seen::CloseProjectTab("probe".into(), state.frame().unwrap(), 4)]);
    assert!(page.call_after_click("closeProjectTab", json!({ "tab": 4 })).is_err(), "a tab id is a string");
    let main = rig.refuses("closeProjectTab", json!({ "tab": "4" }));
    assert!(main.contains("only right after you click"), "{main}");

    let rig = Rig::new(json!({ "contributes": { "ui": ["tabs"] } }), vec![]);
    let page = Caller::in_tab(&rig.host, FrameState::new(StatePlace::Tab, None, |_| Ok(())));
    let refused = page.call_after_click("closeProjectTab", json!({ "tab": "4" })).unwrap_err();
    assert!(refused.contains("doesn't declare projectTabs"), "{refused}");
    assert!(rig.env.seen().is_empty());
}

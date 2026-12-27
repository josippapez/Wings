//! The close-tab key closes what has the keyboard: a page docked beside the chat takes it for itself, and a chat at work asks
//! before it closes.

use std::sync::Arc;

use gpui::{TestApp, TestAppWindow};
use serde_json::{Value, json};

use super::{
    Active, Workspace,
    plugin_tests::{open_plugins, said, until},
    views::View,
    views_tests::{set_view},
};
use crate::{
    installed::fixture::Data,
    page::{
        plugin::{OpenView, TabAgent},
        runtime::{
            Reply,
            fake::{self, Cx, Hear, idle},
        },
    },
};

const CLOSE: &str = if cfg!(target_os = "macos") { "cmd-w" } else { "ctrl-shift-w" };

/// A chat page that draws an `OpenedTab` for each tab it hears of, as the Chat view's chat does.
fn chat_page() -> String {
    fake::script("chat", || {
        let mut tabs = Vec::<Value>::new();
        move |cx: &mut Cx<'_>, hear: Hear<'_>| {
            match hear {
                Hear::Start => {}
                Hear::Deliver("tabs", _, text) => tabs = said(text).as_array().unwrap().clone(),
                _ => return,
            }
            let nodes: Vec<Value> = tabs
                .iter()
                .enumerate()
                .map(|(at, tab)| json!({ "id": at + 1, "type": "OpenedTab", "props": { "tab": tab["tab"], "fill": true }, "children": [] }))
                .collect();
            cx.render(&json!({ "id": 0, "type": "#root", "props": {}, "children": nodes }));
        }
    })
}

/// A page that takes the close key for itself and says how often it was pressed, as Browser's does.
fn browser_page() -> String {
    let mut closed = 0;
    fake::page("page", move |event| {
        if let Some(("1:onShortcut", _)) = event {
            closed += 1;
        }
        json!({ "id": 0, "type": "#root", "children": [{ "id": 1, "type": "Page",
            "props": { "shortcuts": ["cmd-w"], "onShortcut": "1:onShortcut" }, "children": [
            { "id": 2, "type": "Slot", "props": { "name": "body" }, "children": [
                { "id": 6, "type": "Text", "children": [{ "id": 7, "type": "#text", "text": format!("Closed {closed}.") }] }] }] }] })
    })
}

/// The Chat view with the chat (`chat`) in front, and a browser tab opened for it and docked beside it.
fn chat_with_browser() -> (Data, TestApp, TestAppWindow<Workspace>, usize, usize) {
    let data = Data::temp();
    let views = json!([{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"], "multiple": true }]);
    data.install_script("chat", json!({ "permissions": { "sessionChat": true }, "contributes": { "ui": ["tabs"], "views": views } }), &idle("main"), &[("chat", &chat_page())], "chat-scope");
    let views = json!([{ "id": "web", "title": "Web", "page": "dist/web.html", "opens": ["tab"], "multiple": true }]);
    data.install_script("browser", json!({ "contributes": { "views": views } }), &idle("main"), &[("web", &browser_page())], "browser-scope");
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    set_view(&mut window, View::Chat);
    let chat = window.update(|w, window, cx| {
        assert!(w.open_plugin_view("chat", "chat", Some(json!({ "n": 1 })), window, cx));
        let chat = w.shown.plugin_tabs.last().unwrap().id;
        w.show(Active::Plugin(chat), window, cx);
        chat
    });
    let plan = OpenView {
        plugin: "browser".into(),
        id: "web".into(),
        place: "tab".into(),
        args: None,
        size: None,
        new_tab: true,
        project: None,
        after: None,
        tab_project: None,
        for_caller: Some("tab".into()),
        by_other: false,
    };
    let (reply, answer) = Reply::channel();
    window.update(|w, window, cx| w.open_view_for_caller(plan, &format!("tab-{chat}"), reply, window, cx));
    answer.wait(std::time::Duration::from_secs(5)).expect("an answer").expect("opened");
    let browser = window.read(|w, _| w.shown.plugin_tabs.iter().find(|tab| tab.opener == Some(chat)).unwrap().id);
    until(&app, &mut window, "the browser never docked", |w| w.shown.plugin_tabs.iter().any(|tab| tab.id == browser));
    for _ in 0..5 {
        app.run_until_parked();
        window.draw();
    }
    assert!(window.read(|w, cx| w.tab_docked(w.shown.plugin_tabs.iter().find(|tab| tab.id == browser).unwrap(), cx)), "it is docked");
    (data, app, window, chat, browser)
}

fn works(window: &mut TestAppWindow<Workspace>, chat: usize, state: &str) {
    window.update(|w, _, _| {
        let agent = TabAgent { state: state.into(), name: "Claude".into(), summary: None, asking: false, session_id: None, account: None, mark: None, opener: None };
        w.shown.plugin_tabs.iter().find(|tab| tab.id == chat).unwrap().state.set_agent(Some(agent)).unwrap();
    });
}

fn open_tabs(window: &TestAppWindow<Workspace>) -> Vec<usize> {
    window.read(|w, _| w.shown.plugin_tabs.iter().map(|tab| tab.id).collect())
}

/// A key the browser docked beside the chat handed Wings (its web view has the keyboard, so Wings' own still reads as the
/// chat's) is the browser's: it hears it, and the chat stays.
#[test]
fn the_close_key_from_a_browser_docked_beside_the_chat_is_the_browsers_and_leaves_the_chat() {
    let (_data, app, mut window, chat, browser) = chat_with_browser();
    let page = window.read(|w, _| w.shown.plugin_tabs.iter().find(|tab| tab.id == browser).unwrap().page.entity_id());
    crate::web::key_from(page);
    window.simulate_keystroke(CLOSE);
    // Its page answers on a thread of its own.
    let text = |window: &TestAppWindow<Workspace>| window.read(|w, cx| w.shown.plugin_tabs.iter().find(|tab| tab.id == browser).unwrap().page.read(cx).text());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while !text(&window).contains("Closed 1.") {
        assert!(std::time::Instant::now() < deadline, "the browser's page didn't hear the key: {:?}", text(&window));
        app.run_until_parked();
        window.draw();
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(open_tabs(&window).contains(&chat), "the chat closed");
    assert_eq!(window.read(|w, _| w.shown.active), Active::Plugin(chat));
}

/// With the chat's agent working, the close key asks first: Cancel keeps the chat, Close closes it. An idle chat closes at once.
#[test]
fn the_close_key_asks_before_it_closes_a_chat_at_work_and_not_an_idle_one() {
    let (_data, app, mut window, chat, _) = chat_with_browser();
    works(&mut window, chat, "working");
    window.simulate_keystroke(CLOSE);
    window.draw();
    assert!(window.read(|w, _| w.close_chat.asking.is_some()), "no question");
    assert!(open_tabs(&window).contains(&chat), "the chat closed before the answer");
    window.update(|w, window, cx| w.cancel_close_chat(window, cx));
    window.draw();
    assert!(window.read(|w, _| w.close_chat.asking.is_none()));
    assert!(open_tabs(&window).contains(&chat), "Cancel closed the chat");

    window.simulate_keystroke(CLOSE);
    window.draw();
    window.update(|w, window, cx| w.confirm_close_chat(window, cx));
    app.run_until_parked();
    window.draw();
    assert!(!open_tabs(&window).contains(&chat), "Close kept the chat");

    // An idle chat in a window of its own closes with no question.
    let (_data, _app, mut window, chat, _) = chat_with_browser();
    works(&mut window, chat, "idle");
    window.simulate_keystroke(CLOSE);
    window.draw();
    assert!(window.read(|w, _| w.close_chat.asking.is_none()), "an idle chat asked");
    assert!(!open_tabs(&window).contains(&chat), "the idle chat stayed");
}

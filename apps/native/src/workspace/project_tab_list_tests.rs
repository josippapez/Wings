//! A tab's page whose plugin declares `projectTabs`: what it hears of its project's tabs and when, and its `showProjectTab`
//! and `openPalette` reaching the window.

use std::{collections::HashMap, sync::Arc};

use gpui::{TestApp, TestAppWindow};
use serde_json::{Value, json};

use super::{
    Active, Workspace,
    plugin_tests::{open_plugins, said, until},
    views::View,
    views_tests::{preview_on, set_view},
};
use crate::{
    agents::{PaneInfo, Scan},
    installed::fixture::Data,
    page::runtime::{
        Reply,
        fake::{self, Cx, Hear, idle},
    },
};

/// A chat page: it saves each list of the project's tabs it hears under `heard`, with how many times it heard, draws only when
/// it starts, and calls what its two buttons say: `openPalette` with `build` (cmd-shift-p), `showProjectTab` of the first
/// terminal it heard of (cmd-shift-y). Each answer is saved under `answers`; when it starts it asks for the palette unclicked.
fn chat_page() -> String {
    fake::script("chat", || {
        let (mut tabs, mut heard, mut answers, mut asked) = (Vec::<Value>::new(), 0, Vec::<Value>::new(), HashMap::<u32, &str>::new());
        move |cx: &mut Cx<'_>, hear: Hear<'_>| match hear {
            Hear::Start => {
                asked.insert(cx.call("openPalette", json!({ "query": "unclicked" })), "unclicked");
                cx.render(&json!({ "id": 0, "type": "#root", "props": {}, "children": [
                    { "id": 1, "type": "Button", "props": { "onClick": "1:onClick", "shortcut": "cmd-shift-p", "label": "Palette" }, "children": [] },
                    { "id": 2, "type": "Button", "props": { "onClick": "2:onClick", "shortcut": "cmd-shift-y", "label": "Terminal" }, "children": [] }] }));
            }
            Hear::Event("1:onClick", _) => drop(asked.insert(cx.call("openPalette", json!({ "query": "build" })), "palette")),
            Hear::Event("2:onClick", _) => {
                let terminal = tabs.iter().find(|tab| tab["kind"] == "terminal").map(|tab| tab["tab"].clone());
                asked.insert(cx.call("showProjectTab", json!({ "tab": terminal })), "show");
            }
            Hear::Deliver("projectTabs", _, text) => {
                tabs = said(text).as_array().unwrap().clone();
                heard += 1;
                cx.save("heard", &json!({ "n": heard, "list": tabs }));
            }
            Hear::Deliver(kind @ ("resolve" | "reject"), id, text) => {
                if let Some(what) = asked.remove(&id) {
                    answers.push(json!([what, kind, text]));
                    cx.save("answers", &Value::Array(answers.clone()));
                }
            }
            _ => {}
        }
    })
}

/// `claude-chat`, whose chat page may see its project's tabs, and `board`, whose page may not.
fn install(data: &Data) {
    let chat = json!([{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"], "multiple": true }]);
    data.install_script("claude-chat", json!({ "permissions": { "projectTabs": true }, "contributes": { "views": chat } }), &idle("main"), &[("chat", &chat_page())], "chat-scope");
    let board = json!([{ "id": "board", "title": "Board", "page": "dist/board.html", "icon": "list", "opens": ["tab"] }]);
    data.install_script("board", json!({ "contributes": { "views": board } }), &idle("main"), &[("board", &chat_page())], "board-scope");
}

fn heard(data: &Data) -> Option<Value> {
    data.saved("claude-chat", "chat-scope", "heard")
}

fn answers(data: &Data) -> Vec<Value> {
    data.saved("claude-chat", "chat-scope", "answers").and_then(|answers| answers.as_array().cloned()).unwrap_or_default()
}

/// The window in `project` with its terminal, a chat and a board after it, the chat in front: the terminal's, chat's and board's ids.
fn open_chat(data: &Data, project: Option<std::path::PathBuf>) -> (TestApp, TestAppWindow<Workspace>, usize, usize, usize) {
    install(data);
    let (app, mut window) = open_plugins(data, &Arc::default(), |config| {
        if let Some(project) = project {
            config.project = project;
        }
    });
    let (terminal, chat, board) = window.update(|w, window, cx| {
        assert!(w.open_plugin_view("claude-chat", "chat", None, window, cx));
        let chat = w.shown.plugin_tabs.last().unwrap().id;
        let board = w.new_plugin_tab("board", "board", None, cx).unwrap();
        w.show(Active::Plugin(chat), window, cx);
        (w.shown.terminals[0].id, chat, board)
    });
    until(&app, &mut window, "the chat never heard its project's tabs", |_| heard(data).is_some_and(|heard| heard["list"].as_array().unwrap().len() == 3));
    (app, window, terminal, chat, board)
}

fn chat_page_renders(window: &TestAppWindow<Workspace>, chat: usize) -> usize {
    window.read(|w, cx| w.shown.plugin_tabs.iter().find(|tab| tab.id == chat).unwrap().page.read(cx).renders())
}

fn press(window: &TestAppWindow<Workspace>, chat: usize, key: &'static str) {
    let key = gpui::Keystroke::parse(key).unwrap();
    assert!(window.read(|w, cx| w.shown.plugin_tabs.iter().find(|tab| tab.id == chat).unwrap().page.read(cx).press_shortcut(&key)));
}

#[test]
fn a_chat_page_hears_its_projects_tabs_in_strip_order_with_its_own_current() {
    let data = Data::temp();
    let (_app, window, terminal, chat, board) = open_chat(&data, None);
    let title = window.read(|w, _| w.steady_pane_title(w.shown.terminals[0].focused).to_string());
    assert_eq!(
        heard(&data).unwrap()["list"],
        json!([
            { "tab": terminal.to_string(), "kind": "terminal", "title": title, "state": null, "running": [], "current": false },
            { "tab": chat.to_string(), "kind": "chat", "plugin": "claude-chat", "view": "chat", "title": "Chat", "state": null, "running": [], "current": true },
            { "tab": board.to_string(), "kind": "page", "plugin": "board", "view": "board", "title": "Board", "icon": "list", "state": null, "running": [], "current": false },
        ])
    );
    assert_eq!(data.saved("board", "board-scope", "heard"), None, "a plugin that doesn't declare projectTabs hears nothing");
}

/// Window draws and scans that change nothing tell the page nothing and draw it not once; a program starting in the
/// terminal tells it once, and hearing it draws the page not once.
#[test]
fn only_a_change_is_sent_and_the_page_never_draws_for_it() {
    let data = Data::temp();
    let (app, mut window, terminal, chat, _) = open_chat(&data, None);
    let pane = window.read(|w, _| w.shown.terminals[0].focused);
    let scan = |busy: bool| Scan {
        agents: Vec::new(),
        panes: HashMap::from([(pane.to_string(), PaneInfo { command: "node".into(), cwd: None, busy })]),
    };
    window.update(|w, _, cx| w.apply(scan(false), cx));
    until(&app, &mut window, "the chat never heard the terminal's program", |_| heard(&data).unwrap()["list"][0]["title"] == "node");
    for _ in 0..5 {
        app.run_until_parked();
        window.draw();
    }
    let (told, renders) = (heard(&data).unwrap()["n"].as_u64().unwrap(), chat_page_renders(&window, chat));
    for _ in 0..20 {
        window.update(|w, _, cx| w.apply(scan(false), cx));
        app.run_until_parked();
        window.draw();
    }
    assert_eq!(heard(&data).unwrap()["n"], told, "nothing changed, so nothing was sent");
    assert_eq!(chat_page_renders(&window, chat), renders, "the page drew for draws that changed nothing");
    // A scan's flip draws the window's tab strip again, which draws the page once whether it is told or not (measured with
    // the sync off), so the program starts unseen by the window here: what the page is told is all that could draw it.
    window.update(|w, _, cx| {
        w.pane_info.get_mut(&pane).unwrap().busy = true;
        w.sync_project_tabs(cx);
    });
    until(&app, &mut window, "the chat never heard the terminal is running", |_| heard(&data).unwrap()["list"][0]["running"] == json!(["node"]));
    for _ in 0..20 {
        window.update(|w, _, cx| w.apply(scan(true), cx));
        app.run_until_parked();
        window.draw();
    }
    assert_eq!(heard(&data).unwrap()["n"], told + 1, "one message for the one change");
    assert_eq!(heard(&data).unwrap()["list"][0]["tab"], terminal.to_string());
    assert_eq!(chat_page_renders(&window, chat), renders, "the page drew for what it was told");
}

/// What Wings answered the chat `chat`'s `showProjectTab` for `tab`.
fn show(window: &mut TestAppWindow<Workspace>, chat: usize, tab: usize) -> Result<String, String> {
    let (reply, answer) = Reply::channel();
    window.update(|w, window, cx| {
        let frame = w.shown.plugin_tabs.iter().find(|shown| shown.id == chat).and_then(|shown| shown.state.frame()).expect("the chat's frame");
        w.show_project_tab("claude-chat", frame, tab as u64, reply, window, cx)
    });
    answer.wait(std::time::Duration::from_secs(5)).expect("an answer")
}

#[test]
fn a_click_shows_a_terminal_of_the_project_from_the_chat_view_in_the_terminals_view() {
    let data = Data::temp();
    let (app, mut window, terminal, chat, _) = open_chat(&data, None);
    preview_on(&mut window);
    set_view(&mut window, View::Chat);
    window.update(|w, window, cx| w.show(Active::Plugin(chat), window, cx));
    assert_eq!(window.read(|w, _| (w.view(), w.shown.active)), (View::Chat, Active::Plugin(chat)));
    press(&window, chat, "cmd-shift-y");
    until(&app, &mut window, "the terminal never came to the front", |w| w.shown.active == Active::Terminal(terminal));
    assert_eq!(window.read(|w, _| w.view()), View::Terminals);
    assert!(answers(&data).contains(&json!(["show", "resolve", "null"])), "{:?}", answers(&data));
}

#[test]
fn a_tab_of_another_project_is_refused() {
    let dir = std::env::temp_dir().join(format!("wings-project-tabs-{}", std::process::id()));
    let (alpha, beta) = (dir.join("alpha"), dir.join("beta"));
    std::fs::create_dir_all(&alpha).unwrap();
    std::fs::create_dir_all(&beta).unwrap();
    let data = Data::temp();
    let (_app, mut window, _, chat, board) = open_chat(&data, Some(alpha.clone()));
    let elsewhere = window.update(|w, window, cx| {
        w.switch_project(beta.clone(), window, cx);
        let id = w.shown.terminals[0].id;
        w.switch_project(alpha.clone(), window, cx);
        w.show(Active::Plugin(chat), window, cx);
        id
    });
    let refused = show(&mut window, chat, elsewhere).expect_err("a tab of beta");
    assert!(refused.contains("isn't a tab of this page's project"), "{refused}");
    assert_eq!(window.read(|w, _| (w.config.project.clone(), w.shown.active)), (alpha, Active::Plugin(chat)), "nothing was shown");
    show(&mut window, chat, board).expect("a tab of its own project");
    assert_eq!(window.read(|w, _| w.shown.active), Active::Plugin(board));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_click_opens_the_palette_with_the_query_and_nothing_else_does() {
    let data = Data::temp();
    let (app, mut window, _, chat, _) = open_chat(&data, None);
    let unclicked = answers(&data).into_iter().find(|answer| answer[0] == "unclicked").expect("the unclicked call was answered");
    assert_eq!(unclicked[1], "reject");
    assert!(unclicked[2].as_str().unwrap().contains("only right after you click"), "{unclicked}");
    assert!(window.read(|w, _| w.palette.is_none()), "nothing opened the palette without a click");
    press(&window, chat, "cmd-shift-p");
    until(&app, &mut window, "the palette never opened", |w| w.palette.is_some());
    assert_eq!(window.read(|w, cx| w.palette.as_ref().unwrap().field.read(cx).text.clone()), "build");
}

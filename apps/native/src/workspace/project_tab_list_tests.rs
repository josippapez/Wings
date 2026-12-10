//! A tab's page whose plugin declares `projectTabs`: what it hears of its project's tabs and when, and its `showProjectTab`,
//! `undockProjectTab`, `closeProjectTab` and `openPalette` reaching the window.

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
                    { "id": 2, "type": "Button", "props": { "onClick": "2:onClick", "shortcut": "cmd-shift-y", "label": "Terminal" }, "children": [] },
                    { "id": 3, "type": "Button", "props": { "onClick": "3:onClick", "shortcut": "cmd-shift-n", "label": "New terminal" }, "children": [] }] }));
            }
            Hear::Event("1:onClick", _) => drop(asked.insert(cx.call("openPalette", json!({ "query": "build" })), "palette")),
            Hear::Event("2:onClick", _) => {
                let terminal = tabs.iter().find(|tab| tab["kind"] == "terminal").map(|tab| tab["tab"].clone());
                asked.insert(cx.call("showProjectTab", json!({ "tab": terminal })), "show");
            }
            Hear::Event("3:onClick", _) => {
                asked.insert(cx.call("openPane", json!({ "command": null, "args": [], "cwd": null, "placement": "beside" })), "open");
            }
            Hear::Deliver("terminals", _, text) => cx.save("terminals", &said(text)),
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

/// `chat`, whose chat page may see its project's tabs, and draws terminals when `terminals`, and `board`, whose page
/// may not.
pub(super) fn install(data: &Data, terminals: bool) {
    let chat = json!([{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"], "multiple": true }]);
    let ui = if terminals { json!(["terminals"]) } else { json!([]) };
    data.install_script("chat", json!({ "permissions": { "projectTabs": true, "sessionChat": true, "panes": [] }, "contributes": { "ui": ui, "views": chat } }), &idle("main"), &[("chat", &chat_page())], "chat-scope");
    let board = json!([{ "id": "board", "title": "Board", "page": "dist/board.html", "icon": "list", "opens": ["tab"] }]);
    data.install_script("board", json!({ "contributes": { "views": board } }), &idle("main"), &[("board", &chat_page())], "board-scope");
}

pub(super) fn heard(data: &Data) -> Option<Value> {
    data.saved("chat", "chat-scope", "heard")
}

fn answers(data: &Data) -> Vec<Value> {
    data.saved("chat", "chat-scope", "answers").and_then(|answers| answers.as_array().cloned()).unwrap_or_default()
}

/// The window in `project` with its terminal, a chat (drawing terminals when `terminals`) and a board after it, the chat in
/// front: the terminal's, chat's and board's ids.
pub(super) fn open_chat(data: &Data, project: Option<std::path::PathBuf>, terminals: bool) -> (TestApp, TestAppWindow<Workspace>, usize, usize, usize) {
    install(data, terminals);
    let (app, mut window) = open_plugins(data, &Arc::default(), |config| {
        if let Some(project) = project {
            config.project = project;
        }
    });
    let (terminal, chat, board) = window.update(|w, window, cx| {
        assert!(w.open_plugin_view("chat", "chat", None, window, cx));
        let chat = w.shown.plugin_tabs.last().unwrap().id;
        let board = w.new_plugin_tab("board", "board", None, cx).unwrap();
        w.show(Active::Plugin(chat), window, cx);
        (w.shown.terminals[0].id, chat, board)
    });
    until(&app, &mut window, "the chat never heard its project's tabs", |_| heard(data).is_some_and(|heard| heard["list"].as_array().unwrap().len() == 3));
    (app, window, terminal, chat, board)
}

pub(super) fn chat_page_renders(window: &TestAppWindow<Workspace>, chat: usize) -> usize {
    window.read(|w, cx| w.shown.plugin_tabs.iter().find(|tab| tab.id == chat).unwrap().page.read(cx).renders())
}

/// Presses `key` in the chat's page once it has drawn the button that takes it: hearing the tabs can come before the page's
/// first drawing reaches the window.
fn press(app: &TestApp, window: &mut TestAppWindow<Workspace>, chat: usize, key: &'static str) {
    let key = gpui::Keystroke::parse(key).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while !window.read(|w, cx| w.shown.plugin_tabs.iter().find(|tab| tab.id == chat).unwrap().page.read(cx).press_shortcut(&key)) {
        assert!(std::time::Instant::now() < deadline, "the page never took {key:?}");
        app.run_until_parked();
        window.draw();
    }
}

#[test]
fn a_chat_page_hears_its_projects_tabs_in_strip_order_with_its_own_current() {
    let data = Data::temp();
    let (_app, window, terminal, chat, board) = open_chat(&data, None, false);
    let title = window.read(|w, _| w.steady_pane_title(w.shown.terminals[0].focused).to_string());
    assert_eq!(
        heard(&data).unwrap()["list"],
        json!([
            { "tab": terminal.to_string(), "kind": "terminal", "title": title, "state": null, "running": [], "current": false },
            { "tab": chat.to_string(), "kind": "chat", "plugin": "chat", "view": "chat", "title": "Chat", "state": null, "running": [], "current": true },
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
    let (app, mut window, terminal, chat, _) = open_chat(&data, None, false);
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
        w.show_project_tab("chat", frame, tab as u64, reply, window, cx)
    });
    answer.wait(std::time::Duration::from_secs(5)).expect("an answer")
}

/// A page that doesn't draw terminals has nowhere to dock one, so the terminal is shown in the Terminals view, as before.
#[test]
fn a_click_shows_a_terminal_of_the_project_from_the_chat_view_in_the_terminals_view() {
    let data = Data::temp();
    let (app, mut window, terminal, chat, _) = open_chat(&data, None, false);
    preview_on(&mut window);
    set_view(&mut window, View::Chat);
    window.update(|w, window, cx| w.show(Active::Plugin(chat), window, cx));
    assert_eq!(window.read(|w, _| (w.view(), w.shown.active)), (View::Chat, Active::Plugin(chat)));
    press(&app, &mut window, chat, "cmd-shift-y");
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
    let (_app, mut window, _, chat, board) = open_chat(&data, Some(alpha.clone()), false);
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
    let (app, mut window, _, chat, _) = open_chat(&data, None, false);
    let unclicked = answers(&data).into_iter().find(|answer| answer[0] == "unclicked").expect("the unclicked call was answered");
    assert_eq!(unclicked[1], "reject");
    assert!(unclicked[2].as_str().unwrap().contains("only right after you click"), "{unclicked}");
    assert!(window.read(|w, _| w.palette.is_none()), "nothing opened the palette without a click");
    press(&app, &mut window, chat, "cmd-shift-p");
    until(&app, &mut window, "the palette never opened", |w| w.palette.is_some());
    assert_eq!(window.read(|w, cx| w.palette.as_ref().unwrap().field.read(cx).text.clone()), "build");
}

/// What Wings answered the chat `chat`'s `undockProjectTab` for `tab`.
fn undock(window: &mut TestAppWindow<Workspace>, chat: usize, tab: usize) -> Result<String, String> {
    let (reply, answer) = Reply::channel();
    window.update(|w, _, cx| {
        let frame = w.shown.plugin_tabs.iter().find(|shown| shown.id == chat).and_then(|shown| shown.state.frame()).expect("the chat's frame");
        w.undock_project_tab("chat", frame, tab as u64, reply, cx)
    });
    answer.wait(std::time::Duration::from_secs(5)).expect("an answer")
}

/// The Chat view with the chat `chat` in front.
pub(super) fn in_chat_view(window: &mut TestAppWindow<Workspace>, chat: usize) {
    preview_on(window);
    set_view(window, View::Chat);
    window.update(|w, window, cx| w.show(Active::Plugin(chat), window, cx));
}

fn terminals_heard(data: &Data) -> Value {
    data.saved("chat", "chat-scope", "terminals").unwrap_or(Value::Null)
}

/// In the Chat view a click on a terminal lends it to the chat: the window stays in Chat with the chat in front, the
/// answer says it docked, and the chat hears it among its terminals and as docked in its project's tabs. Giving it
/// back takes it out of both.
#[test]
fn a_terminal_picked_in_the_chat_view_docks_in_the_chat_until_it_is_given_back() {
    let data = Data::temp();
    let (app, mut window, terminal, chat, _) = open_chat(&data, None, true);
    in_chat_view(&mut window, chat);
    let pane = window.read(|w, _| w.shown.terminals[0].focused);
    let title = window.read(|w, _| w.steady_pane_title(pane).to_string());
    press(&app, &mut window, chat, "cmd-shift-y");
    until(&app, &mut window, "the chat never heard of its docked terminal", |_| terminals_heard(&data).as_array().is_some_and(|list| !list.is_empty()));
    assert_eq!(window.read(|w, _| (w.view(), w.shown.active)), (View::Chat, Active::Plugin(chat)));
    assert!(answers(&data).contains(&json!(["show", "resolve", "{\"docked\":true}"])), "{:?}", answers(&data));
    assert_eq!(
        terminals_heard(&data),
        json!([{ "paneId": pane.to_string(), "title": title, "running": false, "lent": true, "tab": terminal.to_string(), "agent": false }])
    );
    until(&app, &mut window, "the chat never heard the terminal is docked", |_| heard(&data).unwrap()["list"][0]["docked"] == true);
    assert!(window.read(|w, _| w.shown_terminal_panes().contains(&pane)), "it is on screen in the chat");

    assert_eq!(undock(&mut window, chat, terminal), Ok("null".into()));
    until(&app, &mut window, "the chat still heard of the terminal", |_| terminals_heard(&data) == json!([]));
    until(&app, &mut window, "the chat still heard it docked", |_| heard(&data).unwrap()["list"][0].get("docked").is_none());
    assert!(window.read(|w, _| w.shown.lent.is_empty() && !w.shown_terminal_panes().contains(&pane)));
}

/// A new terminal the chat opens "beside" in the Chat view is lent to the chat: the window stays in Chat with the chat in
/// front, instead of switching to the Terminals view to show it.
#[test]
fn a_terminal_the_chat_opens_beside_itself_in_the_chat_view_stays_in_the_chat() {
    let data = Data::temp();
    let (app, mut window, terminal, chat, _) = open_chat(&data, None, true);
    in_chat_view(&mut window, chat);
    press(&app, &mut window, chat, "cmd-shift-n");
    until(&app, &mut window, "the terminal never opened", |w| w.shown.terminals.len() == 2);
    assert_eq!(window.read(|w, _| (w.view(), w.shown.active)), (View::Chat, Active::Plugin(chat)));
    let opened = window.read(|w, _| w.shown.terminals.iter().map(|t| t.id).find(|id| *id != terminal).unwrap());
    assert_eq!(window.read(|w, _| w.shown.lent.get(&opened).copied()), Some(chat), "the new terminal is lent to the chat");
    until(&app, &mut window, "the chat never heard of its terminal", |_| terminals_heard(&data).as_array().is_some_and(|list| !list.is_empty()));
}

/// A lent terminal is drawn once: in the chat's place for terminals while the chat is in front, in the strip's while its
/// tab is, and by neither while another tab is.
#[test]
fn a_lent_terminal_is_drawn_by_the_chat_or_the_strip_never_both() {
    let data = Data::temp();
    let (_app, mut window, terminal, chat, board) = open_chat(&data, None, true);
    in_chat_view(&mut window, chat);
    show(&mut window, chat, terminal).expect("docked");
    let pane = window.read(|w, _| w.shown.terminals[0].focused);
    let drawn = |window: &mut TestAppWindow<Workspace>| {
        window.update(|w, _, cx| {
            let page = w.page_terminals_layer(cx).iter().any(|(slot, _)| *slot == crate::page::terminal_slot(pane));
            let strip = w.tab_terminals(cx).iter().any(|(slot, _)| *slot == super::pane_card::terminal_slot(pane));
            (page, strip)
        })
    };
    assert_eq!(drawn(&mut window), (true, false), "the chat in front draws it");
    window.update(|w, window, cx| w.show(Active::Plugin(board), window, cx));
    assert_eq!(drawn(&mut window), (false, false), "another page in front draws it nowhere");
    set_view(&mut window, View::Terminals);
    window.update(|w, window, cx| w.show(Active::Terminal(terminal), window, cx));
    assert_eq!(drawn(&mut window), (false, true), "its tab in front draws it in the strip");
    assert!(window.read(|w, _| w.shown_terminal_panes().contains(&pane)));
    window.update(|w, window, cx| w.show(Active::Plugin(chat), window, cx));
    assert_eq!(drawn(&mut window), (true, false), "the chat in front draws it again");
}

/// Closing the terminal tab, or the chat it is lent to, ends the lend; the shell of a lent tab outlives the chat.
#[test]
fn closing_the_terminal_or_the_chat_ends_the_lend() {
    let data = Data::temp();
    let (app, mut window, terminal, chat, _) = open_chat(&data, None, true);
    in_chat_view(&mut window, chat);
    show(&mut window, chat, terminal).expect("docked");
    window.update(|w, window, cx| w.close_tab_of(Active::Terminal(terminal), window, cx));
    assert!(window.read(|w, _| w.shown.lent.is_empty()));
    until(&app, &mut window, "the chat still heard of the closed terminal", |_| terminals_heard(&data) == json!([]));

    let (other, pane) = window.update(|w, window, cx| {
        w.new_terminal(window, cx);
        let tab = w.shown.terminals.last().unwrap();
        let ids = (tab.id, tab.focused);
        w.show(Active::Plugin(chat), window, cx);
        ids
    });
    show(&mut window, chat, other).expect("docked");
    window.update(|w, window, cx| {
        let index = w.shown.plugin_tabs.iter().position(|tab| tab.id == chat).unwrap();
        w.close_plugin_tab(index, window, cx);
    });
    window.read(|w, _| {
        assert!(w.shown.lent.is_empty(), "the chat closed");
        assert!(w.panes.contains_key(&pane) && w.shown.terminals.iter().any(|tab| tab.id == other), "the terminal goes on in its tab");
    });
}

/// A terminal picked in a second chat moves there: the last chat to pick it has it.
#[test]
fn the_last_chat_to_pick_a_terminal_has_it() {
    let data = Data::temp();
    let (_app, mut window, terminal, chat, _) = open_chat(&data, None, true);
    in_chat_view(&mut window, chat);
    let second = window.update(|w, window, cx| {
        assert!(w.open_plugin_view("chat", "chat", None, window, cx));
        w.shown.plugin_tabs.iter().filter(|tab| tab.plugin == "chat").last().unwrap().id
    });
    assert_ne!(second, chat);
    show(&mut window, chat, terminal).expect("docked in the first");
    assert_eq!(show(&mut window, second, terminal), Ok("{\"docked\":true}".into()));
    let pane = window.read(|w, _| w.shown.terminals[0].focused);
    window.read(|w, _| {
        assert_eq!(w.lent_panes_of(second), [(terminal, pane)]);
        assert!(w.lent_panes_of(chat).is_empty());
    });
    assert_eq!(undock(&mut window, chat, terminal), Ok("null".into()));
    assert_eq!(window.read(|w, _| w.lent_panes_of(second)), [(terminal, pane)], "the first chat can't give back what it no longer has");
}

/// The lend is the project's: it is put away with the project and is there when the project is shown again.
#[test]
fn a_lend_lasts_through_another_project_on_screen() {
    let dir = std::env::temp_dir().join(format!("wings-project-lend-{}", std::process::id()));
    let (alpha, beta) = (dir.join("alpha"), dir.join("beta"));
    std::fs::create_dir_all(&alpha).unwrap();
    std::fs::create_dir_all(&beta).unwrap();
    let data = Data::temp();
    let (_app, mut window, terminal, chat, _) = open_chat(&data, Some(alpha.clone()), true);
    in_chat_view(&mut window, chat);
    show(&mut window, chat, terminal).expect("docked");
    window.update(|w, window, cx| {
        w.switch_project(beta.clone(), window, cx);
        assert!(w.lent_panes_of(chat).is_empty(), "beta lends nothing");
        w.switch_project(alpha.clone(), window, cx);
    });
    assert_eq!(window.read(|w, _| w.shown.lent.get(&terminal).copied()), Some(chat));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A chat page that draws each terminal Wings tells it of, as Claude chat's does.
fn drawing_page() -> String {
    fake::script("chat", || {
        |cx: &mut Cx<'_>, hear: Hear<'_>| {
            if let Hear::Deliver("terminals", _, text) = hear {
                let nodes: Vec<Value> = said(text)
                    .as_array()
                    .unwrap()
                    .iter()
                    .enumerate()
                    .map(|(at, pane)| json!({ "id": at + 1, "type": "Terminal", "props": { "pane": pane["paneId"], "height": 200 }, "children": [] }))
                    .collect();
                cx.render(&json!({ "id": 0, "type": "#root", "props": {}, "children": nodes }));
            }
        }
    })
}

/// Close Pane in a chat never ends the shell of a terminal lent to it, even with the keys in it.
#[test]
fn close_pane_never_takes_a_lent_terminal() {
    let data = Data::temp();
    let views = json!([{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"] }]);
    data.install_script("drawn", json!({ "permissions": { "projectTabs": true }, "contributes": { "ui": ["terminals"], "views": views } }), &idle("main"), &[("chat", &drawing_page())], "drawn-scope");
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    let (terminal, chat) = window.update(|w, window, cx| {
        assert!(w.open_plugin_view("drawn", "chat", None, window, cx));
        (w.shown.terminals[0].id, w.shown.plugin_tabs.last().unwrap().id)
    });
    in_chat_view(&mut window, chat);
    let (reply, answer) = Reply::channel();
    window.update(|w, window, cx| {
        let frame = w.shown.plugin_tabs.iter().find(|shown| shown.id == chat).and_then(|shown| shown.state.frame()).unwrap();
        w.show_project_tab("drawn", frame, terminal as u64, reply, window, cx)
    });
    assert_eq!(answer.wait(std::time::Duration::from_secs(5)).unwrap(), Ok("{\"docked\":true}".into()));
    let pane = window.read(|w, _| w.shown.terminals[0].focused);
    for _ in 0..5 {
        app.run_until_parked();
        window.draw();
    }
    use gpui::Focusable as _;
    // Under a full parallel run the pane may not be drawn yet, and an undrawn pane can't take the keys.
    for _ in 0..20 {
        window.update(|w, window, cx| w.terminal(pane).unwrap().focus_handle(cx).focus(window, cx));
        app.run_until_parked();
        window.draw();
        if window.update(|w, window, cx| w.terminal(pane).unwrap().focus_handle(cx).contains_focused(window, cx)) {
            break;
        }
    }
    window.update(|w, window, cx| {
        assert!(w.terminal(pane).unwrap().focus_handle(cx).contains_focused(window, cx), "the lent terminal has the keys");
        assert_eq!(w.focused_page_terminal(window, cx), None);
    });
}

/// What Wings answered the chat `chat`'s `closeProjectTab` for `tab`.
fn close(window: &mut TestAppWindow<Workspace>, chat: usize, tab: usize) -> Result<String, String> {
    let (reply, answer) = Reply::channel();
    window.update(|w, window, cx| {
        let frame = w.shown.plugin_tabs.iter().find(|shown| shown.id == chat).and_then(|shown| shown.state.frame()).expect("the chat's frame");
        w.close_project_tab("chat", frame, tab as u64, reply, window, cx)
    });
    answer.wait(std::time::Duration::from_secs(5)).expect("an answer")
}

/// A chat closes a page and a terminal lent to it as the strip's close button would, the lend with it, and stays in
/// front; its own tab and a tab of another project are refused.
#[test]
fn a_chat_closes_another_tab_of_its_project_but_not_its_own() {
    let dir = std::env::temp_dir().join(format!("wings-close-project-tabs-{}", std::process::id()));
    let (alpha, beta) = (dir.join("alpha"), dir.join("beta"));
    std::fs::create_dir_all(&alpha).unwrap();
    std::fs::create_dir_all(&beta).unwrap();
    let data = Data::temp();
    let (app, mut window, terminal, chat, board) = open_chat(&data, Some(alpha.clone()), true);
    let elsewhere = window.update(|w, window, cx| {
        w.switch_project(beta.clone(), window, cx);
        let id = w.shown.terminals[0].id;
        w.switch_project(alpha.clone(), window, cx);
        id
    });
    in_chat_view(&mut window, chat);

    let refused = close(&mut window, chat, chat).expect_err("its own tab");
    assert!(refused.contains("own tab"), "{refused}");
    let refused = close(&mut window, chat, elsewhere).expect_err("a tab of beta");
    assert!(refused.contains("isn't a tab of this page's project"), "{refused}");

    assert_eq!(close(&mut window, chat, board), Ok("null".into()));
    show(&mut window, chat, terminal).expect("docked");
    let pane = window.read(|w, _| w.shown.terminals[0].focused);
    assert_eq!(close(&mut window, chat, terminal), Ok("null".into()));
    window.read(|w, _| {
        assert!(!w.shown.plugin_tabs.iter().any(|tab| tab.id == board), "the board closed");
        assert!(w.shown.terminals.iter().all(|tab| tab.id != terminal) && !w.panes.contains_key(&pane), "the terminal closed");
        assert!(w.shown.lent.is_empty(), "its lend ended");
        assert_eq!((w.view(), w.shown.active), (View::Chat, Active::Plugin(chat)), "the chat stays in front");
    });
    until(&app, &mut window, "the chat still heard of the closed tabs", |_| heard(&data).unwrap()["list"].as_array().unwrap().len() == 1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The chat's agent opens a terminal (Wings' `open_pane`) with the chat in front in the Chat view.
fn claude_opens(window: &mut TestAppWindow<Workspace>, chat: usize) -> usize {
    window.update(|w, window, cx| {
        let plan = wings_connect::panes::OpenPlan {
            space_id: w.config.project.to_string_lossy().into_owned(),
            cwd: None,
            input: Some("make all".into()),
            run: false,
            next_to: Some(format!("tab-{chat}")),
        };
        w.claude_open_pane(plan, window, cx).unwrap().pane_id.parse::<usize>().unwrap()
    })
}

/// A terminal Claude opened in the chat is a tab lent to it: the chat's close button (`closeProjectTab`) ends it, and the
/// chat stays in front.
#[test]
fn closing_a_terminal_claude_opened_from_the_chat_ends_it() {
    let data = Data::temp();
    let (app, mut window, _, chat, _) = open_chat(&data, None, true);
    in_chat_view(&mut window, chat);
    let pane = claude_opens(&mut window, chat);
    let tab = window.read(|w, _| w.lent_panes_of(chat)).iter().find(|(_, lent)| *lent == pane).map(|(tab, _)| *tab).expect("lent to the chat");
    until(&app, &mut window, "the chat never heard of Claude's terminal", |_| terminals_heard(&data)[0]["agent"] == true);
    assert_eq!(close(&mut window, chat, tab), Ok("null".into()));
    window.read(|w, _| {
        assert!(!w.panes.contains_key(&pane) && w.shown.terminals.iter().all(|shown| shown.id != tab), "it ended");
        assert!(w.shown.lent.is_empty());
        assert_eq!((w.view(), w.shown.active), (View::Chat, Active::Plugin(chat)));
    });
    until(&app, &mut window, "the chat still heard of it", |_| terminals_heard(&data) == json!([]));
}

/// The Open on the call that opened a terminal (`focusPane`) leaves one lent to the chat in front to the chat, which shows
/// it in its pane: the window stays in Chat. One that isn't lent comes to the front as before.
#[test]
fn focusing_a_terminal_lent_to_the_chat_in_front_leaves_it_to_the_chat() {
    let data = Data::temp();
    let (_app, mut window, terminal, chat, _) = open_chat(&data, None, true);
    in_chat_view(&mut window, chat);
    let pane = claude_opens(&mut window, chat);
    let tab = window.read(|w, _| w.lent_panes_of(chat))[0].0;
    let focus = |window: &mut TestAppWindow<Workspace>, pane: usize| {
        let (reply, answer) = Reply::channel();
        let event = super::plugin_env::UiEvent::FocusPane { pane: pane.to_string(), reply };
        window.update(|w, window, cx| w.apply_plugin_event(event, window, cx));
        answer.wait(std::time::Duration::from_secs(5)).expect("an answer")
    };
    assert_eq!(focus(&mut window, pane), Ok(json!({ "docked": true, "tab": tab.to_string() }).to_string()));
    assert_eq!(window.read(|w, _| (w.view(), w.shown.active)), (View::Chat, Active::Plugin(chat)));
    let own = window.read(|w, _| w.shown.terminals.iter().find(|shown| shown.id == terminal).unwrap().focused);
    assert_eq!(focus(&mut window, own), Ok("null".into()));
    assert_eq!(window.read(|w, _| w.shown.active), Active::Terminal(terminal));
}

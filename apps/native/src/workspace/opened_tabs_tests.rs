//! The tabs a tab's agent opened for itself (`openView`'s `for`): where they open and whether they show, what the opener's
//! page hears of them, and the `OpenedTab` node that draws one inside the opener's page.

use std::sync::Arc;

use gpui::{TestApp, TestAppWindow};
use serde_json::{Value, json};

use super::{
    Active, Workspace,
    plugin_tests::{FakeSystem, open_plugins, said, until},
    views::View,
    views_tests::{set_view},
};
use crate::{
    installed::fixture::Data,
    page::{
        plugin::{Env, OpenView},
        runtime::{
            Reply,
            fake::{self, Cx, Hear, idle},
        },
    },
    web::testing::record_engines,
};

/// A chat page: it saves each list of tabs it is told of under `tabs`, with how many times it heard, and draws an `OpenedTab`
/// for each, one more for the tab its args say to `show`, and a `Dialog` over them when its args ask for one.
pub(super) fn chat_page() -> String {
    fake::script("chat", || {
        let (mut tabs, mut heard) = (Vec::<Value>::new(), 0);
        move |cx: &mut Cx<'_>, hear: Hear<'_>| {
            match hear {
                Hear::Start => {}
                Hear::Deliver("tabs", _, text) => {
                    tabs = said(text).as_array().unwrap().clone();
                    heard += 1;
                    cx.save("tabs", &json!({ "n": heard, "list": tabs }));
                }
                _ => return,
            }
            let args: Value = cx.link().view_args().and_then(|args| serde_json::from_str(&args).ok()).unwrap_or_default();
            let mut names: Vec<Value> = tabs.iter().map(|tab| tab["tab"].clone()).collect();
            names.extend(args.get("show").cloned());
            let mut nodes: Vec<Value> = names
                .iter()
                .enumerate()
                .map(|(at, tab)| json!({ "id": at + 1, "type": "OpenedTab", "props": { "tab": tab, "fill": true }, "children": [] }))
                .collect();
            if args["dialog"] == true && !tabs.is_empty() {
                nodes.push(json!({ "id": 90, "type": "Dialog", "props": { "title": "Usage" }, "children": [] }));
            }
            cx.render(&json!({ "id": 0, "type": "#root", "props": {}, "children": nodes }));
        }
    })
}

/// A page that is a web view filling it, as Browser's.
/// It saves where it hears it is placed under `placed`, with how many times it heard.
fn web_page() -> String {
    fake::script("web", || {
        let (mut heard, mut opened) = (0, Vec::<Value>::new());
        move |cx: &mut Cx<'_>, hear: Hear<'_>| {
            match hear {
                Hear::Start => {}
                Hear::Deliver("placed", _, text) => {
                    heard += 1;
                    let said = said(text);
                    cx.save("placed", &json!({ "n": heard, "placed": said["placed"], "opener": said["opener"] }));
                }
                Hear::Deliver("viewArgs", _, text) => {
                    opened.push(said(text));
                    cx.save("opened", &json!(opened));
                }
                _ => return,
            }
            cx.render(&json!({ "id": 0, "type": "#root", "props": {}, "children": [
                { "id": 1, "type": "WebView", "props": { "name": "main", "url": "https://example.com/", "fill": true }, "children": [] }] }));
        }
    })
}

/// `chatty`, which takes tabs, `quiet`, which doesn't, and `browser`, whose pages are web views.
pub(super) fn install(data: &Data) {
    let views = json!([{ "id": "chat", "title": "Chat", "page": "dist/chat.html", "opens": ["tab"], "multiple": true }]);
    data.install_script("chatty", json!({ "contributes": { "ui": ["tabs"], "views": views } }), &idle("main"), &[("chat", &chat_page())], "chatty-scope");
    data.install_script("quiet", json!({ "contributes": { "ui": ["agents"], "views": views } }), &idle("main"), &[("chat", &chat_page())], "quiet-scope");
    let views = json!([{ "id": "web", "title": "Web", "page": "dist/web.html", "icon": "globe", "opens": ["tab"], "multiple": true },
        { "id": "browser", "title": "Browser", "page": "dist/web.html", "opens": ["tab"], "multiple": true }]);
    data.install_script("browser", json!({ "permissions": { "webView": true }, "contributes": { "views": views } }), &idle("main"), &[("web", &web_page())], "browser-scope");
}

fn plan() -> OpenView {
    OpenView {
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
    }
}

/// What Wings answered `openView` for the tab `caller`: the new tab's id as a caller, or the refusal.
fn open_for(window: &mut TestAppWindow<Workspace>, caller: &str) -> Result<String, String> {
    let (reply, answer) = Reply::channel();
    window.update(|w, window, cx| w.open_view_for_caller(plan(), caller, reply, window, cx));
    answer.wait(std::time::Duration::from_secs(5)).expect("an answer")
}

fn ids(window: &TestAppWindow<Workspace>) -> Vec<usize> {
    window.read(|w, _| w.shown.plugin_tabs.iter().map(|tab| tab.id).collect())
}

/// The window with `chatty` open in the view `view`, and another tab of `browser` after it: the chat's id and the other tab's.
fn open_chat(view: View) -> (Data, TestApp, TestAppWindow<Workspace>, usize, usize) {
    let data = Data::temp();
    install(&data);
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    if view == View::Chat {
        set_view(&mut window, View::Chat);
    }
    let (chat, other) = window.update(|w, window, cx| {
        assert!(w.open_plugin_view("chatty", "chat", Some(json!({ "n": 1 })), window, cx));
        let chat = w.shown.plugin_tabs.last().unwrap().id;
        let other = w.new_plugin_tab("browser", "web", None, cx).unwrap();
        w.show(Active::Plugin(chat), window, cx);
        (chat, other)
    });
    (data, app, window, chat, other)
}

#[test]
fn an_agents_view_opened_for_a_chat_goes_after_it_unshown() {
    let (_data, _app, mut window, chat, other) = open_chat(View::Chat);
    let opened = open_for(&mut window, &format!("tab-{chat}")).expect("opened");
    let new = window.read(|w, _| w.shown.plugin_tabs.iter().find(|tab| tab.opener == Some(chat)).map(|tab| tab.id)).expect("a tab with the chat as its opener");
    assert_eq!(opened, json!({ "tabId": format!("tab-{new}") }).to_string());
    assert_eq!(ids(&window), [chat, new, other], "right after the chat, not at the end");
    assert_eq!(window.read(|w, _| w.shown.active), Active::Plugin(chat), "the chat stays in front");
}

#[test]
fn in_terminals_view_it_goes_after_the_chat_and_shows() {
    let (_data, _app, mut window, chat, other) = open_chat(View::Terminals);
    open_for(&mut window, &format!("tab-{chat}")).expect("opened");
    let new = window.read(|w, _| w.shown.plugin_tabs.iter().find(|tab| tab.opener == Some(chat)).map(|tab| tab.id)).expect("a tab with the chat as its opener");
    assert_eq!(ids(&window), [chat, new, other]);
    assert_eq!(window.read(|w, _| w.shown.active), Active::Plugin(new), "it jumps to its tab");
}

#[test]
fn for_is_refused_when_the_caller_does_not_take_tabs() {
    let data = Data::temp();
    install(&data);
    let (_app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    let quiet = window.update(|w, window, cx| {
        assert!(w.open_plugin_view("quiet", "chat", None, window, cx));
        w.shown.plugin_tabs.last().unwrap().id
    });
    let before = ids(&window);
    let refused = open_for(&mut window, &format!("tab-{quiet}")).expect_err("a chat that takes no tabs");
    assert!(refused.contains("doesn't take tabs"), "{refused}");
    assert!(open_for(&mut window, "tab-9999").expect_err("no such tab").contains("It was closed"));
    assert!(open_for(&mut window, "3").is_err(), "a terminal pane is not a tab");
    assert_eq!(ids(&window), before, "nothing was opened");
}

#[test]
fn a_page_that_takes_tabs_hears_the_tabs_it_opened_once_per_change() {
    let (data, app, mut window, chat, _) = open_chat(View::Terminals);
    let heard = |data: &Data| data.saved("chatty", "chatty-scope", "tabs");
    window.update(|w, _, cx| w.sync_page_tabs(cx));
    until(&app, &mut window, "the chat never heard of its tabs", |_| heard(&data).is_some());
    assert_eq!(heard(&data).unwrap()["list"], json!([]));
    open_for(&mut window, &format!("tab-{chat}")).expect("opened");
    window.update(|w, window, cx| w.show(Active::Plugin(chat), window, cx));
    let new = window.read(|w, _| w.shown.plugin_tabs.iter().find(|tab| tab.opener == Some(chat)).unwrap().id);
    until(&app, &mut window, "the chat never heard of the tab opened for it", |_| heard(&data).is_some_and(|heard| heard["list"].as_array().is_some_and(|list| list.len() == 1)));
    let told = heard(&data).unwrap();
    assert_eq!(told["list"][0], json!({ "tab": new.to_string(), "plugin": "browser", "view": "web", "title": "Web", "icon": "globe", "own": false, "asked": 0, "away": 0, "viewTitle": "Web" }));
    // Whatever else makes the window sync its pages, the chat hears nothing again until the list changes.
    for _ in 0..3 {
        window.update(|w, window, cx| {
            w.sync_page_terminals(cx);
            w.show(Active::Plugin(chat), window, cx);
        });
        app.run_until_parked();
        window.draw();
    }
    assert_eq!(heard(&data).unwrap()["n"], told["n"], "the same list is not sent again");
    window.update(|w, window, cx| {
        let index = w.shown.plugin_tabs.iter().position(|tab| tab.id == new).unwrap();
        w.close_plugin_tab(index, window, cx);
        w.show(Active::Plugin(chat), window, cx);
    });
    until(&app, &mut window, "the chat never heard its tab closed", |_| heard(&data).is_some_and(|heard| heard["list"] == json!([])));
    assert_eq!(heard(&data).unwrap()["n"], json!(told["n"].as_u64().unwrap() + 1));
}

#[test]
fn a_tab_node_for_a_tab_it_did_not_open_draws_a_line() {
    let (_data, app, mut window, chat, _) = open_chat(View::Chat);
    let first = window.update(|w, window, cx| {
        assert!(w.open_plugin_view("chatty", "chat", Some(json!({ "n": 2 })), window, cx));
        w.shown.plugin_tabs.last().unwrap().id
    });
    open_for(&mut window, &format!("tab-{chat}")).expect("opened for the first chat");
    let tab = window.read(|w, _| w.shown.plugin_tabs.iter().find(|tab| tab.opener == Some(chat)).unwrap().id);
    // The second chat names a tab the first one opened, and one that doesn't exist.
    window.update(|w, window, cx| {
        let index = w.shown.plugin_tabs.iter().position(|t| t.id == first).unwrap();
        w.close_plugin_tab(index, window, cx);
        assert!(w.open_plugin_view("chatty", "chat", Some(json!({ "show": tab.to_string() })), window, cx));
    });
    assert!(matches!(window.read(|w, _| w.shown.active), Active::Plugin(second) if second != chat), "the second chat is in front");
    until(&app, &mut window, "the line never drew", |_| crate::ui::spot_at(&format!("opened-tab-line:{tab}")).is_some());
    let places = window.update(|_, window, _| crate::ui::slots::shown(window.window_handle().window_id(), crate::page::TABS).len());
    assert_eq!(places, 0, "it leaves no place for the other chat's tab");
}

#[test]
fn a_tab_node_leaves_the_place_its_page_and_web_view_draw_in() {
    let (data, app, mut window, chat, other) = open_chat(View::Chat);
    let id = window.update(|_, window, _| window.window_handle().window_id());
    let (did, _, engine) = record_engines(id);
    engine.set(true);
    open_for(&mut window, &format!("tab-{chat}")).expect("opened");
    let new = window.read(|w, _| w.shown.plugin_tabs.iter().find(|tab| tab.opener == Some(chat)).unwrap().id);
    let places = || crate::ui::slots::shown(id, crate::page::TABS).into_iter().map(|(name, slot)| (name, slot.bounds)).collect::<Vec<_>>();
    until(&app, &mut window, "the tab never got a place in the chat", |_| places().len() == 1 && data.saved("chatty", "chatty-scope", "tabs").is_some());
    for _ in 0..5 {
        app.run_until_parked();
        window.draw();
    }
    let (name, place) = places().remove(0);
    assert_eq!(name.as_ref(), crate::page::tab_slot(new).as_ref());
    assert!(f32::from(place.size.width) > 300.0 && f32::from(place.size.height) > 200.0, "it fills the chat's room: {place:?}");
    assert_eq!(window.read(|w, _| w.shown.active), Active::Plugin(chat), "the chat is the front tab, so the opened tab is drawn only in it");
    // Its page is on screen though it isn't the front tab, and its web view shows at the place the chat left.
    assert!(window.read(|w, cx| w.plugin_tab_visible(w.shown.plugin_tabs.iter().find(|tab| tab.id == new).unwrap(), cx)));
    assert!(!window.read(|w, cx| w.plugin_tab_visible(w.shown.plugin_tabs.iter().find(|tab| tab.id == other).unwrap(), cx)), "an unrelated tab isn't");
    let shown = did.borrow().iter().rev().find_map(|did| match did {
        crate::web::testing::Did::Placed(at) => Some(*at),
        _ => None,
    });
    let shown = shown.flatten().expect("the web view is shown");
    assert!(place.intersect(&shown) == shown, "the web view is inside the chat's place {place:?}: {:?}", did.borrow());
    // Another tab in front: the docked page is not drawn, so its web view is put away. That tab is a web page too, whose
    // own view may be made and shown in the same draws, so only a view put away counts.
    let before = did.borrow().len();
    window.update(|w, window, cx| w.show(Active::Plugin(other), window, cx));
    for _ in 0..5 {
        app.run_until_parked();
        window.draw();
    }
    assert!(places().is_empty());
    assert!(
        did.borrow()[before..].iter().any(|did| matches!(did, crate::web::testing::Did::Placed(None))),
        "the web view is put away: {:?}",
        did.borrow()
    );
}

/// A dialog of the chat's own over its docked web view dims it and cuts the dialog's panel out where its engine can show
/// through, and hides it where it can't.
#[test]
fn a_chats_dialog_over_a_docked_web_view_dims_or_hides_it() {
    for chromium in [true, false] {
        let data = Data::temp();
        install(&data);
        let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
        let id = window.update(|_, window, _| window.window_handle().window_id());
        let (did, _, engine) = record_engines(id);
        engine.set(chromium);
        set_view(&mut window, View::Chat);
        let chat = window.update(|w, window, cx| {
            assert!(w.open_plugin_view("chatty", "chat", Some(json!({ "dialog": true })), window, cx));
            w.shown.plugin_tabs.last().unwrap().id
        });
        open_for(&mut window, &format!("tab-{chat}")).expect("opened");
        let heard = |data: &Data| data.saved("chatty", "chatty-scope", "tabs").is_some();
        until(&app, &mut window, "the chat never heard of its tab", |_| heard(&data));
        for _ in 0..20 {
            app.run_until_parked();
            window.draw();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let did = did.borrow();
        let over = did.iter().rev().find_map(|did| match did {
            crate::web::testing::Did::Over(over) => Some(over.clone()),
            _ => None,
        });
        let shown = did.iter().rev().find_map(|did| match did {
            crate::web::testing::Did::Placed(at) => Some(at.is_some()),
            _ => None,
        });
        if chromium {
            let over = over.expect("told what lies over it");
            assert!(over.dimmed && over.holes.len() == 1, "dimmed, with the dialog's panel cut out: {over:?}");
            assert_eq!(shown, Some(true), "{did:?}");
        } else {
            assert_ne!(shown, Some(true), "never shown over the dialog: {did:?}");
        }
    }
}

/// What Wings answered the chat `chat`'s `showTab` for `tab`.
fn show(window: &mut TestAppWindow<Workspace>, chat: usize, tab: &str) -> Result<String, String> {
    let (reply, answer) = Reply::channel();
    let tab = tab.parse().unwrap_or(u64::MAX);
    window.update(|w, window, cx| {
        let frame = w.shown.plugin_tabs.iter().find(|shown| shown.id == chat).and_then(|shown| shown.state.frame()).expect("the chat's frame");
        w.show_opened_tab("chatty", frame, tab, reply, window, cx)
    });
    answer.wait(std::time::Duration::from_secs(5)).expect("an answer")
}

#[test]
fn show_tab_shows_a_tab_this_page_opened() {
    let (_data, _app, mut window, chat, _) = open_chat(View::Chat);
    open_for(&mut window, &format!("tab-{chat}")).expect("opened");
    let new = window.read(|w, _| w.shown.plugin_tabs.iter().find(|tab| tab.opener == Some(chat)).unwrap().id);
    assert_eq!(window.read(|w, _| w.shown.active), Active::Plugin(chat), "docked first");
    show(&mut window, chat, &new.to_string()).expect("shown");
    assert_eq!(window.read(|w, _| w.shown.active), Active::Plugin(new), "it is the front tab now");
    assert!(!window.read(|w, cx| w.tab_docked(w.shown.plugin_tabs.iter().find(|tab| tab.id == new).unwrap(), cx)), "so it is no longer docked");
}

#[test]
fn show_tab_refuses_a_tab_it_did_not_open() {
    let (_data, _app, mut window, chat, other) = open_chat(View::Chat);
    let refused = show(&mut window, chat, &other.to_string()).expect_err("a tab the chat did not open");
    assert!(refused.contains("isn't one this page opened"), "{refused}");
    assert!(show(&mut window, chat, "9999").is_err(), "no such tab");
    assert_eq!(window.read(|w, _| w.shown.active), Active::Plugin(chat), "nothing was shown");
}

/// A page opened for a chat is told where it is drawn: `pane` once it is in the chat's page, `page` once it is the front
/// tab, each only when that changes, however often the window draws.
#[test]
fn a_page_opened_for_a_tab_is_told_where_it_is_placed_once_per_change() {
    let (data, app, mut window, chat, _) = open_chat(View::Chat);
    open_for(&mut window, &format!("tab-{chat}")).expect("opened");
    let new = window.read(|w, _| w.shown.plugin_tabs.iter().find(|tab| tab.opener == Some(chat)).unwrap().id);
    let heard = || data.saved("browser", "browser-scope", "placed");
    until(&app, &mut window, "the page never heard it is in the pane", |_| heard().is_some());
    assert_eq!(heard().unwrap(), json!({ "n": 1, "placed": "pane", "opener": null }));
    for _ in 0..4 {
        window.update(|w, _, cx| {
            w.sync_page_tabs(cx);
            w.sync_plugin_visibility(cx);
        });
        app.run_until_parked();
        window.draw();
    }
    assert_eq!(heard().unwrap()["n"], 1, "unrelated draws tell it nothing");
    show(&mut window, chat, &new.to_string()).expect("shown");
    until(&app, &mut window, "the page never heard it is a page", |_| heard().is_some_and(|heard| heard["placed"] == "page"));
    assert_eq!(heard().unwrap()["n"], 2);
    for _ in 0..3 {
        app.run_until_parked();
        window.draw();
    }
    assert_eq!(heard().unwrap()["n"], 2);
}

/// What Wings answered `placeTab` from the page of the tab `from` (of `plugin`), for its opened tab `tab` or, with none, itself.
fn place(window: &mut TestAppWindow<Workspace>, from: usize, plugin: &str, tab: Option<usize>, to: &str) -> Result<String, String> {
    let (reply, answer) = Reply::channel();
    window.update(|w, window, cx| {
        let frame = w.shown.plugin_tabs.iter().find(|shown| shown.id == from).and_then(|shown| shown.state.frame()).expect("the page's frame");
        w.place_opened_tab(plugin, frame, tab.map(|tab| tab as u64), to, reply, window, cx)
    });
    answer.wait(std::time::Duration::from_secs(5)).expect("an answer")
}

fn docked(window: &TestAppWindow<Workspace>, tab: usize) -> bool {
    window.read(|w, cx| w.tab_docked(w.shown.plugin_tabs.iter().find(|shown| shown.id == tab).unwrap(), cx))
}

/// A tab shown as a tab of its own stays one: going back to its chat, which still draws a place for it, doesn't pull it back in,
/// and the chat hears it is `own` so it can point at it. Only the chat's put-back docks it again, with the chat still in front.
#[test]
fn a_tab_moved_into_its_own_stays_there_until_the_chat_puts_it_back() {
    let (data, app, mut window, chat, _) = open_chat(View::Chat);
    open_for(&mut window, &format!("tab-{chat}")).expect("opened");
    let new = window.read(|w, _| w.shown.plugin_tabs.iter().find(|tab| tab.opener == Some(chat)).unwrap().id);
    let own = |data: &Data| data.saved("chatty", "chatty-scope", "tabs").and_then(|heard| heard["list"][0]["own"].as_bool());
    until(&app, &mut window, "the chat never heard of the tab", |_| own(&data) == Some(false));
    show(&mut window, chat, &new.to_string()).expect("shown");
    until(&app, &mut window, "the chat never heard the tab is its own", |_| own(&data) == Some(true));
    // Back to the chat, and Claude loads another page in the tab: it stays a tab of its own.
    window.update(|w, window, cx| w.show(Active::Plugin(chat), window, cx));
    for _ in 0..5 {
        app.run_until_parked();
        window.draw();
    }
    assert!(!docked(&window, new), "it isn't pulled back into the chat");
    assert_eq!(data.saved("browser", "browser-scope", "placed").unwrap()["placed"], "page", "nor told it is in the pane");
    // The chat's Bring it back here.
    place(&mut window, chat, "chatty", Some(new), "beside").expect("put back");
    until(&app, &mut window, "the chat never heard the tab is back", |_| own(&data) == Some(false));
    for _ in 0..5 {
        app.run_until_parked();
        window.draw();
    }
    assert!(docked(&window, new), "it is in the chat again");
    assert_eq!(window.read(|w, _| w.shown.active), Active::Plugin(chat), "and the chat stays in front");
    let other = window.read(|w, _| w.shown.plugin_tabs.iter().find(|tab| tab.id != chat && tab.id != new).unwrap().id);
    assert!(place(&mut window, chat, "chatty", Some(other), "own").expect_err("not one it opened").contains("isn't one this page opened"));
}

/// The page of a tab opened for a chat moves itself: into a tab of its own, where it hears the chat's title and what its agent
/// does; to the chat, staying where it is; and back beside it. Once the chat is closed it hears no opener and can't go back.
#[test]
fn an_opened_page_moves_itself_and_hears_its_chat_while_it_is_open() {
    let (data, app, mut window, chat, _) = open_chat(View::Chat);
    open_for(&mut window, &format!("tab-{chat}")).expect("opened");
    let new = window.read(|w, _| w.shown.plugin_tabs.iter().find(|tab| tab.opener == Some(chat)).unwrap().id);
    let heard = || data.saved("browser", "browser-scope", "placed");
    until(&app, &mut window, "the page never heard it is in the pane", |_| heard().is_some_and(|heard| heard["placed"] == "pane"));
    place(&mut window, new, "browser", None, "own").expect("moved");
    assert_eq!(window.read(|w, _| w.shown.active), Active::Plugin(new));
    until(&app, &mut window, "the page never heard it is a page", |_| heard().is_some_and(|heard| heard["placed"] == "page"));
    assert_eq!(heard().unwrap()["opener"], json!({ "title": "Chat", "state": null }));
    // What the chat's agent does comes again as it changes.
    window.update(|w, _, _| {
        let state = w.shown.plugin_tabs.iter().find(|tab| tab.id == chat).unwrap().state.clone();
        let agent = crate::page::plugin::TabAgent { state: "working".into(), name: "Claude".into(), summary: None, asking: false, session_id: None, account: None, mark: None, opener: None };
        state.set_agent(Some(agent)).unwrap();
    });
    until(&app, &mut window, "the page never heard the chat works", |_| heard().is_some_and(|heard| heard["opener"]["state"] == "working"));
    place(&mut window, new, "browser", None, "opener").expect("to the chat");
    assert_eq!(window.read(|w, _| w.shown.active), Active::Plugin(chat));
    for _ in 0..3 {
        app.run_until_parked();
        window.draw();
    }
    assert!(!docked(&window, new), "going to the chat leaves it a tab of its own");
    window.update(|w, window, cx| w.show(Active::Plugin(new), window, cx));
    place(&mut window, new, "browser", None, "beside").expect("back beside");
    assert_eq!(window.read(|w, _| w.shown.active), Active::Plugin(chat));
    for _ in 0..5 {
        app.run_until_parked();
        window.draw();
    }
    assert!(docked(&window, new), "it is in the chat again");
    // The chat closes; its tab stays, shown on its own, with no chat to name or go back to.
    place(&mut window, new, "browser", None, "own").expect("moved");
    window.update(|w, window, cx| {
        let index = w.shown.plugin_tabs.iter().position(|tab| tab.id == chat).unwrap();
        w.close_plugin_tab(index, window, cx);
        w.show(Active::Plugin(new), window, cx);
    });
    until(&app, &mut window, "the page never heard its chat closed", |_| heard().is_some_and(|heard| heard["placed"] == "page" && heard["opener"].is_null()));
    assert!(place(&mut window, new, "browser", None, "beside").expect_err("no chat").contains("is closed"));
    let other = window.read(|w, _| w.shown.plugin_tabs.iter().find(|tab| tab.id != new).unwrap().id);
    assert!(place(&mut window, other, "browser", None, "own").expect_err("not opened for a tab").contains("wasn't opened for another tab"));
}

/// What Wings answered a plain `openView` as a tab of the `web` view of `browser` with `args` (no `for`, `after` or `projectId`).
fn open_plain(window: &mut TestAppWindow<Workspace>, args: Value) -> Result<String, String> {
    let (reply, answer) = Reply::channel();
    let plan = OpenView { for_caller: None, new_tab: false, args: Some(args), ..plan() };
    window.update(|w, window, cx| w.open_view_for_plugin(plan, reply, window, cx));
    answer.wait(std::time::Duration::from_secs(5)).expect("an answer")
}

#[test]
fn in_the_chat_view_a_plain_open_lands_beside_the_chat_and_is_not_opened_twice() {
    let (data, app, mut window, chat, other) = open_chat(View::Chat);
    open_plain(&mut window, json!({ "key": "A-1" })).expect("opened");
    let new = window.read(|w, _| w.shown.plugin_tabs.iter().find(|tab| tab.opener == Some(chat)).map(|tab| tab.id)).expect("a tab opened for the chat");
    assert_eq!(ids(&window), [chat, new, other], "right after the chat");
    assert_eq!(window.read(|w, _| w.shown.active), Active::Plugin(chat), "the chat stays in front");
    let asked = |data: &Data| data.saved("chatty", "chatty-scope", "tabs").map(|heard| heard["list"][0]["asked"].clone());
    until(&app, &mut window, "the chat never heard of the tab", |_| asked(&data) == Some(json!(1)));
    // The same view and args again brings the same tab forward, with no second tab; other args open another.
    open_plain(&mut window, json!({ "key": "A-1" })).expect("asked again");
    assert_eq!(ids(&window), [chat, new, other]);
    until(&app, &mut window, "the chat never heard it was asked again", |_| asked(&data) == Some(json!(2)));
    open_plain(&mut window, json!({ "key": "A-2" })).expect("another");
    assert_eq!(window.read(|w, _| w.shown.plugin_tabs.iter().filter(|tab| tab.opener == Some(chat)).count()), 2);
    assert_eq!(window.read(|w, _| w.shown.active), Active::Plugin(chat));
}

#[test]
fn a_plain_open_from_the_chats_own_plugin_or_in_the_terminals_view_is_shown_as_before() {
    let (_data, _app, mut window, chat, _) = open_chat(View::Terminals);
    open_plain(&mut window, json!({ "key": "A-1" })).expect("opened");
    assert!(window.read(|w, _| w.shown.plugin_tabs.iter().all(|tab| tab.opener.is_none())), "no opener");
    assert!(matches!(window.read(|w, _| w.shown.active), Active::Plugin(front) if front != chat), "it is shown");
    let (_data, _app, mut window, chat, _) = open_chat(View::Chat);
    let (reply, answer) = Reply::channel();
    let own = OpenView { plugin: "chatty".into(), id: "chat".into(), for_caller: None, args: Some(json!({ "n": 9 })), ..plan() };
    window.update(|w, window, cx| w.open_view_for_plugin(own, reply, window, cx));
    answer.wait(std::time::Duration::from_secs(5)).expect("an answer").expect("opened");
    assert!(window.read(|w, _| w.shown.plugin_tabs.iter().all(|tab| tab.opener.is_none())), "a chat's own page isn't taken beside it");
    assert!(matches!(window.read(|w, _| w.shown.active), Active::Plugin(front) if front != chat));
}

/// The Browser's own page, opened by another plugin with `args`.
fn open_page(window: &mut TestAppWindow<Workspace>, args: Value) {
    let (reply, answer) = Reply::channel();
    let plan = OpenView { id: "browser".into(), for_caller: None, args: Some(args), by_other: true, ..plan() };
    window.update(|w, window, cx| w.open_view_for_plugin(plan, reply, window, cx));
    answer.wait(std::time::Duration::from_secs(5)).expect("an answer").expect("opened");
}

fn browsers(window: &TestAppWindow<Workspace>) -> Vec<(usize, Option<usize>)> {
    window.read(|w, _| w.shown.plugin_tabs.iter().filter(|tab| tab.view == "browser").map(|tab| (tab.id, tab.opener)).collect())
}

/// Each link opened a Browser of its own beside the chat.
#[test]
fn a_second_web_page_opens_in_the_browser_already_beside_the_chat() {
    let (data, app, mut window, chat, _) = open_chat(View::Chat);
    open_page(&mut window, json!({ "url": "https://a.example/" }));
    let [(browser, Some(opener))] = browsers(&window)[..] else { panic!("{:?}", browsers(&window)) };
    assert_eq!(opener, chat);
    assert_eq!(window.read(|w, _| w.shown.plugin_tabs.iter().find(|tab| tab.id == browser).unwrap().args.clone()), Some(json!({ "url": "https://a.example/", "for": format!("tab-{chat}") })));
    let second = json!({ "url": "https://b.example/", "profile": { "partition": "work" } });
    open_page(&mut window, second.clone());
    assert_eq!(browsers(&window), [(browser, Some(chat))], "no second Browser");
    until(&app, &mut window, "the page never heard what to open", |_| data.saved("browser", "browser-scope", "opened") == Some(json!([second])));
    let heard = |data: &Data, key: &str| data.saved("chatty", "chatty-scope", "tabs").map(|heard| heard["list"][0][key].clone());
    until(&app, &mut window, "the chat never heard it was asked again", |_| heard(&data, "asked") == Some(json!(2)));
    assert_eq!(window.read(|w, _| w.shown.active), Active::Plugin(chat), "the chat stays in front");
    // Its Close puts it away: the chat hears, and the tab stays.
    place(&mut window, browser, "browser", None, "away").expect("put away");
    until(&app, &mut window, "the chat never heard it was put away", |_| heard(&data, "away") == Some(json!(1)));
    // Moved into a tab of its own, it takes the next page there and comes to the front.
    place(&mut window, browser, "browser", None, "own").expect("moved");
    window.update(|w, window, cx| w.show(Active::Plugin(chat), window, cx));
    open_page(&mut window, json!({ "url": "https://c.example/" }));
    assert_eq!((browsers(&window).len(), window.read(|w, _| w.shown.active)), (1, Active::Plugin(browser)));
}

#[test]
fn a_link_opens_in_wings_or_the_system_browser_as_chosen() {
    let link = |window: &mut TestAppWindow<Workspace>, plugin: &str, url: &str| {
        let (plugin, url) = (plugin.to_owned(), url.to_owned());
        window.update(move |w, window, cx| w.open_link_in_browser(&plugin, &url, window, cx))
    };
    let (_data, _app, mut window, ..) = open_chat(View::Chat);
    assert!(link(&mut window, "quiet", "https://a.example/"));
    assert_eq!(browsers(&window).len(), 1);
    assert!(!link(&mut window, "browser", "https://a.example/"), "Browser's own way out of Wings");
    assert!(!link(&mut window, "quiet", "mailto:a@example.com"));
    let (data, _app, mut window, ..) = open_chat(View::Chat);
    wings_plugin_storage::Storage::new(data.paths().storage).set("browser", "browser-scope", "openLinks", json!("system")).unwrap();
    assert!(!link(&mut window, "quiet", "https://a.example/"));
}

/// Open on a page Claude shared went to the system's browser.
#[test]
fn a_web_page_of_this_computer_opens_in_the_browser_beside_the_chat_unless_links_open_elsewhere_or_it_isnt_served() {
    let dir = std::env::temp_dir().canonicalize().unwrap().join(format!("wings-native-open-web-file-{}", std::process::id()));
    std::fs::create_dir_all(dir.join(".private")).unwrap();
    let (page, hidden) = (dir.join("mockup.html"), dir.join(".private/mockup.html"));
    std::fs::write(&page, "<p>Hi</p>").unwrap();
    std::fs::write(&hidden, "<p>Hi</p>").unwrap();
    let open = |system: &Arc<FakeSystem>, links: &str, file: &std::path::Path| {
        let data = Data::temp();
        install(&data);
        wings_plugin_storage::Storage::new(data.paths().storage).set("browser", "browser-scope", "openLinks", json!(links)).unwrap();
        let (app, mut window) = open_plugins(&data, system, |_| {});
        set_view(&mut window, View::Chat);
        let chat = window.update(|w, window, cx| {
            assert!(w.open_plugin_view("chatty", "chat", Some(json!({ "n": 1 })), window, cx));
            w.shown.plugin_tabs.last().unwrap().id
        });
        window.read(|w, _| w.plugin_env.open_web_file(file).unwrap());
        until(&app, &mut window, "the file never opened", |w| w.shown.plugin_tabs.iter().any(|tab| tab.view == "browser") || !system.local.lock().unwrap().is_empty());
        let url = window.read(|w, _| w.shown.plugin_tabs.iter().find(|tab| tab.view == "browser").and_then(|tab| tab.args.clone()).map(|args| args["url"].as_str().unwrap().to_owned()));
        assert!(browsers(&window).iter().all(|(_, opener)| *opener == Some(chat)), "beside the chat");
        url
    };
    let system = Arc::<FakeSystem>::default();
    let url = open(&system, "wings", &page).expect("in the Browser");
    assert!(url.starts_with("http://127.0.0.1:") && url.ends_with("/mockup.html"), "{url}");
    assert_eq!(*system.local.lock().unwrap(), []);
    for (links, file) in [("system", &page), ("wings", &hidden)] {
        let system = Arc::<FakeSystem>::default();
        assert_eq!(open(&system, links, file), None);
        assert_eq!(*system.local.lock().unwrap(), [(file.clone(), false)]);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

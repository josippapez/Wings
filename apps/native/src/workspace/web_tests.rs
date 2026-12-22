//! A plugin tab's web pages (`crate::web`): made where the page leaves a place for one, shown only while that place is
//! on screen with nothing over it, telling the page where they are, and gone with the tab.

use std::sync::Arc;

use gpui::{Bounds, Pixels, TestApp, TestAppWindow};
use serde_json::{Value, json};

use super::{
    Active, Workspace,
    plugin_tests::{open_plugins, until},
    tests::press,
};
use crate::{
    installed::fixture::Data,
    page::runtime::fake::{self, Cx, Hear, idle},
    web::{Heard, Profile, Spec, State, testing::{Did, record, record_all, record_engines}},
};

/// A page that is a `WebView` filling it, and a `Dialog` over it with `dialog`, which saves what its web view tells it.
fn web_page(dialog: bool) -> String {
    fake::script("web", move || {
        move |cx: &mut Cx<'_>, hear: Hear<'_>| match hear {
            Hear::Start => {
                let mut children = vec![json!({ "id": 1, "type": "WebView", "props": {
                    "name": "main", "url": "https://example.com/", "fill": true, "onState": "1:state",
                }, "children": [] })];
                if dialog {
                    children.push(json!({ "id": 2, "type": "Dialog", "props": { "title": "Add extension" }, "children": [] }));
                }
                cx.render(&json!({ "id": 0, "type": "#root", "props": {}, "children": children }));
            }
            Hear::Event("1:state", payload) => cx.save("state", payload),
            _ => {}
        }
    })
}

fn install(data: &Data, id: &str, permissions: Value, dialog: bool) {
    let views = json!([{ "id": "web", "title": "Web", "page": "dist/web.html", "opens": ["tab"], "multiple": true }]);
    data.install_script(
        id,
        json!({ "permissions": permissions, "contributes": { "views": views } }),
        &idle("main"),
        &[("web", &web_page(dialog))],
        &format!("{id}-scope"),
    );
}

fn settle(app: &TestApp, window: &mut TestAppWindow<Workspace>) {
    for _ in 0..5 {
        app.run_until_parked();
        window.draw();
    }
}

/// Where the web view was last put: shown at a place, hidden, or never made.
fn last_place(did: &[Did]) -> Option<bool> {
    did.iter().rev().find_map(|did| match did {
        Did::Placed(at) => Some(at.is_some()),
        _ => None,
    })
}

#[test]
fn a_tabs_web_page_shows_at_its_place_hides_with_the_tab_and_ends_with_it() {
    let data = Data::temp();
    install(&data, "browser", json!({ "webView": true }), false);
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    let id = window.update(|_, window, _| window.window_handle().window_id());
    let (did, tells) = record(id);
    let tab = window.update(|w, window, cx| {
        assert!(w.open_plugin_view("browser", "web", None, window, cx));
        w.shown.plugin_tabs.iter().find(|tab| tab.plugin == "browser").unwrap().id
    });
    until(&app, &mut window, "the web page was never made", |_| !did.borrow().is_empty());
    settle(&app, &mut window);
    {
        let did = did.borrow();
        assert_eq!(
            did[0],
            Did::Made { name: Some("browser".into()), keep_data: true, url: Some("https://example.com/".into()) }
        );
        let shown = did.iter().find_map(|did| match did {
            Did::Placed(Some(at)) => Some(*at),
            _ => None,
        });
        let shown = shown.expect("shown at its place");
        assert!(f32::from(shown.size.width) > 300.0 && f32::from(shown.size.height) > 200.0, "it fills the tab: {shown:?}");
    }
    // Where it is reaches the page's `onState`, as WebKit tells it.
    let state = State { url: "https://example.com/docs".into(), title: "Docs".into(), can_go_back: true, ..State::default() };
    tells.borrow()[0].tell(Heard::State(state));
    until(&app, &mut window, "the page never heard where its web view is", |_| {
        data.saved("browser", "browser-scope", "state")
            .is_some_and(|state| state["url"] == "https://example.com/docs" && state["canGoBack"] == true)
    });

    // Another tab in front: the web page hides, as it would draw over that tab.
    press(&mut window, "t");
    settle(&app, &mut window);
    assert!(matches!(window.read(|w, _| w.shown.active), Active::Terminal(_)));
    assert_eq!(last_place(&did.borrow()), Some(false), "hidden behind another tab");
    window.update(|w, window, cx| w.show(Active::Plugin(tab), window, cx));
    settle(&app, &mut window);
    assert_eq!(last_place(&did.borrow()), Some(true), "back with its tab");

    window.update(|w, window, cx| {
        let index = w.shown.plugin_tabs.iter().position(|t| t.id == tab).unwrap();
        w.close_plugin_tab(index, window, cx);
    });
    settle(&app, &mut window);
    until(&app, &mut window, "the web page outlived its tab", |_| did.borrow().last() == Some(&Did::Ended));
}

/// Switching the Browser's engine opens its pages again in the other one, at the address each was on, and leaves the
/// pages of a profile that didn't switch alone.
#[test]
fn a_page_whose_profile_switches_engines_is_made_again_by_the_other_where_it_was() {
    let data = Data::temp();
    install(&data, "browser", json!({ "webView": true }), false);
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    let id = window.update(|_, window, _| window.window_handle().window_id());
    let (did, tells, chromium) = record_engines(id);
    window.update(|w, window, cx| assert!(w.open_plugin_view("browser", "web", None, window, cx)));
    until(&app, &mut window, "the web page was never made", |_| !did.borrow().is_empty());
    settle(&app, &mut window);
    tells.borrow()[0].tell(Heard::State(State { url: "https://example.com/docs".into(), ..State::default() }));
    settle(&app, &mut window);
    let made = |did: &[Did]| did.iter().filter(|did| matches!(did, Did::Made { .. })).count();
    assert_eq!(made(&did.borrow()), 1, "a redraw with the same engine makes nothing again");

    chromium.set(true);
    window.update(|_, window, _| window.refresh());
    settle(&app, &mut window);
    let did = did.borrow();
    // The first engine's view ends once the other's is made (it's dropped after the views' borrow).
    assert_eq!(did.iter().filter(|did| **did == Did::Ended).count(), 1, "{did:?}");
    assert_eq!(made(&did), 2, "{did:?}");
    let again = did.iter().rposition(|did| matches!(did, Did::Made { .. })).unwrap();
    assert_eq!(did[again], Did::Made { name: Some("browser".into()), keep_data: true, url: Some("https://example.com/docs".into()) });
    assert!(matches!(did.get(again + 1), Some(Did::Placed(Some(_)))), "shown at its place again: {did:?}");
}

/// Opens `plugin`'s web page in a tab, and waits until its page has drawn.
fn open_web(app: &TestApp, window: &mut TestAppWindow<Workspace>, plugin: &str) {
    window.update(|w, window, cx| assert!(w.open_plugin_view(plugin, "web", None, window, cx)));
    let sent = |window: &mut TestAppWindow<Workspace>| {
        window.read(|w, cx| w.shown.plugin_tabs.iter().any(|tab| tab.plugin == plugin && tab.page.read(cx).trees_sent() > 0))
    };
    for _ in 0..100 {
        if sent(window) {
            break;
        }
        settle(app, window);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(sent(window), "{plugin}'s page never sent its tree");
    settle(app, window);
}

#[test]
fn a_web_page_is_never_made_without_the_permission() {
    let data = Data::temp();
    install(&data, "nope", json!({ "openUrl": ["https://"] }), false);
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    let id = window.update(|_, window, _| window.window_handle().window_id());
    let (did, _) = record(id);
    open_web(&app, &mut window, "nope");
    assert!(did.borrow().is_empty(), "nothing made: {:?}", did.borrow());
}

/// Under its page's own dialog a web page shows dimmed, as under Wings' own dialogs: a Chromium page with the dialog's
/// panel cut out of it, and a WebKit page drawn by GPUI at its place, under the dialog GPUI draws after it. Both hid there,
/// and a page whose engine does neither stays hidden.
#[test]
fn a_web_page_under_its_pages_own_dialog_shows_dimmed_around_the_dialog() {
    for (chromium, composites) in [(true, false), (false, true), (false, false)] {
        let data = Data::temp();
        install(&data, "covered", json!({ "webView": true }), true);
        let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
        let id = window.update(|_, window, _| window.window_handle().window_id());
        let (did, _, engine, composited) = record_all(id);
        engine.set(chromium);
        composited.set(composites);
        open_web(&app, &mut window, "covered");
        // Its web view ends with the pass, which a test app's end doesn't do: the next pass's page has the same id.
        let page = window.read(|w, _| w.shown.plugin_tabs.iter().find(|tab| tab.plugin == "covered").unwrap().page.entity_id());
        let _end = Forget(page);
        let did = did.borrow();
        assert!(did.iter().any(|did| matches!(did, Did::Made { .. })), "chromium {chromium}, composites {composites}: {did:?}");
        let over = did.iter().rev().find_map(|did| match did {
            Did::Over(over) => Some(over.clone()),
            _ => None,
        });
        if chromium {
            let over = over.expect("told what lies over it");
            assert!(over.dimmed, "{over:?}");
            assert_eq!(over.holes.len(), 1, "the dialog's panel: {over:?}");
            assert_eq!(last_place(&did), Some(true), "shown: {did:?}");
        } else if composites {
            assert_eq!(over, None);
            assert!(did.contains(&Did::Composited), "drawn at its place: {did:?}");
            assert_eq!(last_place(&did), Some(true), "shown under the dialog: {did:?}");
        } else {
            assert_eq!(over, None);
            assert_ne!(last_place(&did), Some(true), "never shown over the dialog: {did:?}");
        }
    }
}

/// Ends the web views of a page as it goes.
struct Forget(gpui::EntityId);

impl Drop for Forget {
    fn drop(&mut self) {
        crate::web::forget_page(self.0);
    }
}

/// A page that opens as a window with `args`, saves them, shows a web view at their `url`, and closes its own window when
/// its web view says it went somewhere: how the Browser pops out and goes back.
fn window_page() -> String {
    fake::script("pop", || {
        |cx: &mut Cx<'_>, hear: Hear<'_>| match hear {
            Hear::Start => {
                let args: Value = cx.link().view_args().and_then(|args| serde_json::from_str(&args).ok()).unwrap_or_default();
                cx.save("args", &args);
                let url = args["url"].clone();
                cx.render(&json!({ "id": 0, "type": "#root", "props": {}, "children": [{ "id": 1, "type": "WebView", "props": {
                    "name": "main", "url": url, "fill": true, "onState": "1:state",
                }, "children": [] }] }));
            }
            Hear::Event("1:state", _) => {
                cx.call("closeTab", json!({}));
            }
            _ => {}
        }
    })
}

#[test]
fn a_view_opens_in_a_window_of_its_own_with_its_args_shows_its_web_page_there_and_closes_it() {
    let data = Data::temp();
    let views = json!([{ "id": "web", "title": "Web", "page": "dist/web.html", "opens": ["tab", "window"], "multiple": true }]);
    data.install_script(
        "browser",
        json!({ "permissions": { "webView": true }, "contributes": { "views": views } }),
        &idle("main"),
        &[("web", &window_page())],
        "browser-scope",
    );
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    // The Browser's Pop out: the same address, in a window (`openView` with `as: "window"` and `args`).
    let args = json!({ "url": "https://example.com/docs" });
    window.update(|w, _, cx| w.open_plugin_window("browser", "web", Some(&args), None, cx).map(|_| ())).unwrap();
    until(&app, &mut window, "the window's page never had its args", |_| {
        data.saved("browser", "browser-scope", "args") == Some(json!({ "url": "https://example.com/docs" }))
    });
    let handle = window.read(|w, _| *w.plugin_ui.windows.values().next().unwrap());
    let id = handle.window_id();
    let (did, tells) = record(id);
    for _ in 0..50 {
        window.update(|_, _, cx| drop(handle.update(cx, |_, window, _| window.refresh())));
        settle(&app, &mut window);
        if last_place(&did.borrow()) == Some(true) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(did.borrow()[0], Did::Made { name: Some("browser".into()), keep_data: true, url: Some("https://example.com/docs".into()) });
    assert_eq!(last_place(&did.borrow()), Some(true), "shown in its window: {:?}", did.borrow());
    // The page closes its own window (the Browser's Put back, once it has opened the address in a tab).
    tells.borrow()[0].tell(Heard::State(State::default()));
    until(&app, &mut window, "the window stayed open", |w| w.plugin_ui.windows.is_empty());
    until(&app, &mut window, "its web page outlived its window", |_| did.borrow().last() == Some(&Did::Ended));
}

/// A page whose web view runs a script as it opens, which saves what came of it.
fn scripting_page() -> String {
    fake::script("web", || {
        |cx: &mut Cx<'_>, hear: Hear<'_>| match hear {
            Hear::Start => cx.render(&json!({ "id": 0, "type": "#root", "props": {}, "children": [{ "id": 1, "type": "WebView", "props": {
                "name": "main", "url": "https://example.com/", "fill": true, "onResult": "1:result",
                "command": { "action": "eval", "script": "return document.title", "token": 7 },
            }, "children": [] }] })),
            Hear::Event("1:result", payload) => cx.save("result", payload),
            _ => {}
        }
    })
}

#[test]
fn a_page_runs_scripts_in_its_web_pages_only_with_its_own_permission() {
    let data = Data::temp();
    let views = json!([{ "id": "web", "title": "Web", "page": "dist/web.html", "opens": ["tab"], "multiple": true }]);
    for (id, permissions) in [("viewer", json!({ "webView": true })), ("scripter", json!({ "webView": true, "webScripts": true }))] {
        data.install_script(id, json!({ "permissions": permissions, "contributes": { "views": views } }), &idle("main"), &[("web", &scripting_page())], &format!("{id}-scope"));
    }
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    let id = window.update(|_, window, _| window.window_handle().window_id());
    let (did, _) = record(id);
    window.update(|w, window, cx| assert!(w.open_plugin_view("viewer", "web", None, window, cx)));
    until(&app, &mut window, "the page never heard its script was refused", |_| {
        data.saved("viewer", "viewer-scope", "result") == Some(json!({ "token": 7, "error": crate::web::NO_SCRIPTS }))
    });
    settle(&app, &mut window);
    assert!(!did.borrow().iter().any(|did| matches!(did, Did::Went(..))), "nothing ran: {:?}", did.borrow());
    window.update(|w, window, cx| assert!(w.open_plugin_view("scripter", "web", None, window, cx)));
    until(&app, &mut window, "the script never ran", |_| did.borrow().iter().any(|did| matches!(did, Did::Went(crate::page::tree::WebGo::Eval { .. }, 7))));
}

#[test]
fn two_commands_sent_before_the_next_tree_both_run_in_order() {
    let data = Data::temp();
    let views = json!([{ "id": "web", "title": "Web", "page": "dist/web.html", "opens": ["tab"], "multiple": true }]);
    let page = fake::script("web", || {
        |cx: &mut Cx<'_>, hear: Hear<'_>| {
            if let Hear::Start = hear {
                cx.render(&json!({ "id": 0, "type": "#root", "props": {}, "children": [{ "id": 1, "type": "WebView", "props": {
                    "name": "main", "url": "https://example.com/", "fill": true,
                    "command": [
                        { "action": "load", "url": "https://example.com/a", "token": 1 },
                        { "action": "reload", "token": 2 },
                    ],
                }, "children": [] }] }));
            }
        }
    });
    data.install_script("browser", json!({ "permissions": { "webView": true }, "contributes": { "views": views } }), &idle("main"), &[("web", &page)], "browser-scope");
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    let id = window.update(|_, window, _| window.window_handle().window_id());
    let (did, _) = record(id);
    window.update(|w, window, cx| assert!(w.open_plugin_view("browser", "web", None, window, cx)));
    until(&app, &mut window, "the commands never ran", |_| did.borrow().iter().filter(|did| matches!(did, Did::Went(..))).count() == 2);
    let went: Vec<_> = did.borrow().iter().filter_map(|did| match did {
        Did::Went(go, token) => Some((go.clone(), *token)),
        _ => None,
    }).collect();
    use crate::page::tree::WebGo;
    assert_eq!(went, [(WebGo::Load("https://example.com/a".into()), 1), (WebGo::Reload { ignore_cache: false }, 2)]);
}

/// A page with an extension's button over its web view: the command to click it goes out as the page opens (with no click
/// of yours), on a press of the button (`token` 2), and again when its web view next tells it where it is (no click).
fn extension_page() -> String {
    fake::script("web", || {
        |cx: &mut Cx<'_>, hear: Hear<'_>| {
            let token = match hear {
                Hear::Start => 1,
                Hear::Event("2:click", _) => 2,
                Hear::Event("1:state", _) => 3,
                Hear::Event("1:result", payload) => {
                    let token = payload["token"].as_u64().unwrap_or_default();
                    return cx.save(&format!("result{token}"), payload);
                }
                _ => return,
            };
            cx.render(&json!({ "id": 0, "type": "#root", "props": {}, "children": [
                { "id": 2, "type": "Button", "props": { "onClick": "2:click" }, "children": [{ "id": 3, "type": "#text", "text": "Bitwarden" }] },
                { "id": 1, "type": "WebView", "props": {
                    "name": "main", "url": "https://example.com/", "fill": true, "onState": "1:state", "onResult": "1:result",
                    "command": { "action": "extension", "id": "e1", "token": token },
                }, "children": [] },
            ] }));
        }
    })
}

/// An extension's popup opens only on your click, as `copyText` copies: a plugin or an agent can't open one alone, and one
/// click opens one.
#[test]
fn an_extensions_button_is_clicked_only_right_after_your_click_and_once_for_it() {
    use crate::page::tree::WebGo;
    let data = Data::temp();
    let views = json!([{ "id": "web", "title": "Web", "page": "dist/web.html", "opens": ["tab"], "multiple": true }]);
    data.install_script("browser", json!({ "permissions": { "webView": true }, "contributes": { "views": views } }), &idle("main"), &[("web", &extension_page())], "browser-scope");
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    let id = window.update(|_, window, _| window.window_handle().window_id());
    let (did, tells) = record(id);
    window.update(|w, window, cx| assert!(w.open_plugin_view("browser", "web", None, window, cx)));
    let refused = |token: u64| Some(json!({ "token": token, "error": crate::web::NO_CLICK }));
    until(&app, &mut window, "the page's own click was never refused", |_| data.saved("browser", "browser-scope", "result1") == refused(1));
    until(&app, &mut window, "the web page was never made", |_| !did.borrow().is_empty());
    let clicked = |did: &[Did]| did.iter().filter_map(|did| if let Did::Went(go, token) = did { Some((go.clone(), *token)) } else { None }).collect::<Vec<_>>();
    assert!(clicked(&did.borrow()).is_empty(), "nothing clicked without you: {:?}", did.borrow());

    window.update(|w, _, cx| assert!(w.shown.plugin_tabs.iter().find(|tab| tab.plugin == "browser").unwrap().page.read(cx).press("Bitwarden", 0)));
    until(&app, &mut window, "your click never reached the extension", |_| !clicked(&did.borrow()).is_empty());
    assert_eq!(clicked(&did.borrow()), [(WebGo::Extension("e1".into()), 2)]);

    // The click is used up: the next one the page sends alone is refused.
    tells.borrow()[0].tell(Heard::State(State::default()));
    until(&app, &mut window, "a second click on one of yours was let through", |_| data.saved("browser", "browser-scope", "result3") == refused(3));
    assert_eq!(clicked(&did.borrow()).len(), 1);
}

/// A page with two web views, "a" and "b", one of them hidden (a tab in the background): "b" is the hidden one until either
/// tells its state, which swaps them. `live` asks for the hidden one to keep rendering; "b" has a command to run.
fn tabs_page(live: bool) -> String {
    fake::script("web", move || {
        let mut swapped = false;
        move |cx: &mut Cx<'_>, hear: Hear<'_>| {
            match hear {
                Hear::Start => {}
                Hear::Event("a:state" | "b:state", _) => swapped = !swapped,
                _ => return,
            }
            let view = |id: u64, name: &str, hidden: bool| json!({ "id": id, "type": "WebView", "props": {
                "name": name, "url": "https://example.com/", "fill": true, "hidden": hidden, "live": live,
                "onState": format!("{name}:state"), "command": { "action": "reload", "token": 1 },
            }, "children": [] });
            cx.render(&json!({ "id": 0, "type": "#root", "props": {}, "children": [view(1, "a", swapped), view(2, "b", !swapped)] }));
        }
    })
}

fn install_tabs(data: &Data, live: bool) {
    let views = json!([{ "id": "web", "title": "Web", "page": "dist/web.html", "opens": ["tab"], "multiple": true }]);
    data.install_script("browser", json!({ "permissions": { "webView": true }, "contributes": { "views": views } }), &idle("main"), &[("web", &tabs_page(live))], "browser-scope");
}

fn made(did: &[Did]) -> usize {
    did.iter().filter(|did| matches!(did, Did::Made { .. })).count()
}

/// A hidden web view draws no place and takes no room, so the page's other one fills it; its view is made anyway, once the
/// page's shown one has a size, runs the command sent to it, and is never put at a place.
#[test]
fn a_hidden_web_view_leaves_no_place_yet_is_made_and_runs_its_commands() {
    let data = Data::temp();
    install_tabs(&data, false);
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    let id = window.update(|_, window, _| window.window_handle().window_id());
    let (did, _) = record(id);
    open_web(&app, &mut window, "browser");
    until(&app, &mut window, "the hidden view never ran its command", |_| {
        made(&did.borrow()) == 2 && did.borrow().iter().filter(|did| matches!(did, Did::Went(..))).count() == 2
    });
    settle(&app, &mut window);
    let places = crate::ui::slots::shown(id, crate::web::LAYER);
    assert_eq!(places.len(), 1, "only the shown view leaves a place");
    let did = did.borrow();
    let shown: Vec<_> = did.iter().filter(|did| matches!(did, Did::Placed(Some(_)))).collect();
    assert_eq!(shown.len(), 1, "{did:?}");
    assert!(did.iter().all(|did| !matches!(did, Did::Live(_))), "not live: {did:?}");
    assert!(did.contains(&Did::Placed(None)), "the hidden one is put away, not shown: {did:?}");
}

/// What a page's hidden web view is asked to do once the page's shown one has a frame: the frame it was kept live at, and
/// whether it was put away.
fn hidden_view_after_settling(live: bool) -> (Option<Bounds<Pixels>>, Vec<Did>) {
    let data = Data::temp();
    install_tabs(&data, live);
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    let id = window.update(|_, window, _| window.window_handle().window_id());
    let (did, _) = record(id);
    open_web(&app, &mut window, "browser");
    until(&app, &mut window, "the hidden view was never made", |_| made(&did.borrow()) == 2);
    settle(&app, &mut window);
    let did = did.borrow().clone();
    let frame = did.iter().find_map(|did| match did {
        Did::Placed(Some(at)) => Some(*at),
        _ => None,
    });
    (frame, did)
}

/// A hidden web view the page asks to keep live is kept rendering at the frame of the page's shown one.
#[test]
fn a_live_hidden_web_view_is_kept_at_the_shown_ones_frame() {
    let (frame, did) = hidden_view_after_settling(true);
    assert_eq!(did.iter().filter(|did| matches!(did, Did::Live(_))).collect::<Vec<_>>(), [&Did::Live(frame.unwrap())], "{did:?}");
}

/// Without `live`, a hidden web view is hidden as an off-screen one is.
#[test]
fn a_hidden_web_view_that_is_not_live_is_put_away() {
    let (_, did) = hidden_view_after_settling(false);
    assert!(did.iter().all(|did| !matches!(did, Did::Live(_))) && did.contains(&Did::Placed(None)), "{did:?}");
}

/// Swapping which of two web views is hidden shows the other at the place and puts the first away, without making either
/// again.
#[test]
fn swapping_which_web_view_is_hidden_shows_the_other_without_making_it_again() {
    let data = Data::temp();
    install_tabs(&data, true);
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    let id = window.update(|_, window, _| window.window_handle().window_id());
    let (did, tells) = record(id);
    open_web(&app, &mut window, "browser");
    until(&app, &mut window, "the hidden view was never made", |_| made(&did.borrow()) == 2);
    settle(&app, &mut window);
    let before = did.borrow().len();
    // A view tells its state, and the page swaps them.
    tells.borrow()[0].tell(Heard::State(State { url: "https://example.com/a".into(), ..State::default() }));
    until(&app, &mut window, "the page never swapped its web views", |_| did.borrow().len() > before);
    settle(&app, &mut window);
    let did = did.borrow();
    let after = &did[before..];
    assert_eq!(made(&did), 2, "neither is made again: {did:?}");
    let frame = did.iter().find_map(|did| match did {
        Did::Placed(Some(at)) => Some(*at),
        _ => None,
    });
    assert!(after.contains(&Did::Placed(Some(frame.unwrap()))), "the other is shown at the place: {after:?}");
    assert!(after.iter().any(|did| matches!(did, Did::Live(_))), "the first is kept live: {after:?}");
    assert_eq!(crate::ui::slots::shown(id, crate::web::LAYER).len(), 1);
}

/// A live hidden web view stays live while its page's Wings tab is in the background: an agent's tab the person never
/// looked at went on working.
#[test]
fn a_live_hidden_web_view_stays_live_while_its_tab_is_in_the_background() {
    let data = Data::temp();
    install_tabs(&data, true);
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    let id = window.update(|_, window, _| window.window_handle().window_id());
    let (did, _) = record(id);
    open_web(&app, &mut window, "browser");
    until(&app, &mut window, "the hidden view was never made", |_| made(&did.borrow()) == 2);
    settle(&app, &mut window);
    let frame = did.borrow().iter().find_map(|did| match did {
        Did::Placed(Some(at)) => Some(*at),
        _ => None,
    });
    let before = did.borrow().len();
    window.update(|w, window, cx| w.new_terminal(window, cx));
    // Both are an agent's here: the shown one is kept live where it was too.
    until(&app, &mut window, "the shown view was never kept live", |_| did.borrow()[before..].contains(&Did::Live(frame.unwrap())));
    settle(&app, &mut window);
    let did = did.borrow();
    assert!(!did[before..].contains(&Did::Placed(None)), "neither is put away: {:?}", &did[before..]);
}

/// A page with a shown web view "a", which adds a hidden live one, "c", once "a" tells its state: an agent's new tab.
fn growing_page() -> String {
    fake::script("web", move || {
        let mut grown = false;
        move |cx: &mut Cx<'_>, hear: Hear<'_>| {
            match hear {
                Hear::Start => {}
                Hear::Event("a:state", _) => grown = true,
                _ => return,
            }
            let view = |id: u64, name: &str, hidden: bool| json!({ "id": id, "type": "WebView", "props": {
                "name": name, "url": "https://example.com/", "fill": true, "hidden": hidden, "live": hidden,
                "onState": format!("{name}:state"),
            }, "children": [] });
            let mut children = vec![view(1, "a", false)];
            if grown {
                children.push(view(2, "c", true));
            }
            cx.render(&json!({ "id": 0, "type": "#root", "props": {}, "children": children }));
        }
    })
}

/// A tab an agent opens while the person looks at another Wings tab is made, and kept live at the size its page's web
/// view had: it waited for one, and the agent's calls to it never came back.
#[test]
fn a_new_hidden_tab_of_a_page_in_the_background_is_made_at_the_pages_last_size() {
    let data = Data::temp();
    let views = json!([{ "id": "web", "title": "Web", "page": "dist/web.html", "opens": ["tab"], "multiple": true }]);
    data.install_script("browser", json!({ "permissions": { "webView": true }, "contributes": { "views": views } }), &idle("main"), &[("web", &growing_page())], "browser-scope");
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    let id = window.update(|_, window, _| window.window_handle().window_id());
    let (did, tells) = record(id);
    open_web(&app, &mut window, "browser");
    until(&app, &mut window, "the page's web view was never shown", |_| did.borrow().iter().any(|did| matches!(did, Did::Placed(Some(_)))));
    let frame = did.borrow().iter().find_map(|did| match did {
        Did::Placed(Some(at)) => Some(*at),
        _ => None,
    });
    window.update(|w, window, cx| w.new_terminal(window, cx));
    settle(&app, &mut window);
    tells.borrow()[0].tell(Heard::State(State { url: "https://example.com/a".into(), ..State::default() }));
    until(&app, &mut window, "the new tab was never made", |_| made(&did.borrow()) == 2);
    settle(&app, &mut window);
    assert!(did.borrow().contains(&Did::Live(frame.unwrap())), "{:?}", did.borrow());
}

/// A page whose one web view is an agent's (`live`), shown.
fn agent_page() -> String {
    fake::script("web", move || {
        move |cx: &mut Cx<'_>, hear: Hear<'_>| {
            if let Hear::Start = hear {
                cx.render(&json!({ "id": 0, "type": "#root", "props": {}, "children": [{ "id": 1, "type": "WebView", "props": {
                    "name": "a", "url": "https://example.com/", "fill": true, "live": true,
                }, "children": [] }] }));
            }
        }
    })
}

/// An agent's tab that is on screen goes on rendering where it was once its Wings tab goes to the background, rather than
/// being put away: its recording got one frame and its screenshots stopped coming.
#[test]
fn an_agents_shown_tab_stays_live_while_its_wings_tab_is_in_the_background() {
    let data = Data::temp();
    let views = json!([{ "id": "web", "title": "Web", "page": "dist/web.html", "opens": ["tab"], "multiple": true }]);
    data.install_script("browser", json!({ "permissions": { "webView": true }, "contributes": { "views": views } }), &idle("main"), &[("web", &agent_page())], "browser-scope");
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    let id = window.update(|_, window, _| window.window_handle().window_id());
    let (did, _) = record(id);
    open_web(&app, &mut window, "browser");
    until(&app, &mut window, "the view was never shown", |_| did.borrow().iter().any(|did| matches!(did, Did::Placed(Some(_)))));
    let frame = did.borrow().iter().find_map(|did| match did {
        Did::Placed(Some(at)) => Some(*at),
        _ => None,
    });
    let before = did.borrow().len();
    window.update(|w, window, cx| w.new_terminal(window, cx));
    until(&app, &mut window, "the view was never kept live", |_| did.borrow()[before..].contains(&Did::Live(frame.unwrap())));
    settle(&app, &mut window);
    assert!(!did.borrow()[before..].contains(&Did::Placed(None)), "not put away: {:?}", &did.borrow()[before..]);
}

/// An agent's page put back into a tab was made in the window it was put back from when that one drew before the tab did,
/// and stayed black once that window closed. A page's web view is made in the window that holds the page, whichever draws.
#[test]
fn a_live_page_is_made_in_the_window_that_holds_it_whichever_draws_first() {
    let data = Data::temp();
    let views = json!([{ "id": "web", "title": "Web", "page": "dist/web.html", "opens": ["tab", "window"], "multiple": true }]);
    data.install_script("browser", json!({ "permissions": { "webView": true }, "contributes": { "views": views } }), &idle("main"), &[("web", &idle("web"))], "browser-scope");
    let (_app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    let (in_main, _) = record(window.update(|_, window, _| window.window_handle().window_id()));
    window.update(|w, _, cx| w.open_plugin_window("browser", "web", None, None, cx).map(|_| ())).unwrap();
    let handle = window.read(|w, _| *w.plugin_ui.windows.values().next().unwrap());
    let (in_popped, _) = record(handle.window_id());
    let popped_page = window.read(|_, cx| handle.read(cx).unwrap().page_id());
    let agents = |page, name: &'static str| {
        let profile = Profile { plugin: name.into(), scope: "s".into(), dir: "/unused".into(), partition: String::new() };
        let spec = Spec { name: name.into(), url: None, keep_data: true, commands: Vec::new(), hidden: true, live: true, popup: None, popups: false, downloads: false, partition: String::new() };
        let (told, _) = async_channel::unbounded();
        crate::web::update(page, &profile, &[spec], &told, false, &mut || false);
    };
    let made_in = |did: &std::cell::RefCell<Vec<Did>>| did.borrow().iter().filter_map(|did| match did {
        Did::Made { name, .. } => name.clone(),
        _ => None,
    }).collect::<Vec<_>>();
    // A page of a tab, with the other window drawing first.
    let tab_page = gpui::EntityId::from(u64::MAX >> 1);
    agents(tab_page, "tab");
    window.update(|_, _, cx| handle.update(cx, |_, window, cx| crate::web::place(window, cx)).unwrap());
    window.update(|_, window, cx| crate::web::place(window, cx));
    assert_eq!((made_in(&in_popped), made_in(&in_main)), (vec![], vec!["tab".to_owned()]));
    // A page of the other window, with the main one drawing first.
    agents(popped_page, "popped");
    window.update(|_, window, cx| crate::web::place(window, cx));
    window.update(|_, _, cx| handle.update(cx, |_, window, cx| crate::web::place(window, cx)).unwrap());
    assert_eq!((made_in(&in_popped), made_in(&in_main)), (vec!["popped".to_owned()], vec!["tab".to_owned()]));
    crate::web::forget_page(tab_page);
}

/// A page whose view `main` shows the windows it opens as views of their own: the first window it hears of becomes the
/// view `pop`, which takes the view made for it, until it closes itself. It saves what each hears.
fn popup_page() -> String {
    fake::script("web", || {
        let mut taken: Option<Value> = None;
        let mut closed = false;
        move |cx: &mut Cx<'_>, hear: Hear<'_>| {
            match hear {
                Hear::Start => {}
                Hear::Event("1:popup", payload) => {
                    cx.save(&format!("popup{}", payload["popup"]), payload);
                    if taken.is_some() {
                        return;
                    }
                    taken = Some(payload.clone());
                }
                Hear::Event("1:download", payload) => return cx.save(&format!("download{}", payload["id"]), payload),
                Hear::Event("2:state", payload) => return cx.save("pop-state", payload),
                Hear::Event("2:close", _) => {
                    cx.save("pop-closed", &json!(true));
                    closed = true;
                }
                _ => return,
            }
            let mut children = vec![json!({ "id": 1, "type": "WebView", "props": {
                "name": "main", "url": "https://app.example/", "fill": true,
                "onPopup": "1:popup", "onDownload": "1:download",
            }, "children": [] })];
            if let (Some(popup), false) = (&taken, closed) {
                children.push(json!({ "id": 2, "type": "WebView", "props": {
                    "name": "pop", "url": popup["url"], "popup": popup["popup"], "fill": true, "onState": "2:state", "onClose": "2:close",
                }, "children": [] }));
            }
            cx.render(&json!({ "id": 0, "type": "#root", "props": {}, "children": children }));
        }
    })
}

/// A window a page opens (a sign-in's `window.open`) is the view its engine made for it, with its opener, which the
/// page's node takes rather than making one at its address: what it said before the node took it reaches the node, its
/// `window.close()` reaches the page, and a popup the page never takes ends with the page. A download is heard by its view,
/// or by another of the page's once its view is gone. A view whose node hears none of this gets no windows or downloads.
#[test]
fn a_window_a_page_opens_is_the_view_its_engine_made_which_the_page_takes_with_what_it_said() {
    use crate::web::{downloads::Report, testing::open_popup};
    let data = Data::temp();
    let views = json!([{ "id": "web", "title": "Web", "page": "dist/web.html", "opens": ["tab"], "multiple": true }]);
    data.install_script("browser", json!({ "permissions": { "webView": true }, "contributes": { "views": views } }), &idle("main"), &[("web", &popup_page())], "browser-scope");
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    let id = window.update(|_, window, _| window.window_handle().window_id());
    let (did, tells) = record(id);
    let tab = window.update(|w, window, cx| {
        assert!(w.open_plugin_view("browser", "web", None, window, cx));
        w.shown.plugin_tabs.iter().find(|tab| tab.plugin == "browser").unwrap().id
    });
    until(&app, &mut window, "the web page was never made", |_| !did.borrow().is_empty());
    settle(&app, &mut window);
    let opener = tells.borrow()[0].clone();
    assert!(opener.popups() && opener.downloads(), "its node hears windows and downloads");

    let popup = open_popup(&opener, &did, "https://login.example/authorize");
    // A window opened at a file starts its download before the page has made its tab: it hears downloads already.
    assert!(popup.downloads(), "a window whose opener's page hears downloads downloads from the start");
    // It loads before the page has a node for it.
    popup.tell(Heard::State(State { url: "https://login.example/authorize?client=1".into(), loading: true, ..State::default() }));
    until(&app, &mut window, "the page never heard of the window", |_| {
        data.saved("browser", "browser-scope", "popup1") == Some(json!({ "url": "https://login.example/authorize", "background": false, "popup": 1 }))
    });
    until(&app, &mut window, "the window's node never heard what it said before it was taken", |_| {
        data.saved("browser", "browser-scope", "pop-state").is_some_and(|state| state["url"] == "https://login.example/authorize?client=1")
    });
    settle(&app, &mut window);
    let made = |did: &[Did]| did.iter().filter(|did| matches!(did, Did::Made { .. })).count();
    assert_eq!(made(&did.borrow()), 1, "the window's view is the one its engine made, not a new one: {:?}", did.borrow());

    // A download is its own view's; once that view is gone, another of the page's hears it.
    let report = |id: u64| Report { id, url: "https://app.example/report.pdf".into(), name: "report.pdf".into(), path: "/Users/me/Downloads/report.pdf".into(), state: "progress", received: 10, total: Some(100), error: None };
    opener.tell(Heard::Download(report(1)));
    until(&app, &mut window, "the page never heard its download", |_| data.saved("browser", "browser-scope", "download1").is_some_and(|heard| heard["state"] == "progress" && heard["total"] == 100));
    assert!(data.saved("browser", "browser-scope", "download1").unwrap().get("rerouted").is_none(), "its own view's");

    popup.tell(Heard::Closed);
    until(&app, &mut window, "the page never heard its window close", |_| data.saved("browser", "browser-scope", "pop-closed") == Some(json!(true)));
    settle(&app, &mut window);
    popup.tell(Heard::Download(report(2)));
    until(&app, &mut window, "a download of a closed view went unheard", |_| data.saved("browser", "browser-scope", "download2").is_some());
    // Marked, so the page doesn't take another view's word for whose download it is.
    assert_eq!(data.saved("browser", "browser-scope", "download2").unwrap()["rerouted"], json!(true));

    // A file Wings can't mark as from the web (here: gone before it was marked) doesn't count as downloaded: macOS wouldn't
    // check it before it opens.
    let profile = crate::web::Profile::of("browser", "browser-scope", &std::env::temp_dir().join("wings-web-tests-storage"));
    let (id, _) = crate::web::downloads::begin(&opener, &profile, "https://app.example/tool.dmg", "https://app.example/", "tool.dmg", false, std::rc::Rc::new(|| {})).expect("a download");
    crate::web::downloads::finished(id, Some(std::env::temp_dir().join("wings-web-tests-gone").join("tool.dmg")));
    let key = format!("download{id}");
    until(&app, &mut window, "an unmarked download was never reported", |_| data.saved("browser", "browser-scope", &key).is_some_and(|heard| heard["state"] != "progress"));
    let heard = data.saved("browser", "browser-scope", &key).unwrap();
    assert_eq!(heard["state"], "failed", "{heard}");
    assert!(heard["error"].as_str().unwrap().contains("mark the file as downloaded from the web"), "{heard}");

    // A second window it never takes ends with the page.
    open_popup(&opener, &did, "https://elsewhere.example/");
    until(&app, &mut window, "the page never heard of the second window", |_| data.saved("browser", "browser-scope", "popup2").is_some());
    let ended = |did: &[Did]| did.iter().filter(|did| **did == Did::Ended).count();
    assert_eq!(ended(&did.borrow()), 1, "only the closed window's view ended: {:?}", did.borrow());
    window.update(|w, window, cx| {
        let index = w.shown.plugin_tabs.iter().position(|t| t.id == tab).unwrap();
        w.close_plugin_tab(index, window, cx);
    });
    settle(&app, &mut window);
    until(&app, &mut window, "a view outlived its page", |_| ended(&did.borrow()) == 3);
}

/// A page's view whose node hears neither windows nor downloads gets neither: its engine loads such a link in it, and
/// downloads nothing, as before.
#[test]
fn a_view_that_hears_no_windows_or_downloads_gets_none() {
    let data = Data::temp();
    install(&data, "browser", json!({ "webView": true }), false);
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    let id = window.update(|_, window, _| window.window_handle().window_id());
    let (did, tells) = record(id);
    window.update(|w, window, cx| assert!(w.open_plugin_view("browser", "web", None, window, cx)));
    until(&app, &mut window, "the web page was never made", |_| !did.borrow().is_empty());
    settle(&app, &mut window);
    let tell = tells.borrow()[0].clone();
    assert!(!tell.popups() && !tell.downloads());
}

/// A web view is an AppKit view, placed in the window's real points: zoomed, it is placed again at its place times the
/// zoom, so it still lines up with the page that leaves its place.
#[test]
fn a_web_page_is_placed_again_in_the_zoomed_windows_points() {
    let data = Data::temp();
    install(&data, "browser", json!({ "webView": true }), false);
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    let id = window.update(|_, window, _| window.window_handle().window_id());
    let (did, _) = record(id);
    window.update(|w, window, cx| assert!(w.open_plugin_view("browser", "web", None, window, cx)));
    until(&app, &mut window, "the web page was never made", |_| !did.borrow().is_empty());
    settle(&app, &mut window);
    let placed = |did: &[Did]| {
        did.iter().rev().find_map(|did| match did {
            Did::Placed(Some(at)) => Some(*at),
            _ => None,
        })
    };
    let at = placed(&did.borrow()).expect("shown at its place");
    let before = did.borrow().len();
    // The test window keeps its size, so the page leaves the same place, in points 1.1 times as large.
    press(&mut window, "=");
    settle(&app, &mut window);
    assert_eq!(crate::ui::zoom::level(), 1.1);
    let zoomed = placed(&did.borrow()[before..]).expect("placed again for the zoom");
    assert_eq!(zoomed, crate::ui::zoom::scale_bounds(at, 1.1));
}

/// Close all in the Browser's settings, both as they ship: every Browser tab goes, one in a project that isn't on screen
/// too, its web view with it, and the settings say how many.
#[test]
fn close_all_in_the_browsers_settings_closes_its_tabs_in_every_open_project() {
    let data = Data::temp();
    let shipped = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/browser");
    data.install_folder(&shipped, "browser-scope");
    let (app, mut window) = open_plugins(&data, &Arc::default(), |_| {});
    until(&app, &mut window, "the Browser never started", |w| w.plugins.len() == 1);
    let id = window.update(|_, window, _| window.window_handle().window_id());
    let (did, _tells) = record(id);
    let made = |did: &[Did]| did.iter().filter(|did| matches!(did, Did::Made { .. })).count();
    let ended = |did: &[Did]| did.iter().filter(|did| matches!(did, Did::Ended)).count();
    let open = |window: &mut TestAppWindow<Workspace>, url: &str| {
        let args = Some(json!({ "url": url }));
        window.update(|w, window, cx| assert!(w.open_plugin_view("browser", "browser", args, window, cx)));
    };
    open(&mut window, "https://a.example/");
    until(&app, &mut window, "the first page never showed", |_| made(&did.borrow()) == 1);
    let other = data.paths().dir.join("other-project");
    std::fs::create_dir_all(&other).unwrap();
    window.update(|w, window, cx| w.switch_project(other, window, cx));
    open(&mut window, "https://b.example/");
    until(&app, &mut window, "the second page never showed", |_| made(&did.borrow()) == 2);
    settle(&app, &mut window);

    let settings = window.update(|w, _, cx| {
        let installed = &w.plugins[0];
        let (host, source) = (installed.host.clone(), installed.settings.as_ref().unwrap().source.clone());
        gpui::AppContext::new(cx, |cx| crate::page::PageView::in_plugin(&host, &source, cx))
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut wait = |window: &mut TestAppWindow<Workspace>, words: &str| {
        while !window.read(|_, cx| settings.read(cx).text().contains(words)) {
            assert!(std::time::Instant::now() < deadline, "the settings never said {words}");
            app.run_until_parked();
            window.draw();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    wait(&mut window, "Close all tabs");
    assert!(window.update(|_, _, cx| settings.read(cx).press("Close all", 0)));
    until(&app, &mut window, "a Browser tab stayed open", |w| w.all_plugin_tabs().count() == 0);
    wait(&mut window, "Closed 2 tabs.");
    until(&app, &mut window, "a web view outlived its tab", |_| ended(&did.borrow()) == 2);
}

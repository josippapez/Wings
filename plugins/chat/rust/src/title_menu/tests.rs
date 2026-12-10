use super::*;
use serde_json::{Value, json};
use std::{cell::RefCell, rc::Rc};

/// A project with this chat at work, another chat that waits on you, a terminal running node and a page.
fn listed() -> Value {
    json!([
        { "tab": "1", "kind": "chat", "title": "Round the discount", "state": "working", "running": [], "current": true },
        { "tab": "2", "kind": "chat", "title": "Fix the cart", "state": "blocked", "running": [], "current": false },
        { "tab": "3", "kind": "terminal", "title": "pnpm dev", "state": null, "running": ["node"], "current": false },
        { "tab": "4", "kind": "page", "plugin": "browser", "view": "web", "title": "Browser", "icon": "globe", "state": null, "running": [], "current": false },
    ])
}

fn found<'a>(node: &'a Value, matches: &dyn Fn(&Value) -> bool, out: &mut Vec<&'a Value>) {
    if matches(node) {
        out.push(node);
    }
    for child in node["children"].as_array().into_iter().flatten() {
        found(child, matches, out);
    }
}

/// The page's menu of tabs, and the handlers of the page.
fn menu() -> (Value, wings_plugin::ui::Handlers) {
    let (tree, handlers) = chat::with(|c| wings_plugin::ui::export(vec![crate::view::chat_page(c)]));
    let mut menus = Vec::new();
    found(&tree[0], &|n| n["type"] == "Menu" && n["props"]["search"]["placeholder"] == "Search tabs", &mut menus);
    assert_eq!(menus.len(), 1, "the title is the menu's button: {}", tree[0]);
    (menus[0].clone(), handlers)
}

fn said(node: &Value) -> String {
    let mut words = Vec::new();
    found(node, &|n| n["type"] == "#text", &mut words);
    words.iter().filter_map(|n| n["text"].as_str()).collect()
}

/// Each item after the menu's button as `heading:<text>` or its text, with `*` for the checked one and its dot.
fn rows(menu: &Value) -> Vec<String> {
    menu["children"].as_array().unwrap()[1..]
        .iter()
        .map(|n| {
            if n["type"] == "Heading" {
                return format!("heading:{}", said(n));
            }
            let dot = n["children"].as_array().unwrap().iter().find(|c| c["type"] == "Dot").map(|d| {
                d["props"]["state"].as_str().map_or_else(|| format!(" tone:{}", d["props"]["tone"].as_str().unwrap_or("-")), |state| format!(" {state}"))
            });
            format!("{}{}{}", said(n), if n["props"]["pressed"] == true { "*" } else { "" }, dot.unwrap_or_default())
        })
        .collect()
}

#[test]
fn the_title_opens_the_projects_tabs_by_kind_then_new_and_search_everything() {
    crate::project_tabs::heard(listed().as_array().unwrap());
    let (menu, _) = menu();
    assert_eq!(
        rows(&menu),
        [
            "heading:Chats",
            "Round the discount* working",
            "Fix the cart blocked",
            "heading:Terminals · open beside the chat",
            "pnpm dev tone:info",
            "heading:Pages",
            "Browser",
            "heading:",
            "New chat",
            "New terminal",
            "Search everything ⌘K",
        ]
    );
    let items = &menu["children"].as_array().unwrap()[1..];
    // Only the last row shows whatever is typed.
    assert_eq!(items.iter().map(|n| n["props"]["keep"] == true).filter(|kept| *kept).count(), 1);
    assert_eq!(items.last().unwrap()["props"]["keep"], true);
    // Each row of a tab has its icon.
    assert!(items.iter().filter(|n| n["type"] == "Button").all(|n| n["children"].as_array().unwrap().iter().any(|c| c["type"] == "Svg")));
    // The button keeps the title's name, cut short when the header is narrow.
    let trigger = &menu["children"][0];
    assert_eq!(trigger["props"]["label"], "Chat");
    assert!(trigger.to_string().contains("\"truncate\":true"), "{trigger}");
    assert_eq!(menu["props"]["shrink"], true);
    // Drawn as a chip, so it reads as a button: the app draws it raised, and the chevron is the page's own.
    assert_eq!(menu["props"]["trigger"], "chip");
    assert_ne!(trigger["props"]["variant"], "ghost");
    assert!(trigger["children"].as_array().unwrap().iter().any(|c| c["type"] == "Svg"), "{trigger}");
}

#[test]
fn a_terminal_docked_beside_this_chat_has_the_docks_mark() {
    let mut tabs = listed();
    tabs.as_array_mut().unwrap().push(json!({ "tab": "5", "kind": "terminal", "title": "cargo watch", "state": null, "running": [], "current": false, "docked": true }));
    crate::project_tabs::heard(tabs.as_array().unwrap());
    let (menu, _) = menu();
    let glyph = |title: &str| {
        let mut rows = Vec::new();
        found(&menu, &|n| n["type"] == "Button" && said(n) == title, &mut rows);
        rows[0]["children"].as_array().unwrap().iter().find(|c| c["type"] == "Svg").unwrap()["props"]["shapes"].to_string()
    };
    let docked = wings_plugin::ui::tree_json(icon(24, 2.0, &icons::PANEL_RIGHT))["props"]["shapes"].to_string();
    assert_eq!(glyph("cargo watch"), docked);
    assert_ne!(glyph("pnpm dev"), docked, "one not docked keeps the terminal's icon");
}

#[test]
fn a_pick_shows_the_tab_and_search_everything_takes_what_was_typed_to_the_palette() {
    let calls = Rc::new(RefCell::new(Vec::<(String, Value)>::new()));
    let kept = calls.clone();
    wings_plugin::host::testing::answer(move |method, params| {
        kept.borrow_mut().push((method.to_owned(), params.clone()));
        Ok(Value::Null)
    });
    crate::project_tabs::heard(listed().as_array().unwrap());
    chat::with(|c| c.cwd = "/work/shop".into());
    let (menu, handlers) = menu();
    let item = |text: &str| {
        let mut items = Vec::new();
        found(&menu, &|n| n["type"] == "Button" && said(n) == text, &mut items);
        items[0]["props"]["onClick"].as_str().unwrap().to_owned()
    };
    assert!(handlers.call(&item("pnpm dev"), &json!({ "query": "pnpm" })));
    assert!(handlers.call(&item("Search everything ⌘K"), &json!({ "query": "build logs" })));
    assert!(handlers.call(&item("Search everything ⌘K"), &json!({ "query": "" })));
    assert!(handlers.call(&item("New terminal"), &json!({ "query": "" })));
    wings_plugin::task::block_on(async {});
    let calls = calls.borrow();
    assert!(calls.contains(&("showProjectTab".into(), json!({ "tab": "3" }))), "{calls:?}");
    assert!(calls.contains(&("openPalette".into(), json!({ "query": "build logs" }))), "{calls:?}");
    assert!(calls.contains(&("openPalette".into(), json!({ "query": null }))), "nothing typed opens the palette empty: {calls:?}");
    assert!(calls.iter().any(|(method, params)| method == "openPane" && params["cwd"] == "/work/shop" && params["placement"] == "beside"), "{calls:?}");
}

#[test]
fn every_tab_but_this_chat_has_an_x_that_closes_it() {
    let calls = Rc::new(RefCell::new(Vec::<(String, Value)>::new()));
    let kept = calls.clone();
    wings_plugin::host::testing::answer(move |method, params| {
        kept.borrow_mut().push((method.to_owned(), params.clone()));
        Ok(Value::Null)
    });
    crate::project_tabs::heard(listed().as_array().unwrap());
    let (menu, handlers) = menu();
    let close = |text: &str| {
        let mut items = Vec::new();
        found(&menu, &|n| n["type"] == "Button" && said(n) == text, &mut items);
        items[0]["props"]["onClose"].as_str().map(str::to_owned)
    };
    assert_eq!(close("Round the discount"), None, "this chat has no X");
    assert_eq!(close("New chat"), None);
    assert!(handlers.call(&close("pnpm dev").expect("a terminal's X"), &Value::Null));
    assert!(handlers.call(&close("Fix the cart").expect("another chat's X"), &Value::Null));
    wings_plugin::task::block_on(async {});
    assert_eq!(
        *calls.borrow(),
        [("closeProjectTab".into(), json!({ "tab": "3" })), ("closeProjectTab".into(), json!({ "tab": "2" }))]
    );
}

#[test]
fn without_the_list_the_menu_has_new_chat_new_terminal_and_search_everything() {
    let (menu, _) = menu();
    assert_eq!(rows(&menu), ["New chat", "New terminal", "Search everything ⌘K"]);
}

#[test]
fn the_titles_dot_tells_of_another_tab_at_work_and_warns_of_one_that_waits_on_you() {
    let tab = |state: Option<&str>, running: &[&str], current: bool| ProjectTab {
        tab: "1".into(),
        kind: Kind::Chat,
        plugin: None,
        view: None,
        title: "A tab".into(),
        icon: None,
        state: state.map(str::to_owned),
        running: running.iter().map(|program| (*program).to_owned()).collect(),
        current,
        docked: false,
    };
    assert_eq!(busy(&[]), None);
    assert_eq!(busy(&[tab(Some("working"), &["node"], true), tab(Some("blocked"), &[], true)]), None, "not for this chat's own tab");
    assert_eq!(busy(&[tab(Some("idle"), &[], false), tab(Some("done"), &[], false)]), None);
    assert_eq!(busy(&[tab(None, &["node"], false)]), Some(Busy::Running));
    assert_eq!(busy(&[tab(Some("working"), &[], false)]), Some(Busy::Running));
    assert_eq!(busy(&[tab(Some("working"), &[], false), tab(Some("blocked"), &[], false)]), Some(Busy::Blocked), "waiting on you wins");

    // Drawn beside the title as a still dot, a warning one for a tab that waits on you.
    crate::project_tabs::heard(listed().as_array().unwrap());
    let (menu, _) = menu();
    let mut dots = Vec::new();
    found(&menu["children"][0], &|n| n["type"] == "Dot", &mut dots);
    assert_eq!(dots.len(), 1, "{}", menu["children"][0]);
    assert_eq!(dots[0]["props"]["tone"], "warn");
    assert!(dots[0]["props"]["state"].is_null(), "a still dot, not an agent's turning one");
}

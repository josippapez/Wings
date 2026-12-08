use super::*;
use serde_json::{Value, json};
use std::{cell::RefCell, rc::Rc};

/// A project with this chat, another chat that waits on you, a terminal running node and a page.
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

fn page() -> (Value, wings_plugin::ui::Handlers) {
    let (tree, handlers) = chat::with(|c| wings_plugin::ui::export(vec![crate::view::chat_page(c)]));
    (tree[0].clone(), handlers)
}

fn rail_of(page: &Value) -> Option<&Value> {
    let mut rails = Vec::new();
    found(page, &|n| n["type"] == "Split" && n["props"]["defaultSize"] == WIDTH, &mut rails);
    rails.first().map(|split| &split["children"][0])
}

#[test]
fn the_rail_is_off_by_default_and_the_page_is_as_before() {
    assert!(!crate::prefs::tabs_rail().get());
    crate::project_tabs::heard(listed().as_array().unwrap());
    let (page, _) = page();
    assert!(rail_of(&page).is_none(), "{page}");
    let mut buttons = Vec::new();
    found(&page, &|n| n["type"] == "Button" && n["props"]["size"] == "icon-sm" && n["props"]["title"] == "Fix the cart · needs you", &mut buttons);
    assert!(buttons.is_empty(), "{page}");
}

#[test]
fn on_it_has_a_button_for_each_tab_with_its_status_and_a_new_menu() {
    crate::project_tabs::heard(listed().as_array().unwrap());
    chat::with(|c| c.tabs_rail = true);
    let (page, _) = page();
    let rail = rail_of(&page).expect("the rail");
    let mut buttons = Vec::new();
    found(rail, &|n| n["type"] == "Button" && n["props"]["size"] == "icon-sm" && n["props"]["onClick"].is_string(), &mut buttons);
    assert_eq!(buttons.len(), 4, "{rail}");
    let titles: Vec<&str> = buttons.iter().map(|b| b["props"]["title"].as_str().unwrap()).collect();
    assert_eq!(titles, ["Round the discount · working · this chat", "Fix the cart · needs you", "pnpm dev · running node", "Browser"]);
    // Only this chat's own tab is marked.
    assert_eq!(buttons.iter().map(|b| b["props"]["pressed"] == true).collect::<Vec<_>>(), [true, false, false, false]);
    assert_eq!(buttons[0]["props"]["variant"], "secondary");
    // The status dots of the working and the blocked chat, and a plain dot for the terminal that runs node.
    let mut dots = Vec::new();
    found(rail, &|n| n["type"] == "Dot", &mut dots);
    let marks: Vec<String> = dots.iter().map(|d| d["props"]["state"].as_str().map_or_else(|| format!("tone:{}", d["props"]["tone"]), str::to_owned)).collect();
    assert_eq!(marks, ["working", "blocked", "tone:\"info\""]);
    // The + opens a menu with a new chat and a new terminal.
    let mut menus = Vec::new();
    found(rail, &|n| n["type"] == "Menu", &mut menus);
    let menu = menus[0].to_string();
    assert!(menu.contains("\"New chat\"") && menu.contains("\"New terminal\""), "{menu}");
}

#[test]
fn a_press_on_a_tab_shows_it_and_new_terminal_opens_one_in_the_chats_folder() {
    let calls = Rc::new(RefCell::new(Vec::<(String, Value)>::new()));
    let kept = calls.clone();
    wings_plugin::host::testing::answer(move |method, params| {
        kept.borrow_mut().push((method.to_owned(), params.clone()));
        Ok(Value::Null)
    });
    crate::project_tabs::heard(listed().as_array().unwrap());
    chat::with(|c| (c.tabs_rail, c.cwd) = (true, "/work/shop".into()));
    let (page, handlers) = page();
    let rail = rail_of(&page).unwrap();
    let mut terminal = Vec::new();
    found(rail, &|n| n["type"] == "Button" && n["props"]["title"] == "pnpm dev · running node", &mut terminal);
    assert!(handlers.call(terminal[0]["props"]["onClick"].as_str().unwrap(), &json!({})));
    let mut new = Vec::new();
    found(rail, &|n| n["type"] == "Button" && n["children"].as_array().is_some_and(|c| c.iter().any(|t| t["text"] == "New terminal")), &mut new);
    assert!(handlers.call(new[0]["props"]["onClick"].as_str().unwrap(), &json!({})));
    wings_plugin::task::block_on(async {});
    let calls = calls.borrow();
    assert!(calls.contains(&("showProjectTab".into(), json!({ "tab": "3" }))), "{calls:?}");
    assert!(calls.iter().any(|(method, params)| method == "openPane" && params["cwd"] == "/work/shop"), "{calls:?}");
}

#[test]
fn without_the_list_the_rail_has_only_the_new_menu() {
    chat::with(|c| c.tabs_rail = true);
    let (page, _) = page();
    let rail = rail_of(&page).expect("the rail");
    let mut buttons = Vec::new();
    found(rail, &|n| n["type"] == "Button" && n["props"]["onClick"].is_string() && n["props"]["size"] == "icon-sm", &mut buttons);
    assert!(buttons.is_empty(), "{rail}");
    assert!(rail.to_string().contains("\"New terminal\""));
}

#[test]
fn an_unchanged_list_changes_nothing_and_a_changed_one_is_kept() {
    let list = listed();
    crate::project_tabs::heard(list.as_array().unwrap());
    let before = chat::with(|c| c.project_tabs.clone());
    assert_eq!(before.len(), 4);
    assert_eq!(before[2].running, ["node"]);
    crate::project_tabs::heard(list.as_array().unwrap());
    assert_eq!(chat::with(|c| c.project_tabs.clone()), before);
    crate::project_tabs::heard(&list.as_array().unwrap()[..1]);
    assert_eq!(chat::with(|c| c.project_tabs.len()), 1);
}

use super::*;
use crate::session::Session;
use serde_json::json;
use std::{cell::RefCell, rc::Rc};

/// Wings answers every call as `answer` says, and the calls are kept.
fn calls(answer: impl Fn(&str) -> Value + 'static) -> Rc<RefCell<Vec<(String, Value)>>> {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let kept = calls.clone();
    host::testing::answer(move |method, params| {
        kept.borrow_mut().push((method.to_owned(), params.clone()));
        Ok(answer(method))
    });
    calls
}

/// Wings lists Claude's terminal "1", then the project's terminal tab `tab` lent to this chat for each of `tabs`.
fn listed(tabs: &[u32]) -> Vec<Lent> {
    let mut listed = vec![json!({ "paneId": "1", "title": "make all", "running": true })];
    listed.extend(tabs.iter().map(|tab| json!({ "paneId": format!("{}", 100 + tab), "title": format!("pnpm dev {tab}"), "running": true, "lent": true, "tab": tab.to_string() })));
    assert!(Lent::of(&listed[0]).is_none(), "Claude's own terminal isn't lent");
    listed.iter().filter_map(Lent::of).collect()
}

fn setup(narrow: bool) {
    chat::with(|c| {
        c.session = Session::default();
        c.pane = None;
        c.full = None;
        c.lent = Vec::new();
        c.pane_narrow = Some(narrow);
    });
}

fn page() -> (Value, wings_plugin::ui::Handlers) {
    let (tree, handlers) = chat::with(|c| wings_plugin::ui::export(vec![crate::view::chat_page(c)]));
    (tree[0].clone(), handlers)
}

fn found<'a>(node: &'a Value, matches: &dyn Fn(&Value) -> bool, out: &mut Vec<&'a Value>) {
    if matches(node) {
        out.push(node);
    }
    for child in node["children"].as_array().into_iter().flatten() {
        found(child, matches, out);
    }
}

fn all<'a>(node: &'a Value, matches: &dyn Fn(&Value) -> bool) -> Vec<&'a Value> {
    let mut out = Vec::new();
    found(node, matches, &mut out);
    out
}

/// The handler of the button `label` says.
fn press(label: &str) {
    let (tree, handlers) = page();
    let buttons = all(&tree, &|n| n["type"] == "Button" && n["props"]["label"] == label);
    let handler = buttons.first().unwrap_or_else(|| panic!("no {label:?} in {tree}"))["props"]["onClick"].as_str().unwrap().to_owned();
    assert!(handlers.call(&handler, &json!({})));
    wings_plugin::task::block_on(async {});
}

fn message_box(tree: &Value) -> u64 {
    all(tree, &|n| n["type"] == "Textarea" && n["props"]["label"] == "Message")[0]["id"].as_u64().unwrap()
}

/// The pane split: the one that docks the pane, with `insetColumn`.
fn pane_split(tree: &Value) -> &Value {
    all(tree, &|n| n["type"] == "Split" && !n["props"]["insetColumn"].is_null())[0]
}

fn slot<'a>(split: &'a Value, name: &str) -> &'a Value {
    split["children"].as_array().unwrap().iter().find(|slot| slot["props"]["name"] == name).unwrap()
}

fn lent_terminals(node: &Value) -> Vec<String> {
    all(node, &|n| n["type"] == "Terminal" && n["props"]["pane"].as_str().is_some_and(|pane| pane.starts_with("10"))).iter().map(|n| n["props"]["pane"].as_str().unwrap().to_owned()).collect()
}

fn said(node: &Value) -> String {
    all(node, &|n| n["type"] == "#text").iter().filter_map(|n| n["text"].as_str()).filter(|said| !said.is_empty()).collect::<Vec<_>>().join(" ")
}

#[test]
fn a_picked_terminal_wings_docks_shows_beside_the_chat() {
    setup(false);
    let asked = calls(|method| if method == "showProjectTab" { json!({ "docked": true }) } else { Value::Null });
    chat::with(|c| {
        heard(c, listed(&[4]));
        // Hidden since: a pick brings it back to the front.
        c.pane = None;
    });
    pick("4");
    wings_plugin::task::block_on(async {});
    assert_eq!(asked.borrow()[0], ("showProjectTab".to_owned(), json!({ "tab": "4" })));
    assert_eq!(chat::with(|c| c.pane), Some(Pane::Terminal(4)));
    let (tree, _) = page();
    let split = pane_split(&tree);
    assert_eq!(lent_terminals(slot(split, "end")), ["104"], "in the pane beside the chat");
    assert!(lent_terminals(slot(split, "start")).is_empty());
    assert!(said(&tree).contains("pnpm dev 4"), "the pane's head names it");
}

#[test]
fn a_pick_wings_does_not_dock_leaves_the_chat_as_it_was() {
    setup(false);
    calls(|_| Value::Null);
    pick("2");
    wings_plugin::task::block_on(async {});
    assert_eq!(chat::with(|c| (c.pane, c.full)), (None, None));
}

#[test]
fn full_screen_takes_the_conversations_place_under_a_breadcrumb_back_to_the_chat() {
    setup(false);
    calls(|_| Value::Null);
    chat::with(|c| heard(c, listed(&[4])));
    let (docked, _) = page();
    press("Full screen");
    assert_eq!(chat::with(|c| (c.full, c.pane)), (Some(Pane::Terminal(4)), None));
    let (tree, _) = page();
    let split = pane_split(&tree);
    assert_eq!(lent_terminals(slot(split, "start")), ["104"], "in the conversation's place");
    assert!(all(&tree, &|n| n["type"] == "Textarea").len() == 1 && !said(slot(split, "start")).contains("What should Claude do"), "no conversation: {tree}");
    let bar = all(&tree, &|n| n["type"] == "Bar" && n["props"]["variant"] == "slim")[0];
    assert!(said(bar).starts_with("Chat pnpm dev 4"), "the breadcrumb: {}", said(bar));
    assert!(!all(bar, &|n| n["props"]["label"] == "Back to Chat").is_empty());
    assert_eq!(message_box(&docked), message_box(&tree), "the message box keeps its id");
    press("Back to Chat");
    assert_eq!(chat::with(|c| (c.full, c.pane)), (None, Some(Pane::Terminal(4))), "back in the dock");
    let (back, _) = page();
    assert_eq!(lent_terminals(slot(pane_split(&back), "end")), ["104"]);
    assert_eq!(message_box(&docked), message_box(&back));
    // Full screen again, and put back beside the chat with its own button.
    press("Full screen");
    press("Beside the chat");
    assert_eq!(chat::with(|c| (c.full, c.pane)), (None, Some(Pane::Terminal(4))));
}

#[test]
fn in_a_page_too_narrow_for_the_dock_a_lent_terminal_opens_full_screen() {
    setup(true);
    calls(|_| Value::Null);
    chat::with(|c| heard(c, listed(&[4])));
    assert_eq!(chat::with(|c| (c.full, c.pane)), (Some(Pane::Terminal(4)), None));
    let (tree, _) = page();
    assert_eq!(lent_terminals(slot(pane_split(&tree), "start")), ["104"]);
    assert!(all(&tree, &|n| n["props"]["label"] == "Beside the chat").is_empty(), "no room beside the chat, so no button to put it there");
    // A terminal in the dock before the page said it was narrow shows full screen too, not as a pane in the chat's place.
    chat::with(|c| (c.full, c.pane) = (None, Some(Pane::Terminal(4))));
    assert_eq!(chat::with(|c| full_screen(c)), Some(Pane::Terminal(4)));
    let (tree, _) = page();
    assert!(!all(&tree, &|n| n["props"]["label"] == "Back to Chat").is_empty());
    press("Back to Chat");
    assert_eq!(chat::with(|c| (c.full, c.pane)), (None, None), "the chat, with the dock hidden");
}

#[test]
fn close_ends_the_terminal_and_the_dock_shows_what_else_it_holds() {
    setup(false);
    let asked = calls(|_| Value::Null);
    chat::with(|c| heard(c, listed(&[4, 6])));
    assert_eq!(chat::with(|c| c.pane), Some(Pane::Terminal(6)), "the newest comes to the front");
    let (tree, _) = page();
    let tabs: Vec<_> = all(&tree, &|n| n["type"] == "Button" && n["props"].get("pressed").is_some() && n["props"]["title"].as_str().is_some_and(|title| title.starts_with("pnpm dev"))).iter().map(|n| (said(n), n["props"]["pressed"] == true)).collect();
    assert_eq!(tabs, [("pnpm dev 4".to_owned(), false), ("pnpm dev 6".to_owned(), true)], "a tab for each, the front one lit");
    assert!(all(&tree, &|n| n["props"]["label"] == "Give back").is_empty(), "no giving back");
    assert_eq!(all(&tree, &|n| n["props"]["label"] == "Close").len(), 1, "one close button: {tree}");
    press("Close");
    assert!(asked.borrow().contains(&("closeProjectTab".to_owned(), json!({ "tab": "6" }))), "{:?}", asked.borrow());
    assert_eq!(chat::with(|c| c.pane), Some(Pane::Terminal(4)));
    // Wings lists it no more.
    chat::with(|c| heard(c, listed(&[4])));
    assert_eq!(chat::with(|c| c.pane), Some(Pane::Terminal(4)));
    // Closed from full screen.
    press("Full screen");
    let (tree, _) = page();
    assert!(all(&tree, &|n| n["props"]["label"] == "Give back").is_empty());
    press("Close");
    assert!(asked.borrow().contains(&("closeProjectTab".to_owned(), json!({ "tab": "4" }))));
    assert_eq!(chat::with(|c| c.full), None);
}

/// Wings lends the chat the terminal Claude opened, as tab `tab`.
fn claudes(tab: u32, running: bool) -> Lent {
    Lent::of(&json!({ "paneId": format!("{}", 200 + tab), "title": "make all", "running": running, "lent": true, "tab": tab.to_string(), "agent": true })).unwrap()
}

#[test]
fn a_terminal_claude_opens_shows_in_the_dock_as_claudes_with_full_screen_and_close() {
    setup(false);
    calls(|_| Value::Null);
    chat::with(|c| heard(c, vec![claudes(8, true)]));
    assert_eq!(chat::with(|c| (c.pane, c.full)), (Some(Pane::Terminal(8)), None), "the pane opens on it beside the chat");
    let (tree, _) = page();
    let split = pane_split(&tree);
    let drawn: Vec<_> = all(slot(split, "end"), &|n| n["type"] == "Terminal").iter().map(|n| n["props"]["pane"].as_str().unwrap().to_owned()).collect();
    assert_eq!(drawn, ["208"]);
    let head = slot(split, "end");
    assert!(said(head).contains("make all") && said(head).contains("Running · Claude's terminal"), "{}", said(head));
    let labels: Vec<_> = all(head, &|n| n["type"] == "Button").iter().filter_map(|n| n["props"]["label"].as_str()).map(str::to_owned).collect();
    assert!(labels.contains(&"Full screen".to_owned()) && labels.contains(&"Close".to_owned()) && !labels.contains(&"Give back".to_owned()), "{labels:?}");
    // Your own terminal says so.
    chat::with(|c| heard(c, listed(&[4])));
    let (tree, _) = page();
    assert!(said(&tree).contains("Running · your terminal"));
}

#[test]
fn in_a_narrow_page_a_terminal_claude_opens_waits_behind_the_headers_button() {
    setup(true);
    calls(|_| Value::Null);
    chat::with(|c| heard(c, vec![claudes(8, true)]));
    assert_eq!(chat::with(|c| (c.pane, c.full)), (None, None), "the conversation stays");
    let (tree, _) = page();
    let button = all(&tree, &|n| n["props"]["label"] == "Terminals");
    assert_eq!(button.len(), 1, "the header's button: {tree}");
    assert!(!all(button[0], &|n| n["type"] == "Dot").is_empty(), "with a dot while it runs");
    press("Terminals");
    assert_eq!(chat::with(|c| c.full), Some(Pane::Terminal(8)), "the button shows it, full screen where there's no room beside the chat");
}

#[test]
fn a_terminal_claude_opened_before_the_page_measured_comes_in_once_it_has_room() {
    setup(false);
    calls(|_| Value::Null);
    chat::with(|c| c.pane_narrow = None);
    chat::with(|c| heard(c, vec![claudes(8, false)]));
    assert_eq!(chat::with(|c| c.pane), None, "not yet: the page may be narrow");
    crate::pane::set_narrow(false);
    assert_eq!(chat::with(|c| (c.pane, c.full)), (Some(Pane::Terminal(8)), None));
    // A narrow page keeps it behind the header's button.
    setup(false);
    chat::with(|c| c.pane_narrow = None);
    chat::with(|c| heard(c, vec![claudes(8, false)]));
    crate::pane::set_narrow(true);
    assert_eq!(chat::with(|c| (c.pane, c.full)), (None, None));
}

#[test]
fn a_terminal_claude_opens_leaves_a_pane_you_opened_alone() {
    setup(false);
    calls(|_| Value::Null);
    chat::with(|c| c.pane = Some(Pane::Tasks));
    chat::with(|c| heard(c, vec![claudes(8, false)]));
    assert_eq!(chat::with(|c| c.pane), Some(Pane::Tasks));
}

#[test]
fn the_headers_terminals_button_hides_and_shows_the_dock() {
    setup(false);
    calls(|_| Value::Null);
    let (none, _) = page();
    assert!(all(&none, &|n| n["props"]["label"] == "Terminals").is_empty(), "nothing lent, no button");
    chat::with(|c| heard(c, listed(&[4, 6])));
    chat::with(|c| c.pane = Some(Pane::Terminal(4)));
    chat::with(|c| c.dock_front = Some(4));
    let (opened, _) = page();
    press("Terminals");
    assert_eq!(chat::with(|c| c.pane), None);
    let (hidden, _) = page();
    press("Terminals");
    assert_eq!(chat::with(|c| c.pane), Some(Pane::Terminal(4)), "on the one it showed last");
    assert_eq!(message_box(&opened), message_box(&hidden), "the message box keeps its id");
}

/// Wings's list of the tabs opened for this chat: an issue the sidebar opened, asked for `asked` times.
fn issue_tab(asked: u32) -> Vec<Value> {
    vec![json!({ "tab": "31", "plugin": "tasks", "view": "issue", "viewTitle": "Issue", "title": "WIN-214 Fix the cart", "icon": "todo", "own": false, "asked": asked })]
}

#[test]
fn a_tab_opened_from_the_sidebar_shows_in_the_dock_with_its_own_title_full_screen_and_close() {
    setup(false);
    let asked = calls(|_| Value::Null);
    chat::with(|c| c.opened.clear());
    crate::browsing::heard(&issue_tab(1));
    assert_eq!(chat::with(|c| (c.pane, c.full)), (Some(Pane::Tab(31)), None), "it opens beside the chat");
    let (tree, _) = page();
    let head = slot(pane_split(&tree), "end");
    assert!(said(head).contains("WIN-214 Fix the cart") && said(head).contains("Issue") && !said(head).contains("Browser"), "{}", said(head));
    assert_eq!(all(head, &|n| n["type"] == "OpenedTab" && n["props"]["tab"] == "31").len(), 1, "its page is drawn in the pane: {head}");
    let labels: Vec<_> = all(head, &|n| n["type"] == "Button").iter().filter_map(|n| n["props"]["label"].as_str()).map(str::to_owned).collect();
    assert!(labels.contains(&"Full screen".to_owned()) && labels.contains(&"Close".to_owned()), "{labels:?}");
    press("Full screen");
    let (tree, _) = page();
    let bar = all(&tree, &|n| n["type"] == "Bar" && n["props"]["variant"] == "slim")[0];
    assert!(said(bar).starts_with("Chat WIN-214 Fix the cart"), "the breadcrumb: {}", said(bar));
    press("Close");
    assert!(asked.borrow().contains(&("closeProjectTab".to_owned(), json!({ "tab": "31" }))), "{:?}", asked.borrow());
}

/// A new chat, a fork or a chat under another account opens right after this one, and Wings lists it as opened by it: it showed
/// as a tab beside the Browser, whose Close would have ended that chat.
#[test]
fn a_chat_opened_from_this_one_is_not_in_the_dock() {
    setup(false);
    calls(|_| Value::Null);
    chat::with(|c| c.opened.clear());
    let other = json!({ "tab": "32", "plugin": "chat", "view": "chat", "viewTitle": "Chat", "title": "Fix the cart", "icon": "message", "own": false, "asked": 0 });
    let browser = json!({ "tab": "33", "plugin": "browser", "view": "browser", "viewTitle": "Browser", "title": "Docs", "icon": "globe", "own": false, "asked": 1 });
    crate::browsing::heard(&[other.clone()]);
    assert_eq!(chat::with(|c| (c.pane, items(c))), (None, vec![]));
    crate::browsing::heard(&[other, browser]);
    assert_eq!(chat::with(|c| (c.pane, items(c))), (Some(Pane::Tab(33)), vec![Pane::Tab(33)]));
    let (tree, _) = page();
    assert!(!said(&tree).contains("Fix the cart"), "{}", said(&tree));
}

#[test]
fn a_tab_asked_for_again_comes_to_the_front_of_the_dock() {
    setup(false);
    calls(|_| Value::Null);
    chat::with(|c| c.opened.clear());
    chat::with(|c| heard(c, listed(&[4])));
    crate::browsing::heard(&issue_tab(1));
    assert_eq!(chat::with(|c| c.pane), Some(Pane::Tab(31)));
    press("pnpm dev 4");
    assert_eq!(chat::with(|c| c.pane), Some(Pane::Terminal(4)));
    // Wings lists it again for any other change: nothing moves. Asked again, it comes forward.
    crate::browsing::heard(&issue_tab(1));
    assert_eq!(chat::with(|c| c.pane), Some(Pane::Terminal(4)));
    crate::browsing::heard(&issue_tab(2));
    assert_eq!(chat::with(|c| c.pane), Some(Pane::Tab(31)));
    // In a page with no room beside the chat it is full screen.
    chat::with(|c| (c.pane, c.pane_narrow) = (None, Some(true)));
    crate::browsing::heard(&issue_tab(3));
    assert_eq!(chat::with(|c| (c.pane, c.full)), (None, Some(Pane::Tab(31))));
}

/// A command as long as a pipeline with its output kept: the lent terminal's title in the pane's head.
fn long_command() -> String {
    format!("pnpm exec nx affected -t lint test build --base=main {} | tee build.log | tail -40", "--exclude=shared-package ".repeat(9))
}

#[test]
fn a_long_terminal_title_is_one_line_in_the_pane_head_with_the_whole_title_on_hover() {
    setup(false);
    let title = long_command();
    assert!(title.chars().count() >= 300, "a title that long: {}", title.chars().count());
    chat::with(|c| {
        heard(c, vec![Lent::of(&json!({ "paneId": "104", "title": title, "running": true, "lent": true, "tab": "4" })).unwrap()]);
        c.pane = Some(Pane::Terminal(4));
    });
    let (tree, _) = page();
    let titles = all(&tree, &|n| n["type"] == "Text" && said(n) == title);
    assert_eq!(titles.len(), 1, "one title in the head: {tree}");
    assert_eq!(titles[0]["props"]["truncate"], json!(true), "cut with an ellipsis, not wrapped");
    assert_eq!(titles[0]["props"]["title"], json!(title), "the whole title on hover");
    assert!(said(&tree).contains("Running · your terminal"), "the subtitle stays");
}

#[test]
fn the_terminals_button_hides_a_docked_terminal_and_brings_it_back_while_it_stays_lent() {
    setup(false);
    calls(|_| Value::Null);
    chat::with(|c| heard(c, listed(&[4])));
    chat::with(|c| c.pane = Some(Pane::Terminal(4)));
    press("Terminals");
    assert_eq!(chat::with(|c| (c.pane, c.lent.len())), (None, 1), "the dock hides and the terminal stays lent");
    press("Terminals");
    assert_eq!(chat::with(|c| c.pane), Some(Pane::Terminal(4)), "the header's button brings it back");
}

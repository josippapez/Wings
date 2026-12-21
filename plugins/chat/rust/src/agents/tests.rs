//! The agent picker: which agent a new chat starts with, what switching it does until the first message, and what a signed-out
//! or missing agent does instead of switching.

use super::*;
use crate::chat::with;
use std::{cell::RefCell, rc::Rc};
use wings_plugin::host;

type Calls = Rc<RefCell<Vec<(String, Value)>>>;

const ANTIGRAVITY_SESSION: &str = "70f9b67f-849a-4e09-aacb-447e9473a545";

/// Wings with `installed` agents listed (by provider), Antigravity answering its `start` and its `models`, and Claude Code's plugin
/// as the chat's tests have it. `exec_code` is what Antigravity's `sign_in` call ends with: 0 is signed in. Every call is kept.
fn wings(installed: &[&str], exec_code: i64) -> Calls {
    let calls = Calls::default();
    let (kept, installed) = (calls.clone(), installed.iter().map(|provider| provider.to_string()).collect::<Vec<_>>());
    host::testing::answer(move |method, params| {
        kept.borrow_mut().push((method.to_owned(), params.clone()));
        if method == "providers" {
            let listed: Vec<Value> = installed.iter().map(|provider| json!({ "provider": provider, "plugin": provider.split('/').next(), "id": provider.split('/').nth(1), "name": crate::agent_list::KNOWN.iter().find(|known| known.provider == provider).map_or("", |known| known.name), "icon": if provider == link::PROVIDER { "terminal" } else { "sparkles" } })).collect();
            return Ok(Value::Array(listed));
        }
        if params["provider"].as_str().is_some_and(|provider| provider != link::PROVIDER && crate::agent_list::KNOWN.iter().any(|known| known.provider == provider)) {
            return match params["method"].as_str() {
                Some("sign_in") if exec_code == 0 => Ok(json!({ "done": true })),
                Some("sign_in") => Err("Antigravity didn't finish signing in".into()),
                Some("start") => Ok(json!({ "session": ANTIGRAVITY_SESSION })),
                Some("models") => Ok(json!([
                    { "id": "gemini-3-pro", "label": "Gemini 3 Pro", "efforts": ["low", "high"], "default_effort": "high", "default": true },
                    { "id": "gemini-3-flash", "label": "Gemini 3 Flash", "efforts": [], "default": false }
                ])),
                _ => Ok(Value::Null),
            };
        }
        if let Some(answer) = link::testing::answer(method, params) {
            return Ok(answer);
        }
        Ok(match method {
            _ => Value::Null,
        })
    });
    calls
}

fn both() -> Calls {
    wings(&[link::PROVIDER, link::ANTIGRAVITY], 0)
}

fn settle() {
    wings_plugin::task::block_on(async {});
}

fn open() {
    link::listen();
    settle();
    wings_plugin::task::block_on(chat::open_with(json!({ "cwd": "/work/shop" }), Value::Null));
    settle();
}

fn starts(calls: &Calls, provider: &str) -> usize {
    calls.borrow().iter().filter(|(method, params)| method == "callProvider" && params["method"] == "start" && params["provider"] == provider).count()
}

fn sign_ins(calls: &Calls) -> usize {
    calls.borrow().iter().filter(|(method, params)| method == "callProvider" && params["method"] == "sign_in" && params["provider"] == link::ANTIGRAVITY).count()
}

fn page() -> String {
    with(|c| wings_plugin::ui::tree_json(crate::view::chat_page(c)).to_string())
}

#[test]
fn a_new_chat_starts_with_the_agent_the_last_chat_sent_a_message_to_while_it_is_installed() {
    let installed = |provider: &str| provider == link::ANTIGRAVITY || provider == link::PROVIDER;
    assert_eq!(choose(link::ANTIGRAVITY, installed), Some(link::ANTIGRAVITY.to_owned()));
    assert_eq!(choose(link::PROVIDER, installed), None);
    assert_eq!(choose("", installed), None);
    assert_eq!(choose(link::ANTIGRAVITY, |provider| provider == link::PROVIDER), None, "an agent that isn't there is not the default");
    assert_eq!(choose("someone/else", |_| true), None);
}

#[test]
fn a_chat_opened_with_nothing_named_runs_the_last_agent_and_one_that_names_an_agent_keeps_it() {
    let calls = both();
    keep_last(link::ANTIGRAVITY.to_owned());
    open();
    assert_eq!(with(|c| c.provider.clone()).as_deref(), Some(link::ANTIGRAVITY));
    assert_eq!((starts(&calls, link::ANTIGRAVITY), starts(&calls, link::PROVIDER)), (1, 0));
    assert!(page().contains("What should Antigravity do?"));
    // A chat another plugin opens with a prompt or an account stays Claude Code's, and a restored tab the agent it saved.
    wings_plugin::task::block_on(chat::open_with(json!({ "cwd": "/work/shop", "prompt": "Go" }), Value::Null));
    assert_eq!(with(|c| c.provider.clone()), None);
    wings_plugin::task::block_on(chat::open_with(json!({ "cwd": "/work/shop" }), json!({ "sessionId": "s1", "agentProvider": link::PROVIDER })));
    assert_eq!(with(|c| c.provider.clone()), None);
}

#[test]
fn the_picked_agent_is_kept_when_the_first_message_is_sent_not_when_the_picker_changes() {
    let _calls = both();
    open();
    assert_eq!(last(), "");
    pick(link::ANTIGRAVITY);
    settle();
    assert_eq!(last(), "", "a pick nobody wrote to isn't kept");
    with(|c| c.draft = "Fix the test".into());
    chat::send();
    settle();
    assert_eq!(last(), link::ANTIGRAVITY);
}

#[test]
fn switching_the_agent_restarts_the_chat_with_it_and_its_models_title_and_mark() {
    let calls = both();
    open();
    assert_eq!((with(|c| c.provider.clone()), starts(&calls, link::PROVIDER)), (None, 1));
    assert!(page().contains("What should Claude do?"));
    with(|c| c.draft = "Why does it fail?".into());
    pick(link::ANTIGRAVITY);
    settle();
    assert_eq!((with(|c| c.provider.clone()).as_deref(), starts(&calls, link::ANTIGRAVITY)), (Some(link::ANTIGRAVITY), 1));
    assert_eq!(with(|c| c.draft.clone()), "Why does it fail?", "the draft stays");
    let shown = page();
    assert!(shown.contains("What should Antigravity do?"), "{shown}");
    // The model menu lists that agent's models, with its default shown.
    let names = with(|c| c.session.models.iter().map(|model| model.name.clone()).collect::<Vec<_>>());
    assert_eq!(names, ["Gemini 3 Pro", "Gemini 3 Flash"]);
    assert!(shown.contains("Gemini 3 Pro · High"), "the button says the default model and effort: {shown}");
    // Picking the same one again changes nothing.
    pick(link::ANTIGRAVITY);
    settle();
    assert_eq!(starts(&calls, link::ANTIGRAVITY), 1);
}

/// The mark the sidebar's Agents was last told for this chat.
fn reported_mark(calls: &Calls) -> Option<Value> {
    calls.borrow().iter().rev().find(|(method, params)| method == "setAgent" && !params["agent"].is_null()).map(|(_, params)| params["agent"]["mark"].clone())
}

#[test]
fn switching_the_agent_before_the_first_message_changes_its_mark_in_the_agents_list() {
    let calls = both();
    open();
    chat::report_agent();
    // Claude Code's chat names no mark: Wings draws Claude's.
    assert_eq!(reported_mark(&calls), Some(Value::Null));
    pick(link::ANTIGRAVITY);
    settle();
    assert_eq!(reported_mark(&calls), Some(json!("antigravity")), "the sidebar wears the agent picked, not the one the chat opened with");
    pick(link::PROVIDER);
    settle();
    assert_eq!(reported_mark(&calls), Some(Value::Null));
}

#[test]
fn the_placeholder_names_the_agent_once_there_is_a_conversation() {
    let _calls = both();
    open();
    pick(link::ANTIGRAVITY);
    settle();
    assert!(page().contains("Ask anything. @ files, / commands"));
    deliver_user_message();
    assert!(page().contains("Reply to Antigravity…"));
}

fn deliver_user_message() {
    let frame = |seq: u64, kind: &str, more: Value| {
        let mut frame = json!({ "session": ANTIGRAVITY_SESSION, "seq": seq, "type": kind });
        frame.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        json!({ "provider": link::ANTIGRAVITY, "frame": frame })
    };
    let batch = vec![
        frame(1, "session.started", json!({ "folder": "/work/shop", "model": "gemini-3-pro", "mode": "default" })),
        frame(2, "item.updated", json!({ "item": { "id": "u1", "kind": "user_message", "status": "done", "at": 1_000, "text": "Fix the test", "files": [], "delivery": "queue", "from_elsewhere": false } })),
    ];
    host::testing::deliver("sessionFrames", 0, &Value::Array(batch));
    settle();
}

#[test]
fn the_picker_and_the_empty_screens_choice_go_after_the_first_message() {
    let _calls = both();
    open();
    let has = |shown: &str| (shown.contains("Run this chat with"), shown.contains("\"chip\":true"));
    assert_eq!(has(&page()), (true, true), "a new chat has both, over the same choice");
    pick(link::ANTIGRAVITY);
    settle();
    assert_eq!(has(&page()), (true, true));
    deliver_user_message();
    assert_eq!(has(&page()), (false, false));
    // And a pick then does nothing, so the agent stays the one the chat began with.
    pick(link::PROVIDER);
    settle();
    assert_eq!(with(|c| c.provider.clone()).as_deref(), Some(link::ANTIGRAVITY));
}

#[test]
fn an_agent_nobody_is_signed_in_to_signs_in_first_and_the_chat_switches_once_it_is() {
    let calls = both();
    open();
    note_failed(link::ANTIGRAVITY, "Antigravity isn't signed in. Run agy in a terminal once to sign in, then try again.");
    assert_eq!(with(|c| standing(c, link::ANTIGRAVITY)), Standing::SignedOut);
    assert!(page().contains("Not signed in. Click to sign in"));
    pick(link::ANTIGRAVITY);
    settle();
    assert_eq!(sign_ins(&calls), 1, "the provider signs in, the chat runs nothing itself");
    assert!(!calls.borrow().iter().any(|(method, params)| method == "exec" && params["program"] == "agy"));
    assert_eq!(with(|c| standing(c, link::ANTIGRAVITY)), Standing::Ready);
    assert_eq!(with(|c| c.provider.clone()).as_deref(), Some(link::ANTIGRAVITY), "switched after the sign-in");
}

#[test]
fn a_sign_in_that_fails_leaves_the_chat_on_its_agent_and_says_why() {
    let calls = wings(&[link::PROVIDER, link::ANTIGRAVITY], 1);
    open();
    note_failed(link::ANTIGRAVITY, "Antigravity isn't signed in.");
    pick(link::ANTIGRAVITY);
    settle();
    assert_eq!(sign_ins(&calls), 1);
    assert_eq!(with(|c| c.provider.clone()), None);
    assert_eq!(with(|c| standing(c, link::ANTIGRAVITY)), Standing::SignedOut);
    assert!(with(|c| agents_note_shown(c)), "the empty screen says why, and still offers the choice");
}

fn agents_note_shown(c: &Chat) -> bool {
    let shown = wings_plugin::ui::tree_json(crate::view::chat_page(c)).to_string();
    shown.contains("Antigravity didn't finish signing in") && shown.contains("Run this chat with")
}

#[test]
fn an_agent_that_is_not_installed_shows_an_add_plugin_row_that_opens_settings_at_its_plugin() {
    let calls = wings(&[link::PROVIDER], 0);
    open();
    assert_eq!(with(|c| standing(c, link::ANTIGRAVITY)), Standing::Missing);
    let shown = page();
    assert!(shown.contains("Add Antigravity plugin") && shown.contains("Not installed. Opens Plugins"), "{shown}");
    pick(link::ANTIGRAVITY);
    settle();
    assert!(calls.borrow().iter().any(|(method, params)| method == "openPlugin" && params["plugin"] == "antigravity"));
    assert_eq!(with(|c| c.provider.clone()), None, "nothing switched");
    for name in ["OpenCode", "Cursor", "Grok"] {
        assert!(shown.contains(&format!("Add {name} plugin")), "{name}: {shown}");
    }
}

/// Four "Add … plugin" chips stood beside the one agent you have: the ones that aren't on are in one menu.
#[test]
fn the_empty_screen_has_a_chip_for_each_agent_you_have_and_one_menu_for_the_rest() {
    let calls = both();
    open();
    let choice = with(|c| wings_plugin::ui::tree_json(choice(c).unwrap()));
    let row = choice["children"][0]["children"].as_array().unwrap().clone();
    let keys: Vec<&str> = row.iter().map(|node| node["props"]["key"].as_str().or(node["key"].as_str()).unwrap_or_default()).collect();
    assert_eq!(row.iter().filter(|node| node["type"] == "Button").count(), 2, "{keys:?}");
    let menu = row.last().unwrap().to_string();
    assert!(row.last().unwrap()["type"] == "Menu" && menu.contains("Add an agent"), "{menu}");
    for name in ["OpenCode", "Cursor", "Grok"] {
        assert!(menu.contains(&format!("\"{name}\"")), "{name}: {menu}");
    }
    assert!(!menu.contains("Antigravity"), "one you have is no row of it: {menu}");
    drop(calls);
}

#[test]
fn each_acp_agent_can_be_picked_and_wears_its_own_mark() {
    for (provider, name, mark) in [(crate::agent_list::OPENCODE, "OpenCode", "opencode"), (crate::agent_list::CURSOR, "Cursor", "cursor"), (crate::agent_list::GROK, "Grok", "grok")] {
        let calls = wings(&[link::PROVIDER, provider], 0);
        open();
        assert_eq!(with(|c| standing(c, provider)), Standing::Ready, "{name}");
        pick(provider);
        settle();
        assert_eq!((with(|c| c.provider.clone()).as_deref(), starts(&calls, provider)), (Some(provider), 1), "{name}");
        assert!(page().contains(&format!("What should {name} do?")), "{name}");
        assert_eq!(icon_name(provider), Some(mark));
    }
}

#[test]
fn a_new_chat_with_an_agent_opens_that_chat_here_or_beside_one_that_is_in_use() {
    let calls = both();
    open();
    with(|c| c.state = chat::State::Running);
    chat::new_chat_with(Some(link::ANTIGRAVITY));
    settle();
    assert_eq!(with(|c| c.provider.clone()).as_deref(), Some(link::ANTIGRAVITY), "an idle chat is replaced");
    assert_eq!(starts(&calls, link::ANTIGRAVITY), 1);
    // While one works, the new chat opens in a tab beside it and names the agent.
    with(|c| (c.state, c.session.working) = (chat::State::Running, true));
    chat::new_chat_with(Some(link::PROVIDER));
    settle();
    let opened: Vec<Value> = calls.borrow().iter().filter(|(method, _)| method == "openView").map(|(_, params)| params["args"].clone()).collect();
    assert_eq!(opened.len(), 1);
    assert_eq!(opened[0]["provider"], link::PROVIDER);
    // With none named it is the agent the last chat started with.
    keep_last(link::ANTIGRAVITY.to_owned());
    chat::new_chat();
    settle();
    let opened: Vec<Value> = calls.borrow().iter().filter(|(method, _)| method == "openView").map(|(_, params)| params["args"].clone()).collect();
    assert_eq!(opened[1]["provider"], link::ANTIGRAVITY);
}

#[test]
fn the_more_menu_has_no_antigravity_item_and_the_title_menu_lists_each_agent_beside_new_chat() {
    let _calls = both();
    open();
    let shown = page();
    // Once, in the title's menu: the More menu's row is gone.
    assert_eq!(shown.matches("New Antigravity chat").count(), 1);
    assert_eq!(shown.matches("New Claude Code chat").count(), 1);
}

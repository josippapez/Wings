use super::{State, first_prompt, new_chat, resume, typed, with};
use crate::{commands, session::SlashCommand};
use crate::fork::Launch;
use serde_json::{Value, json};
use std::{cell::RefCell, rc::Rc};
use wings_plugin::host;

/// Wings, as far as the chat asks it, keeping every `openView` it is asked for.
fn opened() -> Rc<RefCell<Vec<Value>>> {
    let opened = Rc::new(RefCell::new(Vec::new()));
    let kept = opened.clone();
    host::testing::answer(move |method, params| {
        if method == "openView" {
            kept.borrow_mut().push(params.clone());
        }
        Ok(Value::Null)
    });
    opened
}

fn running(working: bool) -> u32 {
    with(|c| {
        c.cwd = "/work/shop".into();
        c.program = "claude".into();
        c.picked = Some(Some("work".into()));
        c.state = State::Running;
        c.session.working = working;
        c.run
    })
}

/// Claude Code writes the name it makes up for a session (`ai-title`) to the transcript and doesn't print it: once a turn
/// ends the chat reads it there, and its Agents row and tab drop the first message they were named after.
#[test]
fn a_live_chat_takes_the_name_claude_code_wrote_in_its_transcript() {
    let told = Rc::new(RefCell::new(Vec::new()));
    let kept = told.clone();
    host::testing::answer(move |method, params| match method {
        "transcript" => Ok(json!([{ "type": "ai-title", "aiTitle": "Rust code optimization", "sessionId": "s1" }])),
        "setAgent" => {
            kept.borrow_mut().push(params["agent"]["name"].clone());
            Ok(Value::Null)
        }
        _ => Ok(Value::Null),
    });
    let run = running(false);
    with(|c| {
        c.session = Default::default();
        c.session.id = Some("s1".into());
        c.session.items.push(crate::session::Item::User("(Message from the agent in Wings tab tab-30, sent through Wings.) Handoff".into()));
    });
    assert!(with(|c| super::name(c)).is_some_and(|name| name.starts_with("(Message from the agent")), "named after the first message");
    super::read_title(run);
    wings_plugin::task::block_on(async {});
    assert_eq!(with(|c| super::name(c)).as_deref(), Some("Rust code optimization"));
    assert_eq!(told.borrow().last(), Some(&json!("Rust code optimization")));
    with(|c| c.session = Default::default());
}

/// A sidebar running the chat's code is no tab: Wings refuses its save, and that is no failure to show.
#[test]
fn a_page_that_is_no_tab_shows_no_failed_save() {
    host::testing::answer(|method, _| if method == "setTabState" { Err(super::NOT_A_TAB.into()) } else { Ok(Value::Null) });
    with(|c| c.save_error = Some("old".into()));
    super::save_tab();
    wings_plugin::task::block_on(async {});
    assert_eq!(with(|c| c.save_error.clone()), None);
}

#[test]
fn a_comment_that_does_not_fit_is_said_so_and_a_refused_tab_save_is_kept_to_show() {
    host::testing::answer(|method, _| if method == "setTabState" { Err("Tab state is limited to 64 KB".into()) } else { Ok(Value::Null) });
    with(|c| c.review.clear());
    let event = |id: &str, body: &str| json!({ "chat": crate::review::key(), "path": "src/a.rs", "line": 4, "quote": "q", "body": body, "id": id });
    let long = "x".repeat(12_000);
    for n in 0..4 {
        super::review_comment(&event(&format!("1:{n}"), &long));
    }
    wings_plugin::task::block_on(async {});
    assert_eq!(with(|c| c.review.len()), 3, "the fourth was refused");
    assert_eq!(with(|c| c.review_note.clone()).as_deref(), Some(crate::review::FULL));
    assert_eq!(with(|c| c.save_error.clone()).as_deref(), Some("Tab state is limited to 64 KB"));
    super::clear_review();
    assert!(with(|c| c.review_note.is_none()));
    with(|c| c.save_error = None);
}

#[test]
fn opening_a_built_in_shows_its_view_and_asks_only_to_read_without_a_message() {
    use crate::{builtin::Local, plugins::Show, usage::Panel};
    let line = with(|c| {
        c.session.items.clear();
        let line = super::open_builtin(c, Local::Panel(Panel::Usage));
        assert_eq!(c.panel, Some(Panel::Usage));
        assert!(c.session.items.is_empty() && !c.session.working);
        line
    });
    let sent: Value = serde_json::from_str(&line).unwrap();
    assert_eq!((line.lines().count(), sent["type"].as_str(), sent["request"]["subtype"].as_str()), (1, Some("control_request"), Some("get_usage")));
    with(|c| {
        super::open_builtin(c, Local::Dialog(Show::Mcp));
        assert!(c.plugins.is_some());
    });
}

#[test]
fn opening_the_usage_dialog_finds_a_promotion_that_started_since_the_chat_did() {
    with(|c| c.accounts = vec![host::AccountChoice { name: None, email: None, signed_in: true, current: true, promotion: None }]);
    host::testing::answer(|method, _| match method {
        "claudeAccountChoices" => Ok(json!([{ "name": null, "signedIn": true, "promotion": { "label": "2x", "from": "2026-12-21T19:00:00Z", "to": "2027-01-04T00:00:00Z" } }])),
        _ => Ok(Value::Null),
    });
    with(|c| super::show_panel(c, crate::usage::Panel::Usage));
    host::testing::settle();
    with(|c| {
        assert!(c.accounts[0].current, "still the account the chat runs under");
        assert_eq!(c.accounts[0].promotion.as_ref().map(|promotion| promotion.label.as_str()), Some("2x"));
        c.panel = None;
    });
}

#[test]
fn picking_a_built_in_from_the_slash_list_opens_it_and_any_other_command_is_filled_in_for_its_arguments() {
    let _opened = opened();
    running(false);
    with(|c| (c.input, c.plugins, c.draft) = (Some(crate::link::testing::input()), None, "/m".into()));
    super::insert_command("mcp");
    with(|c| assert!(c.plugins.is_some() && c.draft.is_empty(), "{:?}", c.draft));
    with(|c| c.plugins = None);
    super::insert_command("review");
    with(|c| assert!(c.plugins.is_none() && c.draft == "/review "));
}

fn command(name: &str) -> SlashCommand {
    SlashCommand { name: name.into(), ..SlashCommand::default() }
}

fn mid_names() -> Vec<String> {
    with(|c| super::mid_matches(c).map(|(_, found)| found.into_iter().map(|command| command.name).collect()).unwrap_or_default())
}

fn with_commands(draft: &str) {
    with(|c| {
        c.session.commands = vec![command("compact"), command("commit"), command("myplugin:deploy-app")];
        c.session.suggestion = None;
    });
    typed(draft);
}

#[test]
fn a_slash_after_a_space_lists_the_commands_by_prefix_or_bare_name_and_a_path_closes_the_list() {
    with_commands("run the tests, then /com");
    assert_eq!(mid_names(), ["compact", "commit"]);
    typed("run /deploy");
    assert_eq!(mid_names(), ["myplugin:deploy-app"]);
    typed("see /tmp/notes.md");
    assert!(mid_names().is_empty());
    // A leading `/` keeps its own list, and a bare mid `/` lists nothing until Tab.
    typed("/com");
    assert!(mid_names().is_empty() && !with(|c| super::command_matches(c).is_empty()));
    typed("run /");
    assert!(mid_names().is_empty());
    assert!(with(|c| super::takes_tab(c)));
}

#[test]
fn tab_inserts_the_top_match_with_its_full_name_and_enter_sends_the_message_as_typed() {
    running(false);
    with_commands("then /deploy");
    super::tab();
    assert_eq!(with(|c| c.draft.clone()), "then /myplugin:deploy-app ");
}

#[test]
fn tab_on_a_bare_slash_lists_every_command_and_inserting_only_writes_the_text() {
    with_commands("then /");
    super::tab();
    assert_eq!(with(|c| c.draft.clone()), "then /");
    assert_eq!(mid_names().len(), commands::runnable(&with(|c| c.session.commands.clone())).count().min(40));
    super::insert_mid_command("commit");
    assert_eq!(with(|c| c.draft.clone()), "then /commit ");
    assert!(with(|c| c.plugins.is_none() && c.panel.is_none()));
}

#[test]
fn a_key_in_a_mid_message_slash_word_redraws_the_page_and_other_words_do_not() {
    with_commands("hello world");
    assert!(typed("hello /c"));
    assert!(typed("hello /co"));
    assert!(typed("hello "));
    assert!(!typed("hello wor"));
}

#[test]
fn the_failed_banner_is_one_sentence_without_a_doubled_error() {
    let said = super::why(&json!({ "code": 1, "stderr": "Error: Invalid API key · Please run /login\n" }));
    assert_eq!(said, "Claude Code stopped: Invalid API key. Please run /login");
}

#[test]
fn a_new_chat_while_a_turn_runs_opens_in_a_new_tab_and_leaves_this_chat_running() {
    let opened = opened();
    let run = running(true);
    new_chat();
    assert_eq!(with(|c| (c.run, c.state == State::Running)), (run, true));
    assert_eq!(
        *opened.borrow(),
        [json!({ "id": "chat", "as": "tab", "args": { "cwd": "/work/shop", "program": "claude", "account": { "name": "work" } }, "newTab": true, "after": "self" })]
    );
}

#[test]
fn a_resume_while_a_turn_runs_opens_in_a_new_tab_too() {
    let opened = opened();
    let run = running(true);
    resume("s1");
    assert_eq!(with(|c| c.run), run);
    assert_eq!(opened.borrow()[0]["args"]["resume"], "s1");
    assert_eq!(opened.borrow()[0]["newTab"], true);
}

/// Wings, answering `openHistory` with `picked` and keeping every call.
fn wings_picks(picked: Value) -> Rc<RefCell<Vec<(String, Value)>>> {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let kept = calls.clone();
    host::testing::answer(move |method, params| {
        kept.borrow_mut().push((method.to_owned(), params.clone()));
        Ok(if method == "openHistory" { picked.clone() } else { Value::Null })
    });
    calls
}

fn asked(calls: &Rc<RefCell<Vec<(String, Value)>>>, method: &str) -> Vec<Value> {
    calls.borrow().iter().filter(|(called, _)| called == method).map(|(_, params)| params.clone()).collect()
}

/// The starts of Claude Code the chat asked the Claude Code plugin for, as the spawns they come to.
fn spawns(calls: &Rc<RefCell<Vec<(String, Value)>>>) -> Vec<Value> {
    crate::link::testing::spawned(&calls.borrow())
}

/// Where in `order` (the calls, in order) the chat's Claude Code is started.
fn start_at(calls: &Rc<RefCell<Vec<(String, Value)>>>) -> usize {
    calls.borrow().iter().position(|(method, params)| method == "callProvider" && params["method"] == "start").expect("started")
}

#[test]
fn past_sessions_opens_wings_own_sheet_and_a_session_picked_there_goes_on_in_this_chat() {
    use super::open_past;
    let calls = wings_picks(json!({ "resume": "s2", "cwd": "/work/shop" }));
    let run = running(false);
    open_past();
    wings_plugin::task::block_on(async {});
    assert_eq!(asked(&calls, "openHistory"), [json!({ "resumeIn": "this tab" })]);
    // Here, as the chat is idle.
    assert_eq!(with(|c| c.run), run + 1);
    assert!(asked(&calls, "openView").is_empty());
    // While a turn runs, beside this chat.
    let calls = wings_picks(json!({ "resume": "s2", "cwd": "/work/shop" }));
    let run = running(true);
    open_past();
    wings_plugin::task::block_on(async {});
    assert_eq!(with(|c| c.run), run);
    assert_eq!(asked(&calls, "openView")[0]["args"]["resume"], "s2");
}

#[test]
fn a_past_session_of_another_folder_goes_on_in_a_new_chat_in_that_folder() {
    use super::open_past;
    let calls = wings_picks(json!({ "resume": "s3", "cwd": "/work/shop/api" }));
    let run = running(false);
    open_past();
    wings_plugin::task::block_on(async {});
    assert_eq!(with(|c| c.run), run);
    let opened = asked(&calls, "openView");
    assert_eq!((&opened[0]["args"]["resume"], &opened[0]["args"]["cwd"]), (&json!("s3"), &json!("/work/shop/api")));
}

#[test]
fn a_new_chat_while_idle_starts_here_and_opens_no_tab() {
    let opened = opened();
    let run = running(false);
    new_chat();
    assert_eq!(with(|c| c.run), run + 1);
    assert!(opened.borrow().is_empty());
}

/// A turn that ended with a question needs you as a permission card does, but only the card keeps other agents' messages out.
#[test]
fn a_chat_that_needs_you_is_asking_only_while_a_card_waits() {
    use crate::session::Item;
    let told = Rc::new(RefCell::new(Value::Null));
    let kept = told.clone();
    host::testing::answer(move |method, params| {
        if method == "setAgent" {
            *kept.borrow_mut() = params["agent"].clone();
        }
        Ok(Value::Null)
    });
    running(false);
    // Looked at, a question asked in words no longer needs you.
    focus(false);
    let reported = || {
        super::report_agent();
        wings_plugin::task::block_on(async {});
        (told.borrow()["state"].clone(), told.borrow()["summary"].clone(), told.borrow()["asking"].clone())
    };
    with(|c| {
        c.session.items = vec![Item::Text("Make the change?".into())];
        c.session.naming.heard(&json!({ "type": "system", "subtype": "post_turn_summary", "status_category": "blocked", "status_detail": "", "needs_action": "Make the change?" }));
    });
    assert_eq!(reported(), (json!("blocked"), json!("Make the change?"), json!(false)));
    with(|c| {
        c.session.working = true;
        c.session.items.push(Item::Ask(crate::session::Ask {
            request: "r1".into(),
            tool: "Bash".into(),
            summary: String::new(),
            detail: String::new(),
            cut_short: false,
            reason: None,
            caution: false,
            suggestions: Vec::new(),
            input: Value::Null,
            preview: Default::default(),
            asked: 0,
            answer: None,
            helper: None,
            waits: true,
        }));
    });
    assert_eq!(reported(), (json!("blocked"), json!("Asks to use Bash"), json!(true)));
    // A card Claude doesn't wait on (auto mode blocked it after the turn ended) doesn't make the chat need you.
    with(|c| {
        c.session.working = false;
        c.session.naming.summary = None;
        if let Some(Item::Ask(ask)) = c.session.items.last_mut() {
            ask.waits = false;
        }
    });
    assert_ne!(reported().0, json!("blocked"));
    with(|c| c.session.items.clear());
}

#[test]
fn a_waiting_summary_after_the_turn_ended_does_not_report_working() {
    use crate::session::Item;
    let told = Rc::new(RefCell::new(Value::Null));
    let kept = told.clone();
    host::testing::answer(move |method, params| {
        if method == "setAgent" {
            *kept.borrow_mut() = params["agent"].clone();
        }
        Ok(Value::Null)
    });
    running(false);
    with(|c| {
        c.session.working = false;
        c.session.items = vec![Item::Text("Checking the other session".into())];
        c.session.naming.heard(&json!({ "type": "system", "subtype": "post_turn_summary", "status_category": "waiting", "status_detail": "Working", "needs_action": "" }));
    });
    super::report_agent();
    wings_plugin::task::block_on(async {});
    assert_ne!(told.borrow()["state"], json!("working"));
    with(|c| c.session.items.clear());
}

/// Wings tells the page it came to the front, or went behind, as it does a real one.
fn focus(focused: bool) {
    host::testing::deliver("focus", 0, &json!({ "focused": focused }));
}

/// A turn that ended needing you in words, or done, stops saying so once you have looked at the chat, and stays that way
/// when you look away again; a permission card still needs you.
#[cfg(not(any(feature = "subagent", feature = "pane")))]
#[test]
fn a_turn_that_ended_needing_you_is_seen_once_the_chat_comes_to_the_front() {
    use crate::session::Item;
    let told = Rc::new(RefCell::new(Value::Null));
    let kept = told.clone();
    host::testing::answer(move |method, params| {
        if method == "setAgent" {
            *kept.borrow_mut() = params["agent"].clone();
        }
        Ok(Value::Null)
    });
    running(false);
    super::follow_focus();
    let state = || {
        wings_plugin::task::block_on(async {});
        told.borrow()["state"].clone()
    };
    focus(false);
    with(|c| {
        c.session.items = vec![Item::Text("Run this on the device and paste what it prints?".into())];
        c.session.naming.heard(&json!({ "type": "system", "subtype": "post_turn_summary", "status_category": "need_input", "status_detail": "", "needs_action": "Run the command on the device" }));
    });
    super::report_agent();
    assert_eq!(state(), json!("blocked"), "nobody has seen it yet");
    focus(true);
    assert_eq!(state(), json!("idle"), "you opened the chat");
    focus(false);
    super::report_agent();
    assert_eq!(state(), json!("idle"), "looking away doesn't make it new again");
    // The next turn ends done while you're elsewhere, and is seen once you look.
    with(|c| c.session.working = true);
    super::report_agent();
    with(|c| {
        c.session.working = false;
        c.session.naming.heard(&json!({ "type": "system", "subtype": "post_turn_summary", "status_category": "completed", "status_detail": "Fixed", "needs_action": "" }));
    });
    super::report_agent();
    assert_eq!(state(), json!("done"));
    focus(true);
    assert_eq!(state(), json!("idle"));
    with(|c| c.session.items.clear());
}

#[test]
fn a_message_from_another_agent_fills_the_message_box_and_is_sent_only_when_wings_says_so() {
    use super::take_agent_message;
    let calls = Rc::new(RefCell::new(Vec::new()));
    let kept = calls.clone();
    host::testing::answer(move |method, params| {
        kept.borrow_mut().push((method.to_owned(), params.clone()));
        Ok(Value::Null)
    });
    running(false);
    with(|c| (c.input, c.draft) = (None, String::new()));
    assert!(take_agent_message("hi", true).unwrap_err().contains("isn't running"));
    with(|c| c.input = Some(crate::link::testing::input()));
    // Without "Let agents message each other" it waits in the message box for you.
    assert_eq!(take_agent_message("(Message from another agent)\nReview it.", false), Ok(false));
    assert_eq!(with(|c| c.draft.clone()), "(Message from another agent)\nReview it.");
    // What is in the box stays yours.
    assert!(take_agent_message("Run the tests.", true).unwrap_err().contains("hasn't sent it"));
    with(|c| c.draft.clear());
    // With it, it is sent as your message, in one write.
    assert_eq!(take_agent_message("Run the tests.", true), Ok(true));
    wings_plugin::task::block_on(async {});
    let writes = crate::link::testing::writes(&calls.borrow());
    assert_eq!(writes.len(), 1, "{writes:?}");
    assert!(writes[0].contains("Run the tests."), "{}", writes[0]);
    let relayed: Value = serde_json::from_str(writes[0].lines().next().unwrap()).unwrap();
    assert_eq!((relayed["isSynthetic"].clone(), relayed["client_composed"].clone()), (json!(true), json!(true)), "{}", writes[0]);
    // The flag is for that message only: what you type next is yours.
    with(|c| (c.session.working, c.draft) = (false, "And now this".into()));
    super::send();
    wings_plugin::task::block_on(async {});
    let typed = crate::link::testing::writes(&calls.borrow()).pop().unwrap();
    assert!(typed.contains("And now this") && !typed.contains("isSynthetic"), "{typed}");
    assert!(with(|c| c.draft.is_empty() && c.session.working));
}

/// The right-click menu on selected words has Quote, which fills the message box with them as a quote, and Side question,
/// which asks Claude Code the words as a `side_question`, as `/btw` does.
#[test]
fn selected_words_can_be_quoted_into_the_message_box_or_asked_as_a_side_question() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let kept = calls.clone();
    host::testing::answer(move |method, params| {
        kept.borrow_mut().push((method.to_owned(), params.clone()));
        Ok(Value::Null)
    });
    running(false);
    with(|c| (c.input, c.draft) = (None, "Why?".into()));
    super::quote("first line\nsecond");
    assert_eq!(with(|c| c.draft.clone()), "Why?\n\n> first line\n> second\n\n");
    let menu = || with(|c| {
        c.session.mods.menu = Some(json!({ "x": 1, "y": 2, "selection": { "text": "what is a monad?" } }));
        wings_plugin::ui::tree_json(crate::mods_view::menu(c).unwrap()).to_string()
    });
    assert!(!menu().contains("Quote"), "a pane with no Claude Code of its own offers only Copy");
    with(|c| c.input = Some(crate::link::testing::input()));
    let shown = menu();
    assert!(shown.contains("Quote") && shown.contains("Side question"), "{shown}");
    super::side_question(" what is a monad? ");
    wings_plugin::task::block_on(async {});
    let writes = crate::link::testing::writes(&calls.borrow());
    let asked: Value = serde_json::from_str(writes.last().unwrap().lines().next().unwrap()).unwrap();
    assert_eq!(asked["request"], json!({ "subtype": "side_question", "question": "what is a monad?" }), "{writes:?}");
    with(|c| (c.input, c.session.mods.menu, c.draft) = (None, None, String::new()));
}

/// Comments from the diff viewer for this chat wait above the message box, are kept with the tab, go out with the next
/// message once, and a message with none carries none.
#[test]
fn review_comments_wait_for_the_next_message_which_carries_them_once() {
    use super::{clear_review, remove_review, review_comment, send};
    let calls = Rc::new(RefCell::new(Vec::new()));
    let kept = calls.clone();
    host::testing::answer(move |method, params| {
        kept.borrow_mut().push((method.to_owned(), params.clone()));
        Ok(Value::Null)
    });
    running(false);
    with(|c| (c.input, c.draft, c.review) = (Some(crate::link::testing::input()), String::new(), Vec::new()));
    let key = crate::review::key();
    let event = |chat: &str, id: &str, line: u64, body: &str| json!({ "chat": chat, "path": "src/a.rs", "side": "new", "line": line, "quote": "let a = 1;", "body": body, "id": id });
    review_comment(&event(&key, "1:-1", 12, "Why one?"));
    review_comment(&event(&key, "1:-2", 14, "And this?"));
    // Another chat's comment isn't ours.
    review_comment(&event("chat-other", "1:-3", 1, "Not for this chat"));
    assert_eq!(with(|c| c.review.len()), 2);
    // The tab keeps them.
    let saved = asked(&calls, "setTabState");
    assert_eq!(saved.last().unwrap()["state"]["reviewComments"].as_array().unwrap().len(), 2);
    // One is taken off, a taken-back draft goes too.
    remove_review(0);
    assert_eq!(with(|c| c.review.iter().map(|c| c.body.clone()).collect::<Vec<_>>()), ["And this?"]);
    review_comment(&event(&key, "1:-4", 20, "Third"));
    review_comment(&json!({ "chat": key, "delete": true, "id": "1:-4" }));
    assert_eq!(with(|c| c.review.len()), 1);
    // With a message typed, it goes out with the comment after it, and the comments are spent.
    with(|c| c.draft = "Fix these".into());
    send();
    wings_plugin::task::block_on(async {});
    let writes = crate::link::testing::writes(&calls.borrow());
    assert_eq!(writes.len(), 1, "{writes:?}");
    assert!(writes[0].contains("Fix these") && writes[0].contains("src/a.rs:14") && writes[0].contains("let a = 1;") && writes[0].contains("And this?"), "{}", writes[0]);
    assert!(with(|c| c.review.is_empty()));
    let saved = asked(&calls, "setTabState");
    assert_eq!(saved.last().unwrap()["state"]["reviewComments"], json!([]));
    // The next message has none of them; and Clear takes them all off.
    review_comment(&event(&key, "2:-1", 1, "Later"));
    clear_review();
    assert!(with(|c| c.review.is_empty()));
    with(|c| c.draft = "Plain".into());
    send();
    wings_plugin::task::block_on(async {});
    let writes = crate::link::testing::writes(&calls.borrow());
    assert_eq!(writes.len(), 2);
    assert!(writes[1].contains("Plain") && !writes[1].contains("Review comments"), "{}", writes[1]);
}

/// A tab that kept comments shows them again after a restart.
#[test]
fn a_restarted_tab_gets_its_unsent_review_comments_back() {
    let saved = json!({ "reviewComments": [{ "id": "1:-1", "path": "src/a.rs", "old": false, "line": 3, "quote": "x", "body": "Why?" }] });
    wings_with_tab(saved.clone());
    wings_plugin::task::block_on(super::open_with(json!({ "cwd": "/work/shop" }), saved));
    assert_eq!(with(|c| c.review.len()), 1);
    assert_eq!(with(|c| c.review[0].place()), "src/a.rs:3");
}

/// Wings answering `tabState` with `saved`, keeping every call.
fn wings_with_tab(saved: Value) -> Rc<RefCell<Vec<(String, Value)>>> {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let kept = calls.clone();
    host::testing::answer(move |method, params| {
        kept.borrow_mut().push((method.to_owned(), params.clone()));
        if let Some(answer) = crate::link::testing::answer(method, params) {
            return Ok(answer);
        }
        Ok(if method == "tabState" { saved.clone() } else { Value::Null })
    });
    calls
}

/// What the start of the tab sent Claude Code with it: the `input` of each start.
fn started_with(calls: &Rc<RefCell<Vec<(String, Value)>>>) -> Vec<String> {
    spawns(calls).iter().map(|params| params["input"].as_str().unwrap_or_default().to_owned()).collect()
}

fn user_lines(input: &str) -> Vec<Value> {
    input.lines().filter_map(|line| serde_json::from_str::<Value>(line).ok()).filter(|line| line["type"] == "user").collect()
}

/// Wings answering `project` with `/work/shown`, `transcript` with entries that ran in `/work/ran`, and `tabState` with `saved`.
fn wings_showing_another_project(saved: Value) -> Rc<RefCell<Vec<(String, Value)>>> {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let kept = calls.clone();
    host::testing::answer(move |method, params| {
        kept.borrow_mut().push((method.to_owned(), params.clone()));
        if let Some(answer) = crate::link::testing::answer(method, params) {
            return Ok(answer);
        }
        Ok(match method {
            "tabState" => saved.clone(),
            "project" => json!({ "path": "/work/shown" }),
            "transcript" => json!([{ "type": "user", "message": {} }, { "type": "user", "cwd": "/work/ran", "message": {} }]),
            _ => Value::Null,
        })
    });
    calls
}

#[test]
fn a_restored_tab_without_a_saved_folder_starts_where_its_session_ran_not_in_the_project_on_screen() {
    let saved = json!({ "sessionId": "s1", "dirs": [] });
    let calls = wings_showing_another_project(saved.clone());
    wings_plugin::task::block_on(super::open_with(json!({}), saved));
    assert_eq!(spawns(&calls)[0]["folder"], "/work/ran");
    assert_eq!(with(|c| c.cwd.clone()), "/work/ran");
}

#[test]
fn a_saved_folder_wins_over_the_transcript_and_a_new_chat_without_one_starts_in_the_project() {
    let saved = json!({ "sessionId": "s1", "cwd": "/work/saved" });
    let calls = wings_showing_another_project(saved.clone());
    wings_plugin::task::block_on(super::open_with(json!({}), saved));
    assert_eq!(spawns(&calls)[0]["folder"], "/work/saved");
    let calls = wings_showing_another_project(json!({}));
    wings_plugin::task::block_on(super::open_with(json!({}), json!({})));
    assert_eq!(spawns(&calls)[0]["folder"], "/work/shown");
}

/// A tab whose session Claude Code moved into a worktree that was removed since starts again in the folder the session
/// started in, as Claude Code does, and its tab goes back to that folder's project.
#[test]
fn a_chat_whose_worktree_was_removed_starts_again_where_its_session_started() {
    const WORKTREE: &str = "/work/shop/.claude/worktrees/badge";
    let saved = json!({ "sessionId": "s1", "cwd": WORKTREE });
    let calls = Rc::new(RefCell::new(Vec::new()));
    let (kept, state) = (calls.clone(), saved.clone());
    host::testing::answer(move |method, params| {
        kept.borrow_mut().push((method.to_owned(), params.clone()));
        if let Some(answer) = crate::link::testing::answer(method, params) {
            return Ok(answer);
        }
        let entered = json!({ "worktreePath": WORKTREE, "worktreeBranch": "badge" });
        match method {
            "exec" if params["cwd"] == WORKTREE => Err(format!("{WORKTREE} is not a folder")),
            "tabState" => Ok(state.clone()),
            "transcript" => Ok(json!([
                { "type": "user", "cwd": "/work/shop", "message": { "content": "Add a badge" } },
                { "type": "assistant", "cwd": "/work/shop", "message": { "content": [{ "type": "tool_use", "id": "w1", "name": "EnterWorktree", "input": {} }] } },
                { "type": "user", "cwd": WORKTREE, "message": { "content": [{ "type": "tool_result", "tool_use_id": "w1", "content": "Entered" }] }, "toolUseResult": entered },
            ])),
            _ => Ok(Value::Null),
        }
    });
    wings_plugin::task::block_on(super::open_with(json!({}), saved));
    assert_eq!(spawns(&calls)[0]["folder"], "/work/shop");
    assert_eq!(with(|c| c.cwd.clone()), "/work/shop");
    assert_eq!(asked(&calls, "moveTab").last().map(|params| params["folder"].clone()), Some(json!("/work/shop")));
    assert_eq!(asked(&calls, "setTabState").last().unwrap()["state"]["cwd"], "/work/shop", "it opens there next time too");
}

/// A tab saved by 0.2.202 keeps the Claude Code plugin's session key as "provider", which an update must still follow.
#[test]
fn a_tab_saved_with_the_old_session_key_follows_its_claude_code_again() {
    let saved = json!({ "provider": "k1", "cwd": "/work/shop" });
    let calls = wings_with_tab(saved.clone());
    // It follows until Claude Code ends, which it doesn't here.
    wings_plugin::task::spawn(super::open_with(json!({ "cwd": "/work/shop" }), saved));
    wings_plugin::task::block_on(async {});
    assert_eq!(asked(&calls, "followSession")[0], json!({ "provider": crate::link::PROVIDER, "session": "k1" }));
    assert!(spawns(&calls).is_empty());
}

#[test]
fn a_tab_saves_the_folder_it_runs_in() {
    let calls = wings_with_tab(json!({}));
    wings_plugin::task::block_on(super::open_with(json!({ "cwd": "/work/shop" }), json!({})));
    assert_eq!(asked(&calls, "setTabState").last().unwrap()["state"]["cwd"], "/work/shop");
}

#[test]
fn picking_the_ultracode_row_of_the_model_menu_sends_the_setting_and_shows_it_on() {
    let calls = wings_with_tab(json!({}));
    with(|c| {
        c.input = Some(crate::link::testing::input());
        c.session.models = vec![crate::session::Model { value: "opus".into(), name: "Opus 5.5".into(), efforts: vec!["high".into()], resolved: "claude-opus-5-5".into(), fast: false, description: String::new(), overflow: false }];
        c.session.options.applied(&json!({ "ultracode": false, "ultracodeAvailable": true }));
    });
    let (tree, handlers) = wings_plugin::ui::export(with(|c| crate::view::pickers(c)));
    let menu = tree.as_array().unwrap().iter().find(|node| node["props"]["label"] == "Model and effort").unwrap();
    assert!(handlers.call(menu["props"]["onChange"].as_str().unwrap(), &json!({ "value": crate::view::ULTRACODE })));
    wings_plugin::task::block_on(async {});
    assert!(with(|c| c.session.options.ultracode));
    let writes = crate::link::testing::writes(&calls.borrow());
    assert!(writes.iter().any(|text| text.contains("apply_flag_settings") && text.contains("\"ultracode\":true")), "{writes:?}");
    let after = wings_plugin::ui::export(with(|c| crate::view::pickers(c))).0;
    assert_eq!(after[0]["props"]["badge"], "Ultracode");
}

#[test]
fn a_prompt_a_coding_agent_opened_the_chat_with_goes_to_claude_code_as_not_yours() {
    let calls = wings_with_tab(json!({}));
    wings_plugin::task::block_on(super::open_with(json!({ "cwd": "/work/shop", "prompt": "Take over the retry work", "relayed": true }), json!({})));
    let inputs = started_with(&calls);
    let sent = user_lines(&inputs[0]);
    assert_eq!(sent.len(), 1, "{}", inputs[0]);
    assert_eq!((sent[0]["isSynthetic"].clone(), sent[0]["client_composed"].clone()), (json!(true), json!(true)), "{}", inputs[0]);
    assert!(with(|c| !c.first_relayed), "only that first message is marked");
}

#[test]
fn a_new_chat_opened_with_a_prompt_sends_it_once_as_the_first_message_and_shows_it_as_yours() {
    let calls = wings_with_tab(json!({}));
    wings_plugin::task::block_on(super::open_with(json!({ "cwd": "/work/shop", "prompt": "Run the tests" }), json!({})));
    let inputs = started_with(&calls);
    assert_eq!(inputs.len(), 1);
    let sent = user_lines(&inputs[0]);
    assert_eq!(sent.len(), 1, "{}", inputs[0]);
    assert_eq!(sent[0]["message"]["content"], json!("Run the tests"));
    assert!(sent[0].get("isSynthetic").is_none(), "a prompt another plugin passes is not marked");
    // The message stays shown as yours.
    assert!(with(|c| c.session.items.contains(&crate::session::Item::User("Run the tests".into())) && c.session.prompts.len() == 1 && c.prompted && c.first_prompt.is_none()));
    // The tab keeps that it was sent, so a restart goes on without it.
    let saved = asked(&calls, "setTabState");
    assert_eq!(saved.last().unwrap()["state"]["prompted"], true);
}

#[test]
fn a_chat_schedules_opened_with_a_prompt_asks_its_account_before_it_starts_and_writes_nothing_after() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let kept = calls.clone();
    host::testing::answer(move |method, params| {
        kept.borrow_mut().push((method.to_owned(), params.clone()));
        if let Some(answer) = crate::link::testing::answer(method, params) {
            return Ok(answer);
        }
        Ok(match method {
            "claudeAccountChoices" => json!([{ "name": null, "signedIn": true, "current": true }]),
            _ => Value::Null,
        })
    });
    wings_plugin::task::block_on(super::open_with(json!({ "cwd": "/work/shop", "prompt": "Run the tests" }), json!({})));
    let order: Vec<String> = calls.borrow().iter().map(|(method, _)| method.clone()).collect();
    let asked_at = order.iter().position(|method| method == "claudeAccountChoices").expect("asked");
    let spawned_at = start_at(&calls);
    // Its model and effort go with the start, as no click comes to let a write through after it.
    assert!(asked_at < spawned_at, "{order:?}");
    assert!(crate::link::testing::writes(&calls.borrow()).is_empty(), "{order:?}");
}

#[test]
fn the_model_and_effort_kept_for_the_account_go_before_the_first_prompt() {
    let choices: crate::prefs::Choices = serde_json::from_value(json!({ "": { "model": "sonnet", "effort": "low" } })).unwrap();
    let account = host::AccountChoice { name: None, email: None, signed_in: true, current: true, promotion: None };
    let lines = with(|c| {
        c.choice_due = true;
        super::opening_choice(c, vec![account], &choices, &crate::prefs::Choices::new())
    });
    let subtypes: Vec<String> = lines.lines().filter_map(|line| serde_json::from_str::<Value>(line).ok()).filter_map(|line| line["request"]["subtype"].as_str().map(str::to_owned)).collect();
    assert_eq!(subtypes, ["set_model", "apply_flag_settings", "get_settings"]);
    assert!(with(|c| !c.choice_due), "not again once Claude Code runs");
}

#[test]
fn a_new_thread_starts_on_the_projects_thread_model_and_effort_and_a_project_chat_on_the_projects_chat_model() {
    let home = "/home/u/Wings Projects/Shop";
    // The requests a chat opened with `args` starts Claude Code with.
    let requests = |args: Value| {
        let calls = wings_with_tab(json!({}));
        wings_plugin::task::block_on(super::open_with(args, json!({})));
        started_with(&calls)[0].lines().filter_map(|line| serde_json::from_str::<Value>(line).ok()).filter(|line| line["type"] == "control_request").map(|line| line["request"].clone()).collect::<Vec<Value>>()
    };
    let thread = requests(json!({ "cwd": "/work/shop-web.wt/badge", "thread": "t1", "home": home, "prompt": "Add a cart badge", "model": "sonnet", "effort": "low" }));
    assert!(thread.iter().any(|request| request["subtype"] == "set_model" && request["model"] == "sonnet"), "{thread:?}");
    assert!(thread.iter().any(|request| request["subtype"] == "apply_flag_settings" && request.to_string().contains("\"low\"")), "{thread:?}");
    crate::threads::kv::set(&crate::threads::models_key(home), &json!({ "chat": "haiku", "threads": "sonnet" }));
    let coordinator = requests(json!({ "cwd": home, "home": home }));
    assert!(coordinator.iter().any(|request| request["subtype"] == "set_model" && request["model"] == "haiku"), "{coordinator:?}");
    // A plain chat starts as before: on its account's pick, none here.
    let plain = requests(json!({ "cwd": "/work/shop" }));
    assert!(!plain.iter().any(|request| request["subtype"] == "set_model"), "{plain:?}");
}

#[test]
fn a_session_brought_to_the_picked_account_asks_wings_to_copy_its_transcript_and_a_plain_resume_does_not() {
    let id = "3c21b0c5-8113-4f55-9493-fa156c3fa369";
    let account = |args: Value| {
        let calls = wings_with_tab(json!({}));
        wings_plugin::task::block_on(super::open_with(args, json!({})));
        spawns(&calls)[0]["account"].clone()
    };
    let picked = json!({ "name": "personal" });
    assert_eq!(account(json!({ "cwd": "/work/shop", "resume": id, "fork": true, "account": picked, "bring": true })), json!({ "session": id, "name": "personal", "pick": true, "bring": true }));
    // A resume that only names the account still runs where the session's transcript is.
    assert_eq!(account(json!({ "cwd": "/work/shop", "resume": id, "account": picked })), json!({ "session": id, "name": "personal", "pick": true, "bring": false }));
}

#[test]
fn a_reloaded_tab_does_not_send_the_prompt_again() {
    // Restarted before Claude Code named its session: the state holds no session, only that the prompt went.
    let calls = wings_with_tab(json!({}));
    wings_plugin::task::block_on(super::open_with(
        json!({ "cwd": "/work/shop", "prompt": "Run the tests" }),
        json!({ "sessionId": null, "dirs": [], "account": null, "prompted": true }),
    ));
    assert_eq!(started_with(&calls).len(), 1);
    assert!(user_lines(&started_with(&calls)[0]).is_empty());
    assert!(with(|c| c.prompted && !c.session.working));
    // Restarted with a session saved.
    let calls = wings_with_tab(json!({}));
    wings_plugin::task::block_on(super::open_with(json!({ "cwd": "/work/shop", "prompt": "Run the tests" }), json!({ "sessionId": "s1" })));
    assert!(user_lines(&started_with(&calls)[0]).is_empty());
    assert!(spawns(&calls)[0]["flags"].as_array().unwrap().contains(&json!("--resume=s1")));
}

#[test]
fn a_prompt_is_ignored_when_the_chat_resumes_a_session_or_forks_one() {
    let new = Launch::default();
    let fresh = |args: Value| first_prompt(&json!({}), &args, &new);
    assert_eq!(fresh(json!({ "prompt": "Go" })), Some("Go".into()));
    assert_eq!(fresh(json!({ "prompt": "Go", "resume": "s1" })), None);
    assert_eq!(first_prompt(&json!({}), &json!({ "prompt": "Go" }), &Launch { fork: true, before: None }), None);
    assert_eq!(fresh(json!({ "prompt": "  " })), None);
    assert_eq!(fresh(json!({ "prompt": 3 })), None);
    assert_eq!(fresh(json!({})), None);
    let calls = wings_with_tab(json!({}));
    wings_plugin::task::block_on(super::open_with(json!({ "cwd": "/work/shop", "prompt": "Go", "resume": "s1" }), json!({})));
    assert!(user_lines(&started_with(&calls)[0]).is_empty());
    assert!(with(|c| !c.prompted && c.first_prompt.is_none()));
}

/// Wings' `processWrite` refuses a line over 8 MB, so a picture that would take the message past it isn't added, and a send
/// that is still too big writes nothing and keeps the draft and pictures.
#[test]
fn a_message_too_big_for_claude_code_is_refused_in_the_box_and_not_written() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let kept = calls.clone();
    host::testing::answer(move |method, params| {
        kept.borrow_mut().push((method.to_owned(), params.clone()));
        Ok(Value::Null)
    });
    running(false);
    let big = "A".repeat(5 * 1024 * 1024);
    with(|c| {
        c.input = Some(crate::link::testing::input());
        (c.draft = "look at these".into(), c.images.clear(), c.image_note = None);
    });
    super::paste_image(&json!({ "mediaType": "image/png", "data": big }));
    assert_eq!(with(|c| c.images.len()), 1);
    super::paste_image(&json!({ "mediaType": "image/png", "data": big }));
    assert_eq!(with(|c| c.images.len()), 1, "the second would pass 8 MB");
    assert!(with(|c| c.image_note.clone()).unwrap().contains("bigger than the 8 MB"));
    // One that got in some other way (a restored draft) is stopped at the send.
    with(|c| c.images.push(("image/png".into(), big.clone())));
    super::send();
    wings_plugin::task::block_on(async {});
    assert!(crate::link::testing::writes(&calls.borrow()).is_empty());
    assert_eq!(with(|c| (c.draft.clone(), c.images.len())), ("look at these".to_owned(), 2));
    assert!(with(|c| c.image_note.clone()).unwrap().contains("bigger than the 8 MB"));
    with(|c| (c.draft.clear(), c.images.clear(), c.image_note = None));
}

/// The message box takes a text paste only while the message stays under 8 MB with its pictures, and one it refused says why.
#[test]
fn a_text_paste_too_big_to_send_is_refused_with_a_note() {
    with(|c| (c.input = None, c.images.clear(), c.image_note = None));
    let empty = with(|c| super::paste_limit(c));
    assert!(empty > 8_000_000 && empty < super::WRITE_MAX);
    with(|c| c.images.push(("image/png".into(), "A".repeat(3_000_000))));
    assert!(with(|c| super::paste_limit(c)) < empty - 3_000_000, "the picture takes its share");
    super::paste_refused(&json!({ "bytes": 9_000_000 }));
    assert_eq!(with(|c| c.image_note.clone()).as_deref(), Some("That paste would make the message bigger than the 8 MB Claude Code takes."));
    with(|c| (c.images.clear(), c.image_note = None));
}

/// Pictures pasted in another agent's chat stayed in the box and the agent got only the words. They go with the message, by
/// the id Wings shows them by, and the box empties.
#[test]
fn pictures_go_to_another_agent_with_the_message() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let kept = calls.clone();
    host::testing::answer(move |method, params| {
        kept.borrow_mut().push((method.to_owned(), params.clone()));
        Ok(Value::Null)
    });
    running(false);
    with(|c| {
        c.input = Some(crate::link::Input::Session("agent/agent".into(), "s1".into()));
        (c.draft = "what is this?".into(), c.images = vec![("image/png".into(), "iVBORw0KGgo=".into())], c.image_note = None);
    });
    super::send();
    wings_plugin::task::block_on(async {});
    let sent = calls.borrow().iter().find(|(method, params)| method == "callProvider" && params["method"] == "send").map(|(_, params)| params["params"].clone()).expect("sent");
    let picture = json!({ "id": crate::images::id("iVBORw0KGgo="), "media_type": "image/png", "data": "iVBORw0KGgo=" });
    assert_eq!((&sent["text"], &sent["pictures"]), (&json!("what is this?"), &json!([picture])));
    assert!(with(|c| c.draft.is_empty() && c.images.is_empty()));
    with(|c| c.input = None);
}

/// Another agent's provider writes the message to its program as one line too, so a draft past 8 MB stays in the box and
/// says why instead of failing on the provider's side.
#[test]
fn a_message_too_big_for_another_agent_stays_in_the_box() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let kept = calls.clone();
    host::testing::answer(move |method, params| {
        kept.borrow_mut().push((method.to_owned(), params.clone()));
        Ok(Value::Null)
    });
    running(false);
    let big = "word ".repeat(2 * 1024 * 1024);
    with(|c| {
        c.input = Some(crate::link::Input::Session("agent/agent".into(), "s1".into()));
        (c.draft = big.clone(), c.image_note = None);
    });
    super::send();
    wings_plugin::task::block_on(async {});
    assert!(!calls.borrow().iter().any(|(method, params)| method == "callProvider" && params["method"] == "send"), "nothing sent");
    assert_eq!(with(|c| c.draft.len()), big.len(), "the draft stays");
    assert!(with(|c| c.image_note.clone()).unwrap().contains("bigger than the 8 MB"));
    with(|c| (c.draft.clear(), c.image_note = None, c.input = None));
}

/// A bare /model, /tasks, /copy and the rest open the chat's own screen and send nothing to Claude Code; with words after the
/// name they are sent as before.
#[test]
fn a_bare_slash_command_opens_the_chats_screen_and_sends_nothing() {
    use super::send;
    let calls = Rc::new(RefCell::new(Vec::new()));
    let kept = calls.clone();
    host::testing::answer(move |method, params| {
        kept.borrow_mut().push((method.to_owned(), params.clone()));
        Ok(Value::Null)
    });
    running(false);
    with(|c| {
        c.input = Some(crate::link::testing::input());
        c.model_dialog = false;
        c.session.set_rows(vec![crate::session::Item::User("hi".into()), crate::session::Item::Text("Hello there".into())]);
    });
    let writes = || crate::link::testing::writes(&calls.borrow()).len();
    for typed in ["/model", "/effort", "/fork", "/copy", "/copy 1", "/tasks", "/bookmarks"] {
        with(|c| c.draft = typed.into());
        send();
        wings_plugin::task::block_on(async {});
        assert!(with(|c| c.draft.is_empty()), "{typed}");
    }
    assert_eq!(writes(), 0, "none of them went to Claude Code");
    assert!(with(|c| c.model_dialog && c.fork_ask && c.session.cmds.copy == Some(1)));
    // Nothing is running or bookmarked: the panel groups say so in the conversation.
    let notices = with(|c| c.session.items.iter().filter(|item| matches!(item, crate::session::Item::Notice(_))).count());
    assert_eq!(notices, 2);
    let shown = with(|c| wings_plugin::ui::tree_json(crate::screens::model_dialog(c).unwrap()).to_string());
    assert!(shown.contains("Model and effort"));
    with(|c| (c.model_dialog, c.fork_ask, c.session.cmds.copy) = (false, false, None));
    // With words after it, a command Claude Code lists goes to it: it takes a model's name in -p.
    with(|c| c.session.commands = vec![SlashCommand { name: "model".into(), builtin: true, ..SlashCommand::default() }]);
    with(|c| c.draft = "/model opus".into());
    send();
    wings_plugin::task::block_on(async {});
    assert_eq!(writes(), 1);
    assert!(!with(|c| c.model_dialog));
}

/// Records what the chat asks Wings, with Claude Code running and idle.
fn recording() -> Rc<RefCell<Vec<(String, Value)>>> {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let kept = calls.clone();
    host::testing::answer(move |method, params| {
        kept.borrow_mut().push((method.to_owned(), params.clone()));
        Ok(Value::Null)
    });
    running(false);
    with(|c| {
        c.input = Some(crate::link::testing::input());
        c.session.items.clear();
        c.session.commands.clear();
        c.help = None;
    });
    calls
}

fn written(calls: &Rc<RefCell<Vec<(String, Value)>>>) -> Vec<String> {
    wings_plugin::task::block_on(async {});
    crate::link::testing::writes(&calls.borrow())
}

/// `claude -p` answers `/theme` with "/theme isn't available in this environment.": the chat says where it runs instead,
/// typed or picked from the menu, and Claude Code hears nothing.
#[test]
fn a_command_only_claude_codes_terminal_runs_gets_a_note_and_is_not_sent() {
    let calls = recording();
    with(|c| c.draft = "/theme".into());
    super::send();
    super::insert_command("ios");
    assert!(written(&calls).is_empty());
    with(|c| {
        assert!(c.draft.is_empty());
        let notes: Vec<&crate::session::Item> = c.session.items.iter().collect();
        assert_eq!(notes, [&crate::session::Item::Notice("/theme runs only in Claude Code in a terminal".into()), &crate::session::Item::Notice("/mobile runs only in Claude Code in a terminal".into())]);
    });
    // One the chat has typed with what it doesn't take says how it is typed.
    with(|c| c.draft = "/tasks now".into());
    super::send();
    assert!(written(&calls).is_empty());
    assert!(with(|c| c.session.items.last() == Some(&crate::session::Item::Notice("Type /tasks alone, with nothing after it".into()))));
}

/// `/help` opens the list of every command, and its key is when the chat asks Claude Code to look for skills on disk again.
#[test]
fn help_lists_every_command_and_asks_claude_code_for_its_skills_again() {
    let calls = recording();
    with(|c| c.draft = "/help mod".into());
    super::send();
    let writes = written(&calls);
    assert_eq!(writes.len(), 1);
    let asked: Value = serde_json::from_str(writes[0].trim()).unwrap();
    assert_eq!((asked["request_id"].as_str(), asked["request"].clone()), (Some(super::RELOAD_SKILLS), json!({ "subtype": "reload_skills" })));
    with(|c| assert_eq!((c.help.as_deref(), c.draft.as_str()), (Some("mod"), "")));
    // The skill Claude Code then finds is in the menu.
    with(|c| c.session.hear(&json!({ "type": "system", "subtype": "commands_changed", "commands": [{ "name": "deploy-preview", "description": "Deploy a preview", "argumentHint": "" }] })));
    typed("/dep");
    assert_eq!(with(|c| super::command_matches(c).first().map(|command| command.name.clone())), Some("deploy-preview".into()));
    with(|c| c.help = None);
}

/// Typing `/` opens the slash menu, which has Claude Code look for skills on disk again, once per opening, and the list
/// it then sends replaces the menu's in place.
#[test]
fn opening_the_slash_menu_asks_claude_code_for_its_skills_once() {
    let calls = recording();
    with(|c| c.menu_reload = Default::default());
    typed("/");
    typed("/de");
    let writes = written(&calls);
    assert_eq!(writes.len(), 1, "one per opening");
    let asked: Value = serde_json::from_str(writes[0].trim()).unwrap();
    assert_eq!(asked["request"], json!({ "subtype": "reload_skills" }));
    with(|c| c.session.hear(&json!({ "type": "system", "subtype": "commands_changed", "commands": [{ "name": "deploy-preview", "description": "Deploy a preview", "argumentHint": "" }] })));
    assert_eq!(with(|c| super::command_matches(c).first().map(|command| command.name.clone())), Some("deploy-preview".into()));
    typed("");
}

/// Claude Code sends a `/word` it doesn't know to Claude as text, and so does the chat.
#[test]
fn a_slash_word_no_one_knows_is_sent_as_a_message() {
    let calls = recording();
    with(|c| c.draft = "/frobnicate the cache".into());
    super::send();
    let writes = written(&calls);
    let message: Value = serde_json::from_str(writes[0].lines().next().unwrap()).unwrap();
    assert_eq!((message["type"].as_str(), message["message"]["content"].as_str()), (Some("user"), Some("/frobnicate the cache")));
    assert!(with(|c| c.session.items.iter().all(|item| !matches!(item, crate::session::Item::Notice(_)))));
}

/// Claude Code lists `/clear` with the aliases `/reset` and `/new`, which it runs: the menu finds `/clear` by them, and
/// the chat sends them on.
#[test]
fn an_alias_of_a_listed_command_completes_and_is_sent() {
    let calls = recording();
    with(|c| c.session.commands = crate::session::commands(&json!([{ "name": "clear", "description": "Start a new session", "argumentHint": "", "aliases": ["reset", "new"], "builtin": true }])));
    typed("/rese");
    assert_eq!(with(|c| super::command_matches(c).first().map(|command| (command.name.clone(), command.aliases.clone()))), Some(("clear".into(), vec!["reset".into(), "new".into()])));
    with(|c| c.draft = "/reset".into());
    super::send();
    // The menu's own ask for skills went first.
    assert!(written(&calls).iter().any(|line| line.contains("\"content\":\"/reset\"")));
}

/// With Claude Code stopped, `/help` still lists the commands, and Escape closes it rather than doing anything else.
#[test]
fn help_opens_without_claude_code_and_escape_closes_it() {
    let calls = recording();
    with(|c| (c.input, c.draft) = (None, "/help".into()));
    super::send();
    assert!(written(&calls).is_empty());
    assert_eq!(with(|c| c.help.clone()), Some(String::new()));
    with(|c| c.session.working = true);
    super::escape();
    assert!(with(|c| c.help.is_none() && c.session.working));
    with(|c| c.session.working = false);
}

#[test]
fn a_new_chat_starts_on_the_model_and_effort_last_picked_under_its_account_once() {
    let choice = |name: &str, current: bool| host::AccountChoice { name: Some(name.to_owned()), email: None, signed_in: true, current, promotion: None };
    let choices: crate::prefs::Choices =
        serde_json::from_value(json!({ "work": { "model": "sonnet", "effort": "low" }, "home": { "model": "opus" } })).unwrap();
    let lines = with(|c| {
        c.choice_due = true;
        c.accounts.clear();
        // The accounts aren't known yet: nothing is sent, and it is still due.
        assert_eq!(super::restore_from(c, 1, &choices, &Default::default()), None);
        assert!(c.choice_due);
        c.accounts = vec![choice("home", false), choice("work", true)];
        let lines = super::restore_from(c, 2, &choices, &Default::default()).expect("work's choice");
        assert_eq!((c.session.model.as_deref(), c.session.effort.as_deref()), (Some("sonnet"), Some("low")));
        // Once only, and never for a chat that resumed a session.
        assert_eq!(super::restore_from(c, 3, &choices, &Default::default()), None);
        lines
    });
    let sent: Vec<Value> = lines.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    let subtypes: Vec<&str> = sent.iter().filter_map(|line| line["request"]["subtype"].as_str()).collect();
    assert_eq!(subtypes, ["set_model", "apply_flag_settings", "get_settings"]);
    assert_eq!(sent[0]["request"]["model"], "sonnet");
    assert_eq!(sent[1]["request"]["settings"]["effortLevel"], "low");
}

#[test]
fn a_resumed_chat_comes_back_on_what_was_last_picked_in_its_session_and_an_unchanged_one_is_left_alone() {
    let sessions: crate::prefs::Choices = serde_json::from_value(json!({ "s1": { "model": "haiku", "effort": "low" } })).unwrap();
    let accounts: crate::prefs::Choices = serde_json::from_value(json!({ "": { "model": "opus", "effort": "max" } })).unwrap();
    let account = host::AccountChoice { name: None, email: None, signed_in: true, current: true, promotion: None };
    let lines = with(|c| {
        c.accounts = vec![account.clone()];
        c.choice_due = true;
        c.choice_session = Some("s1".into());
        let lines = super::restore_from(c, 1, &accounts, &sessions).expect("the session's pick, not the account's");
        assert_eq!((c.session.model.as_deref(), c.session.effort.as_deref()), (Some("haiku"), Some("low")));
        assert_eq!(super::restore_from(c, 2, &accounts, &sessions), None, "once");
        // A session nothing was picked in keeps what Claude Code resumed it on, whatever the account's default is.
        c.choice_due = true;
        c.choice_session = Some("s2".into());
        assert_eq!(super::restore_from(c, 3, &accounts, &sessions), None);
        assert!(!c.choice_due);
        lines
    });
    assert!(lines.contains("\"model\":\"haiku\""), "{lines}");
}

/// Claude Code started again with no click to let a write through, as after a sign-in, comes up on the model and effort
/// you last picked: a new chat asks its account before it starts, so the pick goes with the start.
#[test]
fn a_new_chat_with_no_prompt_asks_its_account_before_it_starts_and_writes_nothing_after() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let kept = calls.clone();
    host::testing::answer(move |method, params| {
        kept.borrow_mut().push((method.to_owned(), params.clone()));
        if let Some(answer) = crate::link::testing::answer(method, params) {
            return Ok(answer);
        }
        Ok(match method {
            "claudeAccountChoices" => json!([{ "name": null, "signedIn": true, "current": true }]),
            _ => Value::Null,
        })
    });
    wings_plugin::task::block_on(super::open_with(json!({ "cwd": "/work/shop" }), json!({})));
    let order: Vec<String> = calls.borrow().iter().map(|(method, _)| method.clone()).collect();
    let asked_at = order.iter().position(|method| method == "claudeAccountChoices").expect("asked");
    let spawned_at = start_at(&calls);
    assert!(asked_at < spawned_at, "{order:?}");
    assert!(crate::link::testing::writes(&calls.borrow()).is_empty(), "{order:?}");
}

/// A resumed session's own pick goes with its start too.
#[test]
fn a_resumed_sessions_kept_pick_goes_with_its_start() {
    let sessions: crate::prefs::Choices = serde_json::from_value(json!({ "s1": { "model": "haiku" } })).unwrap();
    let lines = with(|c| {
        c.choice_due = true;
        c.choice_session = Some("s1".into());
        super::opening_choice(c, Vec::new(), &crate::prefs::Choices::new(), &sessions)
    });
    assert!(lines.contains("\"set_model\"") && lines.contains("\"haiku\""), "{lines}");
    assert!(with(|c| !c.choice_due), "not again once Claude Code runs");
}

/// A reply links a file a shell command made after the chat started: git is asked for the files again as the command ends.
#[test]
fn a_file_a_command_made_is_a_link_in_the_reply() {
    host::testing::answer(|method, params| {
        Ok(match (method, params["args"][0].as_str()) {
            ("exec", Some("ls-files")) => json!({ "code": 0, "stdout": "design/rail.html\0", "stderr": "" }),
            ("exec", Some(_)) => json!({ "code": 0, "stdout": "", "stderr": "" }),
            _ => Value::Null,
        })
    });
    let run = with(|c| {
        c.session = crate::session::Session::default();
        c.cwd = "/shop".into();
        c.files = crate::mentions::Files::from_git("src/cart.rs\0");
        c.run
    });
    let line = |kind: &str, block: Value| json!({ "type": kind, "message": { "role": kind, "content": [block] } });
    super::hear(run, &line("assistant", json!({ "type": "tool_use", "id": "b1", "name": "Bash", "input": { "command": "cat > design/rail.html" } })));
    super::hear(run, &line("user", json!({ "type": "tool_result", "tool_use_id": "b1", "content": "" })));
    wings_plugin::task::block_on(async {});
    let reply = with(|c| wings_plugin::ui::tree_json(crate::edits_view::prose("Open `design/rail.html`.", c)).to_string());
    assert!(reply.contains("\"href\":\"/shop/design/rail.html\""), "{reply}");
}

/// The page's button that reads `label`.
fn find(node: &Value, label: &str) -> Option<Value> {
    if node["type"] == "Button" && node["children"].as_array().is_some_and(|children| children.iter().any(|child| child["type"] == "#text" && child["text"] == label)) {
        return Some(node.clone());
    }
    node["children"].as_array()?.iter().find_map(|child| find(child, label))
}

/// Clicks the page's button that reads `label`.
fn click(label: &str) {
    let (tree, handlers) = with(|c| wings_plugin::ui::export(vec![crate::view::chat_page(c)]));
    let clicked = find(&tree[0], label).unwrap_or_else(|| panic!("{label} in {tree}"));
    assert!(handlers.call(clicked["props"]["onClick"].as_str().unwrap(), &json!({})), "{label}");
}

/// A page that takes over a Claude Code that waits on a command to allow and a question, from the note the page before
/// kept or from the lines alone, draws both cards, and each answered sends its answer and closes its request.
#[test]
fn a_chat_reopened_while_a_permission_and_a_question_wait_draws_both_and_answers_each() {
    use crate::reattach::{Note, Track, rebuild};
    let printed = [
        json!({ "type": "system", "subtype": "init", "session_id": "s1", "model": "claude-opus-5-5" }),
        json!({ "type": "user", "isReplay": true, "uuid": "u1", "message": { "role": "user", "content": "Clean up" }, "parent_tool_use_id": null }),
        json!({ "type": "system", "subtype": "status", "status": "requesting" }),
        json!({ "type": "control_request", "request_id": "r1", "request": { "subtype": "can_use_tool", "tool_name": "Bash", "input": { "command": "rm -rf dist" } } }),
        json!({ "type": "control_request", "request_id": "r2", "request": { "subtype": "can_use_tool", "tool_name": "AskUserQuestion",
            "input": { "questions": [{ "question": "Which?", "multiSelect": false, "options": [{ "label": "A" }, { "label": "B" }] }] } } }),
    ];
    for noted in [true, false] {
        let mut before = crate::session::Session::default();
        let (mut track, mut note) = (Track::default(), Value::Null);
        for line in &printed {
            before.hear(line);
            if let Some((said, _)) = track.heard(&mut before, line) {
                note = said;
            }
        }
        let mut after = crate::session::Session::default();
        let kept = if noted { Note::read(&note) } else { None };
        rebuild(&mut after, &[], kept.as_ref(), &printed, false);
        let calls = recording();
        with(|c| {
            c.session = after;
            c.drafts.clear();
        });
        let shown = with(|c| wings_plugin::ui::tree_json(crate::view::chat_page(c)).to_string());
        assert!(shown.contains("Claude wants to run a command") && shown.contains("Which?"), "noted {noted}: both cards: {shown}");
        click("Allow");
        assert!(written(&calls).join("").contains("\"behavior\":\"allow\""), "noted {noted}");
        assert_eq!(with(|c| c.session.conversation.requests.iter().map(|request| request.id.clone()).collect::<Vec<_>>()), ["r2"]);
        with(|c| c.drafts.entry("r2".into()).or_default().toggle(0, 0, false));
        click("Submit");
        assert!(written(&calls).join("").contains("\"answers\":{\"Which?\":\"A\"}"), "noted {noted}");
        assert!(with(|c| c.session.conversation.requests.is_empty()), "noted {noted}");
    }
    with(|c| (c.session = crate::session::Session::default(), c.drafts.clear()));
}

/// The call waits for the chat's word, so it goes as the line is heard, once, and Claude Code stops asking when the call has run.
#[test]
fn a_call_you_allowed_is_let_through_as_claude_code_asks_about_it() {
    let calls = recording();
    host::testing::set_now(5_000.0);
    let run = with(|c| {
        c.session = crate::session::Session::default();
        c.run
    });
    let push = |id: &str| json!({ "type": "assistant", "parent_tool_use_id": null, "message": { "content": [{ "type": "tool_use", "id": id, "name": "Bash", "input": { "command": "git push | cat" } }] } });
    super::hear(run, &push("t1"));
    super::hear(run, &json!({ "type": "system", "subtype": "permission_denied", "tool_name": "Bash", "tool_use_id": "t1", "decision_reason_type": "classifier", "decision_reason": "No" }));
    super::write(|c, n| crate::pass::approve(&mut c.session, 0, false, 5_000, n).map(|approved| approved.lines));
    let sent = || written(&calls).join("");
    assert_eq!((sent().matches("wings-pass").count(), sent().matches("permissionDecision").count()), (1, 0));
    super::hear(run, &push("t2"));
    super::hear(run, &json!({ "type": "control_request", "request_id": "q1", "request": { "subtype": "hook_callback", "callback_id": crate::pass::CALLBACK, "input": { "tool_name": "Bash", "tool_use_id": "t2", "tool_input": { "command": "git push | cat" } } } }));
    assert_eq!(sent().matches(r#""permissionDecision":"allow""#).count(), 1);
    assert!(!sent().contains(r#""hooks":{}"#), "it hasn't run yet");
    super::hear(run, &json!({ "type": "user", "parent_tool_use_id": null, "message": { "content": [{ "type": "tool_result", "tool_use_id": "t2", "content": "ok" }] } }));
    super::hear(run, &json!({ "type": "system", "subtype": "status", "status": "requesting" }));
    assert_eq!((sent().matches(r#""permissionDecision":"allow""#).count(), sent().matches(r#""hooks":{}"#).count()), (1, 1));
    host::testing::set_now(0.0);
    with(|c| c.session = crate::session::Session::default());
}

/// Each option of each request card, clicked, sends Claude Code what it sent when the cards drew from the session, and
/// closes the request in the conversation the cards draw from.
#[test]
fn each_option_of_a_request_card_sends_its_answer_and_closes_the_request() {
    let rules = json!([{ "type": "addRules", "rules": [{ "toolName": "Bash" }], "behavior": "allow", "destination": "session" }]);
    let ask = |tool: &str, input: Value| json!({ "type": "control_request", "request_id": "r1", "request": { "subtype": "can_use_tool", "tool_name": tool, "input": input, "permission_suggestions": rules } });
    let form = json!({ "type": "control_request", "request_id": "r1", "request": { "subtype": "elicitation", "mcp_server_name": "shop", "message": "Pick one.", "mode": "form",
        "requested_schema": { "type": "object", "properties": { "flavour": { "type": "string", "title": "Flavour" } } } } });
    let question = json!({ "questions": [{ "question": "Which?", "multiSelect": false, "options": [{ "label": "A" }, { "label": "B" }] }] });
    let plan = json!({ "plan": "## Plan" });
    let cases: Vec<(Value, &str, &[&str])> = vec![
        (ask("Bash", json!({ "command": "ls" })), "Allow", &["\"behavior\":\"allow\"", "\"updatedInput\":{\"command\":\"ls\"}"]),
        (ask("Bash", json!({ "command": "ls" })), "Always allow", &["\"behavior\":\"allow\"", "\"updatedPermissions\":[{"]),
        (ask("Bash", json!({ "command": "ls" })), "Don't allow", &["\"behavior\":\"deny\"", "The user said no to this in the chat."]),
        (ask("AskUserQuestion", question.clone()), "Submit", &["\"behavior\":\"allow\"", "\"answers\":{\"Which?\":\"B\"}"]),
        (ask("AskUserQuestion", question), "Skip", &["\"behavior\":\"deny\"", "skipped these questions"]),
        (ask("ExitPlanMode", plan.clone()), "Approve and auto-accept edits", &["\"behavior\":\"allow\"", "\"mode\":\"acceptEdits\""]),
        (ask("ExitPlanMode", plan.clone()), "Approve", &["\"behavior\":\"allow\"", "\"mode\":\"default\""]),
        (ask("ExitPlanMode", plan), "Keep planning", &["\"behavior\":\"deny\"", "keep planning"]),
        (form.clone(), "Submit", &["\"action\":\"accept\"", "\"content\":{\"flavour\":\"mint\"}"]),
        (form.clone(), "Decline", &["\"action\":\"decline\""]),
        (form, "Cancel", &["\"action\":\"cancel\""]),
    ];
    for (line, label, sends) in cases {
        let calls = recording();
        with(|c| {
            c.session = crate::session::Session::default();
            c.drafts.clear();
            // A form shows at the foot of a conversation that has begun.
            c.session.take_in(&json!({ "type": "user", "message": { "role": "user", "content": "Go on" } }));
            c.session.take_in(&line);
            // An answer picked and a field filled, where the card needs one before it sends.
            c.drafts.entry("r1".into()).or_default().toggle(0, 1, false);
            c.session.edit_elicitation("r1", "flavour", "mint".into());
        });
        assert_eq!(with(|c| c.session.conversation.requests.len()), 1, "{label}");
        click(label);
        let sent = written(&calls).join("");
        for said in sends {
            assert!(sent.contains(said), "{label} sends {said}: {sent}");
        }
        assert!(with(|c| c.session.conversation.requests.is_empty()), "{label} closes the request");
    }
    with(|c| (c.session = crate::session::Session::default(), c.drafts.clear()));
}

/// Once git shows nothing uncommitted in the repo, the chat has no changes to show: no Changes button, no panel row.
#[test]
fn a_repo_with_nothing_uncommitted_leaves_no_changes() {
    wings_plugin::git::forget_repo_roots();
    host::testing::answer(|method, params| {
        let args: Vec<&str> = params["args"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        Ok(match (method, args.first()) {
            ("exec", Some(&"rev-parse")) if args.contains(&"--show-toplevel") => json!({ "code": 0, "stdout": "/work/shop\n", "stderr": "" }),
            ("exec", Some(&"rev-parse")) => json!({ "code": 0, "stdout": "main\n", "stderr": "" }),
            // Nothing differs from the last commit, and nothing is new.
            ("exec", Some(_)) => json!({ "code": 0, "stdout": "", "stderr": "" }),
            _ => Value::Null,
        })
    });
    let run = running(false);
    let edit = json!({ "tool_use_result": { "filePath": "/work/shop/src/cart.ts", "structuredPatch": [{ "oldStart": 1, "oldLines": 0, "newStart": 1, "newLines": 1, "lines": ["+a"] }] } });
    with(|c| c.session.edits.heard(&edit, 1));
    assert!(with(|c| super::changes(c).is_some()), "the session's edit counts until git answers");
    super::load_git(run, "/work/shop".into());
    wings_plugin::task::block_on(async {});
    assert!(with(|c| super::changes(c).is_none()), "committed, so nothing to show");
}

const HOME: &str = "/home/u/Wings Projects/Shop";

fn shop(repos: &[&str]) -> Value {
    json!([{ "id": HOME, "name": "Shop", "path": HOME, "home": { "repos": repos } }])
}

/// Wings listing the home `Shop` with `repos`, and a tab that saved `saved`.
fn wings_with_home(repos: &[&str], saved: Value) -> Rc<RefCell<Vec<(String, Value)>>> {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let kept = calls.clone();
    let projects = shop(repos);
    host::testing::answer(move |method, params| {
        kept.borrow_mut().push((method.to_owned(), params.clone()));
        if let Some(answer) = crate::link::testing::answer(method, params) {
            return Ok(answer);
        }
        Ok(match method {
            "tabState" => saved.clone(),
            "projects" => projects.clone(),
            _ => Value::Null,
        })
    });
    calls
}

fn flags(calls: &Rc<RefCell<Vec<(String, Value)>>>, start: usize) -> Vec<Value> {
    spawns(calls)[start]["flags"].as_array().unwrap().clone()
}

#[test]
fn a_project_coordinator_runs_claude_code_in_its_home_with_one_add_dir_per_repo_and_keeps_its_home() {
    let repos = ["/work/shop-web", "/work/shop-api"];
    let saved = json!({ "agentProvider": "antigravity" });
    let calls = wings_with_home(&repos, saved.clone());
    wings_plugin::task::block_on(super::open_with(json!({ "cwd": HOME, "home": HOME }), saved));
    assert_eq!(with(|c| (c.cwd.clone(), c.provider.clone(), c.dirs.is_empty())), (HOME.to_owned(), None, true));
    assert_eq!(flags(&calls, 0), [json!("--add-dir=/work/shop-web"), json!("--add-dir=/work/shop-api")]);
    assert_eq!(asked(&calls, "setTabState").last().unwrap()["state"]["home"], HOME);
    // A chat that isn't one has none of them.
    let calls = wings_with_home(&repos, json!({}));
    wings_plugin::task::block_on(super::open_with(json!({ "cwd": "/work/shop-web" }), json!({})));
    assert!(flags(&calls, 0).is_empty());
}

#[test]
fn a_coordinator_starts_again_with_the_new_repos_once_no_turn_runs_and_keeps_going_when_its_home_goes() {
    let calls = wings_with_home(&["/work/shop-web"], json!({}));
    wings_plugin::task::block_on(super::open_with(json!({ "cwd": HOME, "home": HOME }), json!({})));
    with(|c| {
        c.state = State::Running;
        c.session.id = Some("s1".into());
        c.session.working = true;
    });
    let change = |repos: &[&str]| host::testing::deliver("projects", 0, &shop(repos));
    change(&["/work/shop-web", "/work/shop-api"]);
    assert_eq!(spawns(&calls).len(), 1, "not mid-turn");
    with(|c| c.session.working = false);
    crate::coordinator::apply();
    wings_plugin::task::block_on(async {});
    assert_eq!(flags(&calls, 1), [json!("--resume=s1"), json!("--add-dir=/work/shop-web"), json!("--add-dir=/work/shop-api")]);
    // The same repos again, and a home that is gone, start nothing.
    with(|c| c.state = State::Running);
    change(&["/work/shop-web", "/work/shop-api"]);
    host::testing::deliver("projects", 0, &json!([]));
    assert_eq!(spawns(&calls).len(), 2);
}

/// Enter while the agent starts did nothing: the message now stays in the box and goes by itself once the agent runs.
#[test]
fn a_message_sent_while_the_agent_starts_goes_once_it_runs_unless_it_is_edited() {
    let calls = std::rc::Rc::new(std::cell::RefCell::new(Vec::<(String, Value)>::new()));
    let kept = calls.clone();
    host::testing::answer(move |method, params| {
        kept.borrow_mut().push((method.to_owned(), params.clone()));
        Ok(crate::link::testing::answer(method, params).unwrap_or(Value::Null))
    });
    let starting = |draft: &str| {
        with(|c| {
            (c.input, c.state, c.session) = (None, State::Starting, crate::session::Session::default());
            c.draft = draft.into();
        });
        super::send();
    };
    let runs = || {
        let run = with(|c| c.run);
        wings_plugin::task::spawn(super::follow(run, crate::link::testing::input(), std::future::pending()));
        wings_plugin::task::block_on(async {});
        crate::link::testing::writes(&calls.borrow()).concat()
    };
    starting("Fix the totals");
    assert!(with(|c| c.send_due && c.draft == "Fix the totals"));
    assert!(super::typed("Fix the totals and"), "the page draws again without the note");
    assert!(!runs().contains("Fix the totals"), "an edited message waits for Enter");
    starting("Fix the totals");
    assert!(runs().contains("Fix the totals"));
    assert!(with(|c| !c.send_due && c.draft.is_empty()));
    // One held for a start that failed stays in the box.
    starting("Fix the totals");
    with(|c| {
        c.state = State::Failed("no".into());
        super::begin(c);
        assert!(!c.send_due && c.draft == "Fix the totals");
    });
}

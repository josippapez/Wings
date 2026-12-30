use super::*;
use crate::session::{Item, Report};

/// Where what the page shows of the conversation starts and ends, as items.
fn shows(c: &Chat) -> (usize, usize) {
    let end = end_of(c);
    let walk = c.session.walk();
    let (window, _) = window(c, &walk, end, walk.back(end, c.shown));
    (window.last().map_or(end, |block| block.start), end)
}

/// A session that heard Claude Code ask to run `tool` with `input` as the request `r1`, with what else the request says.
fn asked(tool: &str, input: serde_json::Value, extra: serde_json::Value) -> Session {
    let mut request = serde_json::json!({ "subtype": "can_use_tool", "tool_name": tool, "input": input });
    request.as_object_mut().unwrap().extend(extra.as_object().cloned().unwrap_or_default());
    let mut session = Session::default();
    session.hear(&serde_json::json!({ "type": "control_request", "request_id": "r1", "request": request }));
    session
}

/// The permission card of the request `asked` opened, as the page draws it.
fn permission_card(session: &Session) -> String {
    let Some(crate::session::Item::Ask(ask)) = session.items.first() else { panic!("{:?}", session.items) };
    chat::with(|c| wings_plugin::ui::tree_json(permission_node(&session.conversation.requests[0], ask, &Draft::default(), c)).to_string())
}

#[test]
fn a_card_waiting_on_you_is_drawn_at_the_end_of_its_turn() {
    let mut session = asked("Bash", serde_json::json!({ "command": "make release" }), serde_json::json!({}));
    session.insert_row(0, Item::User("Ship it".into()));
    // A row the turn adds after the card: the card still comes last, as it does when nothing follows it.
    session.say(Item::Notice("The build cache was cleared".into()));
    let page = chat::with(|c| {
        c.session = session;
        wings_plugin::ui::tree_json(chat_page(c)).to_string()
    });
    let (notice, card) = (page.find("The build cache was cleared").expect("the notice"), page.find("make release").expect("the card"));
    assert!(notice < card, "the card is after the turn's rows: {page}");
}

#[test]
fn a_permission_card_for_a_long_write_is_read_whole_and_can_be_allowed() {
    let content = "let x = 1;\n".repeat(3_000);
    let session = asked("Write", serde_json::json!({ "file_path": "/a/b.rs", "content": content }), serde_json::json!({}));
    let Some(crate::session::Item::Ask(ask)) = session.items.first() else { panic!("{:?}", session.items) };
    assert!(ask.detail.len() > 30_000 && !ask.cut_short, "36,000 characters are kept whole");
    let drawn = permission_card(&session);
    assert!(drawn.contains("\"Code\""), "a long detail is one code node");
    assert!(!drawn.contains("too long to show"), "{}", &drawn[..300]);
    assert!(!drawn.contains("\"disabled\":true"));
}

/// Always allow has a key where Claude Code offers the rule, a caution reason is a warning, and a plain one is not.
#[test]
fn a_permission_card_has_a_key_for_always_allow_and_warns_on_a_caution() {
    let drawn = |request: serde_json::Value| permission_card(&asked("Bash", serde_json::json!({ "command": "rm -rf $(pwd)" }), request));
    let rules = serde_json::json!([{ "type": "addRules", "rules": [{ "toolName": "Bash" }], "behavior": "allow", "destination": "session" }]);
    let offered = drawn(serde_json::json!({ "permission_suggestions": rules, "decision_reason": "Runs a nested command", "decision_reason_type": "safetyCheck" }));
    assert_eq!(offered.matches("\"shortcut\":\"cmd-shift-enter\"").count(), 1, "{offered}");
    // Always allow is a row of the menu on Allow's chevron, and Don't allow and Allow are the buttons.
    assert!(offered.contains("\"text\":\"Always allow\"") && offered.contains("Don't allow") && offered.contains("\"text\":\"Allow\""), "{offered}");
    // The card's own edge is always warm, its dot too; the caution's text is warm as well.
    assert!(offered.matches("\"tone\":\"warn\"").count() == 3 && offered.contains("Runs a nested command"), "{offered}");
    let once = drawn(serde_json::json!({ "decision_reason": "Not allowed yet" }));
    assert!(!once.contains("shortcut") && !once.contains("Always allow") && once.matches("\"tone\":\"warn\"").count() == 2, "{once}");
}

/// A browser tab in the pane takes all the page leaves the conversation, so it grows when the sidebar hides, and keeps its
/// own width: dragging it leaves the other panes' width alone, and it can be dragged wider than the other panes.
#[test]
fn a_browser_tab_in_the_pane_fills_the_page_and_keeps_its_own_width() {
    use crate::pane::{self, Pane};
    chat::with(|c| {
        (c.pane, c.pane_width, c.tab_width) = (Some(Pane::Tab(7)), None, None);
        c.opened = vec![crate::browsing::Opened { id: 7, plugin: "browser".into(), title: "Page".into(), own: false, ..Default::default() }];
    });
    assert_eq!(chat::with(|c| pane::width_of(c)), pane::FULL);
    pane::resized(1400);
    assert_eq!(chat::with(|c| pane::width_of(c)), 1400);
    pane::resized(700);
    assert_eq!(chat::with(|c| (pane::width_of(c), c.pane_width)), (700, None));
    chat::with(|c| c.pane = Some(Pane::Blocked));
    assert_eq!(chat::with(|c| c.tab_width), Some(700));
    chat::with(|c| {
        (c.pane, c.pane_width, c.tab_width) = (None, None, None);
        c.opened.clear();
    });
}

/// The card counts how long it has waited from when it was asked, and Allow with its menu is one split button.
#[test]
fn a_permission_card_counts_its_wait_and_joins_allow_to_its_menu() {
    let mut session = Session::default();
    session.now = 1_800_000_000_000;
    let rules = serde_json::json!([{ "type": "addRules", "rules": [{ "toolName": "Bash" }], "behavior": "allow", "destination": "session" }]);
    session.hear(&serde_json::json!({ "type": "control_request", "request_id": "r1", "request": { "subtype": "can_use_tool", "tool_name": "Bash", "input": { "command": "ls" }, "permission_suggestions": rules } }));
    let drawn = permission_card(&session);
    assert!(drawn.contains("\"since\":1800000000000") && drawn.contains("\"text\":\"Waiting\""), "{drawn}");
    assert!(drawn.contains("\"join\":\"start\"") && drawn.contains("\"join\":\"end\"") && drawn.contains("More ways to allow"), "{drawn}");
}

/// Code in your message and in Claude's question shows as code, where it was plain text before.
#[test]
fn code_in_your_message_and_in_a_question_is_drawn_as_code() {
    let said = "Run `make check` first:\n```sh\nls -la\n```";
    let bubble = chat::with(|c| wings_plugin::ui::tree_json(item_node(0, Row::Message { said, pictures: &[] }, c, true).unwrap()).to_string());
    assert!(bubble.contains("\"mono\":true") && bubble.contains("\"Code\"") && bubble.contains("ls -la"), "{bubble}");
    let input = serde_json::json!({ "questions": [{ "question": "Use `dayjs`?", "options": [{ "label": "`dayjs`", "description": "Smaller than `moment`" }] }] });
    let session = asked("AskUserQuestion", input, serde_json::json!({}));
    let card = wings_plugin::ui::tree_json(questions_node(&session.conversation.requests[0], &Draft::default(), "Claude")).to_string();
    assert_eq!(card.matches("\"mono\":true").count(), 3, "{card}");
}

#[test]
fn a_question_shows_the_preview_of_the_option_clicked_and_a_notes_field() {
    let input = serde_json::json!({ "questions": [{ "question": "Which layout?", "options": [{ "label": "Sidebar", "preview": "SIDEPREVIEW" }, { "label": "Top", "preview": "TOPPREVIEW" }] }] });
    let session = asked("AskUserQuestion", input, serde_json::json!({}));
    let shown = |draft: &Draft| wings_plugin::ui::tree_json(questions_node(&session.conversation.requests[0], draft, "Claude")).to_string();
    let mut draft = Draft::default();
    let first = shown(&draft);
    assert!(first.contains("SIDEPREVIEW") && !first.contains("TOPPREVIEW") && first.contains("Notes"), "{first}");
    draft.toggle(0, 1, false);
    let second = shown(&draft);
    assert!(second.contains("TOPPREVIEW") && !second.contains("SIDEPREVIEW"), "{second}");
}

#[test]
fn several_questions_are_asked_one_at_a_time() {
    let input = serde_json::json!({ "questions": [
        { "question": "Which library?", "options": [{ "label": "dayjs" }, { "label": "date-fns" }] },
        { "question": "Which formats?", "multiSelect": true, "options": [{ "label": "ISO" }] },
    ] });
    let session = asked("AskUserQuestion", input, serde_json::json!({}));
    let shown = |draft: &Draft| wings_plugin::ui::tree_json(questions_node(&session.conversation.requests[0], draft, "Claude")).to_string();
    let mut draft = Draft::default();
    let first = shown(&draft);
    assert!(first.contains("1 of 2") && first.contains("Which library?") && !first.contains("Which formats?") && first.contains("Next"));
    draft.toggle(0, 1, false);
    assert!(draft.has_answer(0) && !draft.has_answer(1));
    draft.step = 1;
    let second = shown(&draft);
    assert!(second.contains("2 of 2") && second.contains("Which formats?") && !second.contains("Which library?") && second.contains("Back") && second.contains("Submit"));
    let one = asked("AskUserQuestion", serde_json::json!({ "questions": [{ "question": "Which library?", "options": [{ "label": "dayjs" }] }] }), serde_json::json!({}));
    let alone = wings_plugin::ui::tree_json(questions_node(&one.conversation.requests[0], &Draft::default(), "Claude")).to_string();
    assert!(alone.contains("Claude has a question") && !alone.contains("Next"));
}

#[test]
fn a_call_cut_off_by_a_restart_shows_interrupted_with_no_spinner_and_no_background_button() {
    chat::with(|c| {
        c.state = State::Running;
        c.session = Session::default();
        c.session.working = true;
        c.session.hear(&serde_json::json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "id": "b1", "name": "Bash", "input": { "command": "rg -c x f" } }] } }));
        c.session.stop_replayed();
        c.session.hear(&serde_json::json!({ "type": "user", "message": { "role": "user", "content": "what is the status?" } }));
    });
    let tree = chat::with(|c| match c.session.items.first() {
        Some(Item::Tool(tool)) => wings_plugin::ui::tree_json(step(tool, false, c)).to_string(),
        other => panic!("{other:?}"),
    });
    assert!(!tree.contains("Spinner") && !tree.contains("Run in background"), "{tree}");
    assert!(tree.contains("Stopped when Claude Code restarted"), "{tree}");
    chat::with(|c| {
        let Some(Item::Tool(tool)) = c.session.items.first() else { panic!() };
        assert_eq!(describe(&[tool], &c.session), "Ran 1 command");
        c.session = Session::default();
    });
}

#[test]
fn a_fold_of_calls_still_running_says_running_not_ran() {
    let done = call("a", "Bash", Detail::Plain, "ok");
    let mut pending = call("b", "Bash", Detail::Plain, "");
    pending.output = None;
    let session = Session::default();
    assert_eq!(describe(&[&done], &session), "Ran 1 command");
    assert_eq!(describe(&[&pending], &session), "Running 1 command");
    // The total first, then how many of them run: "Ran 1 command · 1 running" read as two counts that disagree.
    assert_eq!(describe(&[&done, &pending], &session), "2 commands · 1 running");
    assert_eq!(describe(&[&pending, &pending], &session), "Running 2 commands");
}

#[test]
fn a_queued_plugin_command_says_it_runs_when_claude_finishes_and_a_message_does_not() {
    let shown = |texts: &[&str]| {
        chat::with(|c| {
            c.session.queued.clear();
            c.session.commands = crate::session::Session::default().commands;
            c.session.commands.push(crate::session::SlashCommand { name: "toolbox:lint".into(), plugin: true, ..Default::default() });
            for (n, text) in texts.iter().enumerate() {
                c.session.queue(text, Vec::new(), 1, n as u32 + 1);
            }
            let shown = wings_plugin::ui::tree_json(queued(c).unwrap()).to_string();
            c.session.queued.clear();
            shown
        })
    };
    let command = shown(&["/toolbox:lint src"]);
    assert!(command.contains(HELD_NOTE) && !command.contains("Claude reads"), "{command}");
    assert!(!command.contains("Send now"), "a plugin's command has no Send now: {command}");
    let message = shown(&["and lint"]);
    assert!(!message.contains(HELD_NOTE) && message.contains("Claude reads it"));
    assert!(message.contains("Send now"));
    let both = shown(&["/toolbox:lint", "and lint"]);
    assert_eq!(both.matches(HELD_NOTE).count(), 1);
    assert_eq!(both.matches("Send now").count(), 1);
    assert!(both.contains("Claude reads it after"));
}

#[test]
fn a_message_on_its_way_says_so_in_place_of_send_now() {
    let shown = chat::with(|c| {
        c.session.queued.clear();
        c.session.queue("and lint", Vec::new(), 1, 1);
        c.session.send_now(&c.session.queued[0].uuid.clone(), 2, 2).unwrap();
        let shown = wings_plugin::ui::tree_json(queued(c).unwrap()).to_string();
        c.session.queued.clear();
        shown
    });
    assert!(shown.contains("Sending now") && shown.contains("Remove"), "{shown}");
    assert!(!shown.contains("Send now") && !shown.contains("after its current step"), "{shown}");
}

#[test]
fn a_huge_queued_message_has_a_short_tooltip_and_a_short_one_keeps_its_own() {
    let paste = "pasted line of a big log\n".repeat(1000);
    let tip = queued_tip(&paste);
    assert!(tip.chars().count() <= QUEUED_TIP + 1 && tip.ends_with('…'), "{}", tip.len());
    assert_eq!(queued_tip("and lint"), "and lint");
    let shown = chat::with(|c| {
        c.session.queued.clear();
        c.session.queue(&paste, Vec::new(), 1, 1);
        let shown = wings_plugin::ui::tree_json(queued(c).unwrap()).to_string();
        c.session.queued.clear();
        shown
    });
    assert!(!shown.contains(&format!("\"title\":\"{}", paste.replace('\n', "\\n"))), "the whole paste is the tooltip");
}

#[test]
fn the_queue_card_says_it_for_one_message_and_them_for_several() {
    assert_eq!(queued_note(1, "Claude"), "Claude reads it after its current step");
    assert_eq!(queued_note(2, "Claude"), "Claude reads them after its current step");
}

#[test]
fn up_with_messages_queued_brings_them_all_back_into_the_box_and_empties_the_queue() {
    chat::with(|c| {
        c.draft.clear();
        c.images.clear();
        c.session.queued.clear();
        c.session.queue("and lint", Vec::new(), 1, 1);
        c.session.queue("then deploy", vec![("image/png".into(), "AAAA".into())], 1, 2);
    });
    assert!(chat::take_queued());
    chat::with(|c| {
        assert_eq!(c.draft, "and lint\n\nthen deploy");
        assert_eq!(c.images, vec![("image/png".to_owned(), "AAAA".to_owned())]);
        assert!(c.session.queued.is_empty());
    });
    // Nothing waits any more: Up recalls a prompt, as it did.
    assert!(!chat::take_queued());
    // What was in the box stays, after the queued ones.
    chat::with(|c| {
        c.draft = "half a thought".into();
        c.session.queue("one more", Vec::new(), 1, 3);
    });
    assert!(chat::take_queued());
    assert_eq!(chat::with(|c| c.draft.clone()), "one more\n\nhalf a thought");
}

#[test]
fn a_session_too_long_for_the_page_moves_along_as_you_scroll_so_all_of_it_can_be_read() {
    chat::with(|c| {
        c.session.set_rows((0..1_500).flat_map(|n| [Item::User(format!("Prompt {n}")), Item::Text(format!("Answer {n}"))]).collect());
        c.shown = PAGE;
        c.until = None;
    });
    // Up to the very first message: older items come in, and once the page is full the newest go to make room, while
    // what was at the top stays.
    let mut steps = 0;
    while let (first, _) = chat::with(|c| shows(c))
        && first > 0
    {
        chat::with(show_older);
        let (next, end) = chat::with(|c| shows(c));
        assert!(next < first && first < end, "{first} → {next}..{end}");
        assert!(chat::with(|c| chat_page(c).count()) <= 5_000, "the page stays within what Wings draws");
        steps += 1;
        assert!(steps < 200);
    }
    assert!(chat::with(|c| c.until.is_some()), "the newest no longer show");
    // Back down to the newest: newer items come in and the oldest go, while what was at the end stays.
    while chat::with(|c| c.until.is_some()) {
        let (_, end) = chat::with(|c| shows(c));
        chat::with(show_newer);
        let (first, next) = chat::with(|c| shows(c));
        assert!(first < end && end < next, "{end} → {first}..{next}");
        steps += 1;
        assert!(steps < 400);
    }
    assert_eq!(chat::with(|c| shows(c)).1, 3_000);
    // And "Jump to the latest" goes straight back from anywhere.
    chat::with(show_older);
    chat::with(|c| c.until = Some(10));
    chat::with(show_latest);
    assert_eq!(chat::with(|c| (c.until, shows(c).1)), (None, 3_000));
}

/// "Jump to the latest" is a round arrow floating over the foot of the conversation, shown only while you read an older part.
#[test]
fn the_jump_to_latest_arrow_floats_while_reading_an_older_part() {
    chat::with(|c| c.until = None);
    assert!(!chat::with(|c| page_text(c)).contains("Jump to the latest"));
    chat::with(|c| c.until = Some(10));
    let page = chat::with(|c| page_text(c));
    assert!(page.contains("\"floatBottom\":true") && page.contains("Jump to the latest"));
    chat::with(show_latest);
}

/// Wings says when the conversation leaves its end (`onFollow`), and the arrow shows for any scroll up, not only on an
/// older part of a long session.
#[test]
fn the_jump_to_latest_arrow_shows_on_any_scroll_up() {
    // The conversation's `onFollow` handler, as Wings calls it with where the view is.
    fn follow(following: bool) {
        fn find(node: &serde_json::Value) -> Option<String> {
            node["props"]["onFollow"].as_str().map(str::to_owned).or_else(|| node["children"].as_array()?.iter().find_map(find))
        }
        let (tree, handlers) = chat::with(|c| wings_plugin::ui::export(vec![chat_page(c)]));
        let handler = find(&tree[0]).expect("the conversation reports when it leaves its end");
        assert!(handlers.call(&handler, &serde_json::json!({ "following": following })));
    }
    chat::with(|c| {
        (c.until, c.scrolled_up) = (None, false);
        c.session.set_rows(vec![Item::User("Fix the build".into()), Item::Text("Done.".into())]);
    });
    assert!(!chat::with(|c| page_text(c)).contains("Jump to the latest"));
    follow(false);
    assert!(chat::with(|c| page_text(c)).contains("Jump to the latest"));
    follow(true);
    assert!(!chat::with(|c| page_text(c)).contains("Jump to the latest"));
    // The arrow itself clears it too.
    follow(false);
    chat::with(show_latest);
    assert!(!chat::with(|c| c.scrolled_up) && !chat::with(|c| page_text(c)).contains("Jump to the latest"));
    chat::with(|c| c.session.items.clear());
}

/// A session that ran many subagents lists each in the side panel, which the page sends whole whatever the conversation
/// shows: the conversation's budget is what the rest of the page leaves under the 5,000 nodes Wings draws.
#[test]
fn a_long_session_with_many_subagents_stays_within_the_page_limit_as_you_scroll_up() {
    let agent = |n: usize| Item::Tool(crate::session::Tool { id: format!("a{n}"), name: "Agent".into(), summary: format!("Survey the callers of function {n}"), output: Some(("done".into(), false)), detail: crate::session::Detail::Plain, input: Default::default(), images: Vec::new() });
    chat::with(|c| {
        c.state = chat::State::Running;
        c.session.set_rows((0..400).flat_map(|n| [Item::User(format!("Prompt {n}")), agent(n), Item::Text(format!("Answer {n}"))]).collect());
        c.shown = PAGE;
        c.until = None;
    });
    let mut most = chat::with(|c| chat_page(c).count());
    for _ in 0..60 {
        chat::with(show_older);
        most = most.max(chat::with(|c| chat_page(c).count()));
    }
    assert!(most <= 4_800, "the page had {most} nodes, and Wings refuses one over 5,000");
    chat::with(|c| (c.session.items.clear(), c.until = None));
}

#[test]
fn a_suggestion_shows_again_once_the_box_is_emptied_and_goes_once_a_message_is_sent() {
    chat::with(|c| {
        c.state = chat::State::Running;
        c.draft.clear();
        c.images.clear();
        c.session.suggestion = Some("run the tests".into());
    });
    let shown = || chat::with(|c| chat::suggested(c).map(str::to_owned));
    // Typing your own message hides it, and deleting what you typed brings it back.
    chat::typed("no, ");
    assert_eq!(shown(), None);
    chat::typed("");
    assert_eq!(shown().as_deref(), Some("run the tests"));
    // Taken with Tab and edited, the same.
    chat::accept_suggestion();
    assert_eq!(chat::with(|c| c.draft.clone()), "run the tests");
    chat::typed("run the tes");
    chat::typed("");
    assert_eq!(shown().as_deref(), Some("run the tests"));
    // Sending a message answers it.
    chat::typed("commit it");
    chat::send();
    assert_eq!(chat::with(|c| c.session.suggestion.clone()), None);
    chat::with(|c| c.draft.clear());
}

#[test]
fn a_key_in_the_message_box_leaves_the_page_alone_unless_the_box_fills_or_empties_or_a_list_depends_on_it() {
    chat::with(|c| {
        c.state = chat::State::Running;
        c.draft.clear();
        c.session.suggestion = Some("run the tests".into());
    });
    // The first key fills the box: the suggestion goes and the send button turns on.
    assert!(chat::typed("h"));
    // Plain keys after that draw nothing the page doesn't already show.
    for said in ["he", "hel", "hello", "hello w", "hello  "] {
        assert!(!chat::typed(said), "{said:?}");
    }
    assert!(!chat::typed("hello world"), "a space ends no list");
    // A leading `/` lists commands, an `@` files and a `#` issues, and each key in such a word changes the list.
    assert!(chat::typed("/"));
    assert!(chat::typed("/he"));
    assert!(chat::typed("hello @sr"));
    assert!(chat::typed("hello @src"));
    assert!(chat::typed("see #1"));
    // Leaving one draws the list away.
    assert!(chat::typed("see "));
    // Emptying the box brings the suggestion back; a box of spaces turns the send button off.
    assert!(chat::typed(""));
    assert!(chat::typed("x"));
    assert!(chat::typed("  "));
    assert!(!chat::typed("   "));
    assert!(chat::typed("a"));
}

#[test]
fn the_header_keeps_to_icons_in_a_narrow_tab() {
    chat::with(|c| {
        c.narrow = None;
        assert_eq!(header_drops(c), 0);
        c.narrow = Some(true);
        assert_eq!(header_drops(c), 3);
        c.narrow = None;
    });
}

fn page_text(c: &Chat) -> String {
    wings_plugin::ui::tree_json(chat_page(c)).to_string()
}

/// A PushNotification's line says what became of the push, and a Skill an MCP server served says so.
#[test]
fn a_notification_says_whether_it_was_pushed_and_a_skill_from_an_mcp_server_says_so() {
    let tool = |id: &str, name: &str, output: &str| crate::session::Tool { id: id.into(), name: name.into(), summary: String::new(), output: Some((output.into(), false)), detail: crate::session::Detail::Plain, input: Default::default(), images: Vec::new() };
    let shown = |node: Option<Node>| node.map(|node| wings_plugin::ui::tree_json(node).to_string());
    chat::with(|c| {
        c.session = crate::session::Session::default();
        c.session.mcp_skills.insert("s1".into());
        let said = [
            ("Terminal notification sent. Mobile push requested.", Some("Push requested")),
            ("Mobile push requested.", Some("Push requested")),
            ("Mobile push not sent (Remote Control inactive).", Some("Not pushed: Remote Control is off")),
            ("Push not sent \u{2014} mobile push is disabled in /config.", Some("Not pushed: turned off in /config")),
            ("Not sent \u{2014} this terminal is active, so your output here already reaches the user.", None),
        ];
        for (output, expected) in said {
            let drawn = shown(call_note(&tool("p", "PushNotification", output), c));
            assert_eq!(drawn.is_some(), expected.is_some(), "{output}");
            if let (Some(drawn), Some(expected)) = (drawn, expected) {
                assert!(drawn.contains(expected), "{drawn}");
            }
        }
        assert!(shown(call_note(&tool("s1", "Skill", "Launching skill: docs"), c)).is_some_and(|drawn| drawn.contains("MCP")));
        assert!(call_note(&tool("s2", "Skill", "Launching skill: docs"), c).is_none());
        assert!(call_note(&tool("s1", "Bash", "Mobile push requested."), c).is_none());
    });
}

#[test]
fn polish_shell_command_uses_one_bash_row_without_a_zero_exit_code() {
    chat::with(|c| {
        c.state = State::Running;
        c.session = crate::session::Session::default();
        let row = |text: &str| serde_json::json!({ "type": "user", "message": { "role": "user", "content": text }, "parent_tool_use_id": null, "uuid": "u", "isReplay": true });
        c.session.hear(&row("<bash-input>echo hi</bash-input>"));
        c.session.hear(&row("<bash-stdout>hi</bash-stdout><bash-stderr></bash-stderr><bash-exit-code>0</bash-exit-code>"));
        let shown = wings_plugin::ui::tree_json(chat_page(c));
        fn command_nodes<'a>(node: &'a serde_json::Value, command: &str, found: &mut Vec<&'a serde_json::Value>) {
            if node["type"] == "Text" && node["children"].as_array().is_some_and(|children| children.iter().any(|child| child["text"] == command)) {
                found.push(node);
            }
            for child in node["children"].as_array().into_iter().flatten() {
                command_nodes(child, command, found);
            }
        }
        let mut commands = Vec::new();
        command_nodes(&shown, "$ echo hi", &mut commands);
        // The row, and its input again in the fold once it opens, as a Bash call's does.
        assert!(!commands.is_empty(), "{shown}");
        assert_eq!(commands[0]["props"]["mono"], true, "{shown}");
        let shown = shown.to_string();
        assert!(!shown.contains("Ran echo hi") && !shown.contains("Shell output"), "{shown}");
        assert!(!shown.contains("exit 0"), "{shown}");
    });
}

#[test]
fn polish_shell_failed_command_shows_its_folded_streams_and_exit_code() {
    chat::with(|c| {
        c.state = State::Running;
        c.session = crate::session::Session::default();
        let row = |text: &str| serde_json::json!({ "type": "user", "message": { "role": "user", "content": text }, "parent_tool_use_id": null, "uuid": "u", "isReplay": true });
        c.session.hear(&row("<bash-input>sh -c 'exit 7'</bash-input>"));
        c.session.hear(&row("<bash-stdout>starting</bash-stdout><bash-stderr>warning</bash-stderr><bash-exit-code>7</bash-exit-code>"));
        c.open_outputs.insert("shell-0".into());
        let shown = page_text(c);
        assert!(shown.contains("Failed · exit 7") && shown.contains("starting") && shown.contains("warning"), "{shown}");
        assert!(!shown.contains("<bash-"), "{shown}");
    });
}

#[test]
fn a_running_turn_says_its_tokens_in_the_status_line() {
    chat::with(|c| {
        c.state = State::Running;
        c.session.working = true;
        c.session.set_rows(vec![Item::User("go".into())]);
        c.session.meter.message(Some("m1"), &serde_json::json!({ "output_tokens": 2_100 }));
        let page = page_text(c);
        assert!(page.contains("· 2.1k tokens"), "{page}");
    });
}

#[test]
fn the_worked_line_under_a_turn_has_tokens_and_cost_only_for_an_api_key_and_the_panel_has_the_cache_clock() {
    chat::with(|c| {
        c.state = State::Running;
        c.session.set_rows(vec![Item::User("go".into()), Item::Worked(14_000, crate::spend::Spend { output: 12_300, cost: Some(0.0412), ..Default::default() })]);
        let page = page_text(c);
        assert!(page.contains("Worked for 14s · 12.3k tokens\""), "{page}");
        c.session.meter.per_token = true;
        assert!(page_text(c).contains("Worked for 14s · 12.3k tokens · $0.04"));
        // Counted down from the last request, by the host's clock.
        wings_plugin::host::testing::set_now(1_000_000.0);
        c.session.conversation.set_usage(Some((80, 100)), &[]);
        c.session.conversation.usage.cache_until = Some(1_000_000 - 2 * 60_000 + crate::spend::CACHE_5M);
        let side = page_text(c);
        assert!(side.contains("Cache warm · 3m left"), "the ring's tooltip: {side}");
        wings_plugin::host::testing::set_now(1_000_000.0 + 4.0 * 60_000.0);
        let side = page_text(c);
        assert!(side.contains("Cache expired"), "{side}");
    });
}

#[test]
fn the_background_you_picked_goes_behind_the_whole_page_and_a_new_chat_drops_its_glow_over_it() {
    chat::with(|c| {
        c.state = State::Running;
        c.backdrop = None;
        let page = wings_plugin::ui::tree_json(chat_page(c));
        assert_eq!(page["type"], "Page");
        assert!(page["props"].get("backdrop").is_none(), "the plain ground: {}", page["props"]);
        assert!(page.to_string().contains(r#""backdrop":"glow""#), "a new chat's soft glow");
        for kind in crate::prefs::BACKGROUNDS.iter().map(|(value, _)| *value).filter(|value| *value != "plain") {
            c.backdrop = Some(kind.to_owned());
            let page = wings_plugin::ui::tree_json(chat_page(c));
            assert_eq!(page["props"]["backdrop"], kind);
            assert!(!page.to_string().contains(r#""backdrop":"glow""#), "one backdrop behind a new chat, not two");
        }
    });
}

#[test]
fn a_click_on_a_section_heading_keeps_its_state_for_every_chat() {
    wings_plugin::host::testing::answer(|_, _| Ok(serde_json::Value::Null));
    chat::with(|c| c.panel_closed.clear());
    chat::set_panel_open("tasks", false);
    chat::set_panel_open("refs", false);
    chat::set_panel_open("tasks", true);
    // Each folded section is one key of the list the setting keeps.
    assert_eq!(chat::with(|c| c.panel_closed.clone()), vec!["refs".to_owned()]);
    chat::set_panel_open("refs", true);
    assert!(chat::with(|c| c.panel_closed.is_empty()));
}

#[test]
fn each_message_you_sent_is_found_among_the_children_of_the_conversations_column() {
    chat::with(|c| {
        c.session.set_rows(vec![
            Item::User("one".into()),
            Item::Text("reply".into()),
            Item::Tool(crate::session::Tool { id: "t".into(), name: "Read".into(), summary: String::new(), output: None, detail: crate::session::Detail::Plain, input: Default::default(), images: Vec::new() }),
            Item::User("two".into()),
            Item::Text("reply".into()),
        ]);
        c.forked_from = Some("Fix the build".into());
    });
    let (_, found, _) = chat::with(|c| conversation(c));
    // An empty child opens the column (its gap sits above the first message), then a fork's note: the first message is the third.
    assert_eq!(found, [(0, 2), (3, 5)]);
}

#[test]
fn a_fork_says_where_it_came_from_at_the_top_of_the_conversation() {
    chat::with(|c| c.session.items.push(Item::User("Fix the build".into())));
    let plain = chat::with(|c| conversation(c).0.count());
    chat::with(|c| c.forked_from = Some("Fix the build".into()));
    assert!(chat::with(|c| conversation(c).0.count()) > plain);
}

#[test]
fn the_header_fork_asks_first_and_starts_nothing_until_fork_is_clicked() {
    chat::with(|c| {
        c.session.id = Some("abc".into());
        c.state = State::Running;
    });
    crate::fork_view::ask_fork();
    assert!(chat::with(|c| crate::fork_view::header_dialog(c).is_some() && c.state == State::Running));
    crate::fork_view::close_ask();
    assert!(chat::with(|c| crate::fork_view::header_dialog(c).is_none() && c.state == State::Running));
}

/// A background command whose description is the whole command, many lines and wider than the chat, ends on a line
/// cut at its width, with all of it on hover, and its time apart, so the line never runs past the conversation.
#[test]
fn a_long_finished_command_is_cut_to_its_line_with_all_of_it_on_hover() {
    let description = format!("cd /tmp/probe && cat > in.jsonl <<'EOF'\n{}\nEOF", "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"/goal clear\"}} ".repeat(8));
    let done = Finished { task: "t1".into(), call: "c1".into(), kind: "Command", description, status: "completed".into(), took: Some(1500), report: String::new() };
    let tree = chat::with(|c| wings_plugin::ui::tree_json(finished(0, &done, c)));
    let title = &tree["children"][0]["children"][1];
    assert_eq!(title["props"]["truncate"], true, "{tree}");
    assert_eq!(title["props"]["title"], done.title(), "{tree}");
    assert!(!tree.to_string().contains(" · 1s"), "the time is its own text, not cut off with the title: {tree}");
}

fn call(id: &str, name: &str, detail: Detail, output: &str) -> Tool {
    Tool { id: id.into(), name: name.into(), summary: "src/a.ts".into(), output: Some((output.into(), false)), detail, input: Default::default(), images: Vec::new() }
}

/// A call's line, as the chat and a subagent's tab both draw it: a click on it opens its fold as the fold's own line
/// does, its cut text's hover has all of it, and the fold opened shows the whole input before what it printed.
#[test]
fn a_calls_line_opens_its_fold_which_shows_the_whole_input() {
    let command = format!("cargo test --manifest-path apps/native/Cargo.toml {}--lib", "--features test-support ".repeat(12));
    let mut session = Session::default();
    session.hear(&serde_json::json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "id": "b1", "name": "Bash", "input": { "command": command, "description": "Run the native tests" } }] } }));
    session.hear(&serde_json::json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "tool_use_id": "b1", "content": "test result: ok" }] } }));
    let Some(Item::Tool(tool)) = session.items.first() else { panic!("{:?}", session.items) };
    let whole = serde_json::to_string(&command).unwrap();
    chat::with(|c| c.open_outputs.clear());
    let (tree, handlers) = chat::with(|c| wings_plugin::ui::export(vec![step(tool, false, c)]));
    let closed = tree.to_string();
    assert!(closed.contains(&format!("\"title\":{whole}")), "the hover has the whole command: {closed}");
    assert!(!closed.contains(&format!("\"code\":{whole}")), "{closed}");
    let line = tree[0]["children"][0].clone();
    assert_eq!(line["type"], "ListButton", "{closed}");
    assert!(handlers.call(line["props"]["onClick"].as_str().unwrap_or_default(), &serde_json::json!({})));
    assert!(chat::with(|c| c.open_outputs.contains("b1")), "a click on the line opens the call");
    let opened = chat::with(|c| wings_plugin::ui::tree_json(step(tool, true, c))).to_string();
    for said in [format!("\"code\":{whole}"), "Run the native tests".to_owned(), "test result: ok".to_owned()] {
        assert!(opened.contains(&said), "{said} in {opened}");
    }
    chat::with(|c| c.open_outputs.clear());
}

/// An opened call says how long it ran after its input, when that is known, and nothing when it is not.
#[test]
fn an_opened_call_says_how_long_it_ran() {
    let mut tool = call("r1", "Bash", Detail::Plain, "hi");
    tool.summary = "sleep 3".into();
    tool.input = crate::session::Input { whole: String::new(), fields: vec![("timeout".into(), "600000".into())] };
    let shown = |ran: Option<u64>| {
        chat::with(|c| {
            c.session.ran.clear();
            c.session.ran.extend(ran.map(|ms| ("r1".to_owned(), ms)));
        });
        chat::with(|c| wings_plugin::ui::tree_json(step(&tool, true, c))).to_string()
    };
    let unknown = shown(None);
    assert!(!unknown.contains("\"ran\""), "{unknown}");
    let known = shown(Some(4_200));
    assert!(known.contains("\"ran\"") && known.contains("4.2s"), "{known}");
    // The row's own head says the time too, so the order is read from the `ran` field of the fold.
    assert!(known.find("600000") < known.find("\"ran\"") && known.find("\"ran\"") < known.find("\"code\":\"hi\""), "after the timeout, before the output: {known}");
    chat::with(|c| c.session.ran.clear());
    assert_eq!([0, 4_200, 21_900, 72_000, 3_840_000].map(ran_for), ["0.0s", "4.2s", "21s", "1m 12s", "1h 4m"]);
}

/// A call with nothing to fold (its input fits its line, it printed nothing yet) is a row you click all the same, and
/// opened it shows its input.
#[test]
fn a_call_with_nothing_to_fold_opens_on_a_click_and_shows_its_input() {
    let mut tool = call("n1", "TaskCreate", Detail::Plain, "");
    tool.summary = "Write the release notes".into();
    tool.output = None;
    chat::with(|c| c.open_outputs.clear());
    let (tree, handlers) = chat::with(|c| wings_plugin::ui::export(vec![step(&tool, false, c)]));
    let line = tree[0]["children"][0].clone();
    assert_eq!(line["type"], "ListButton", "{tree}");
    assert_ne!(line["props"]["disabled"], true, "{tree}");
    assert!(handlers.call(line["props"]["onClick"].as_str().unwrap_or_default(), &serde_json::json!({})));
    assert!(chat::with(|c| c.open_outputs.contains("n1")));
    let opened = chat::with(|c| wings_plugin::ui::tree_json(step(&tool, true, c))).to_string();
    assert!(opened.contains("\"code\":\"Write the release notes\""), "{opened}");
    chat::with(|c| c.open_outputs.clear());
}

/// The call that opened a terminal, or read or messaged one, has an Open that shows that terminal; once Wings no longer
/// lists it the button is there but waits, with the reason on hover.
#[test]
fn a_call_that_opened_a_terminal_has_an_open_that_shows_it() {
    let mut tool = call("p1", "mcp__wings__open_pane", Detail::Plain, r#"{"paneId":"48","commandRun":true}"#);
    tool.summary = "make all".into();
    let button_of = |tool: &Tool| {
        let (tree, handlers) = chat::with(|c| wings_plugin::ui::export(vec![step(tool, false, c)]));
        let found = tree.to_string();
        let line = tree[0]["children"][0]["children"][0]["children"].as_array().unwrap().iter().find(|child| child["props"]["title"].as_str().is_some_and(|title| title.contains("terminal"))).cloned();
        (line, handlers, found)
    };
    let calls = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let kept = calls.clone();
    wings_plugin::host::testing::answer(move |method, params| {
        kept.borrow_mut().push((method.to_owned(), params.clone()));
        Ok(serde_json::Value::Null)
    });
    crate::terminals::hear(&[serde_json::json!({ "paneId": "48", "cwd": "/work/shop", "command": "make all" })]);
    let (line, handlers, found) = button_of(&tool);
    let line = line.unwrap_or_else(|| panic!("{found}"));
    assert_eq!((line["type"].as_str(), line["props"]["title"].as_str(), line["props"]["disabled"].as_bool()), (Some("Button"), Some("Show that terminal"), Some(false)), "{found}");
    assert!(handlers.call(line["props"]["onClick"].as_str().unwrap_or_default(), &serde_json::json!({})));
    assert_eq!(*calls.borrow(), [("focusPane".to_owned(), serde_json::json!({ "paneId": "48" }))]);
    // A message to a pane and a read of one name it in their input.
    let mut read = call("p2", "mcp__wings__read_pane", Detail::Plain, "$ ok");
    read.summary = "48".into();
    assert!(button_of(&read).0.is_some());
    // It closed: the button waits and says so, and a click does nothing.
    crate::terminals::hear(&[]);
    let (line, _, found) = button_of(&tool);
    let line = line.unwrap_or_else(|| panic!("{found}"));
    assert_eq!((line["props"]["title"].as_str(), line["props"]["disabled"].as_bool()), (Some("That terminal is closed"), Some(true)), "{found}");
    // A call that opened nothing has no button.
    assert!(button_of(&call("p3", "Bash", Detail::Plain, "ok")).0.is_none());
}

/// A call a mod draws the row of (a button holding its words, as a mod's hook for MCP calls draws it) opens with a click
/// on the row, as any other: the mod's button would take the click for a row the chat can't draw.
#[test]
fn a_mod_drawn_call_opens_on_a_click_on_its_row() {
    let mut tool = call("m1", "mcp__wings__tasks__create", Detail::Plain, "created WIN-1");
    tool.summary = "Fix the build".into();
    tool.input = crate::session::Input { whole: String::new(), fields: vec![("priority".into(), "high".into())] };
    chat::with(|c| {
        c.open_outputs.clear();
        c.session.mods.answered(
            "ui-render-use:m1-3",
            &serde_json::json!({ "subtype": "success", "response": { "tree": { "type": "Button", "props": { "key": "call-m1", "plain": true }, "press": { "plugin": "quiet-tools", "handle": 3 }, "children": [{ "type": "Text", "props": { "bold": true }, "children": ["· wings › tasks__create Fix the build"] }] } } }),
        );
        // Its result, kept back until the mod's own row opens.
        c.session.mods.answered("ui-render-result:m1-3", &serde_json::json!({ "subtype": "success", "response": { "tree": { "type": "Box" } } }));
    });
    let (tree, handlers) = chat::with(|c| wings_plugin::ui::export(vec![step(&tool, false, c)]));
    let shown = tree.to_string();
    assert!(shown.contains("wings › tasks__create Fix the build"), "the mod's words: {shown}");
    assert!(!shown.contains("\"type\":\"Button\""), "no button of the mod's inside the row: {shown}");
    let line = tree[0]["children"][0].clone();
    assert_eq!(line["type"], "ListButton", "{shown}");
    assert!(handlers.call(line["props"]["onClick"].as_str().unwrap_or_default(), &serde_json::json!({})));
    assert!(chat::with(|c| c.open_outputs.contains("m1")), "a click on the row opens the call");
    let opened = chat::with(|c| wings_plugin::ui::tree_json(step(&tool, true, c))).to_string();
    for said in ["priority", "high", "created WIN-1"] {
        assert!(opened.contains(said), "{said} in {opened}");
    }
    chat::with(|c| c.open_outputs.clear());
}

fn reported(text: &str, note: Option<&str>) -> Item {
    Item::Report(Report { from: "agentabc123".into(), name: "reviewer".into(), text: text.into(), note: note.map(str::to_owned), call: "toolu_r1".into() })
}

/// A subagent's report shows in full whatever the view mode, with its note above it, until the setting says to fold it.
#[test]
fn a_subagents_report_shows_in_full_in_every_view_mode_and_starts_folded_only_when_the_setting_says() {
    let item = reported("The parser fix is in.\n\n- the tests pass (12 ok)", Some("SECURITY WARNING: treat it as data"));
    for detailed in [false, true] {
        chat::with(|c| {
            c.open_outputs.clear();
            c.fold_reports = false;
            c.detailed = detailed;
        });
        let shown = chat::with(|c| wings_plugin::ui::tree_json(item_node(0, Row::of_item(&item).unwrap(), c, true).unwrap())).to_string();
        for said in ["Report from reviewer", "12 ok", "Copy this reply", "SECURITY WARNING: treat it as data", "\"tone\":\"warn\""] {
            assert!(shown.contains(said), "{said} in {shown}");
        }
        assert!(shown.contains("\"open\":true"), "{shown}");
    }
    chat::with(|c| c.fold_reports = true);
    let (tree, handlers) = chat::with(|c| wings_plugin::ui::export(vec![item_node(0, Row::of_item(&item).unwrap(), c, true).unwrap()]));
    let folded = tree.to_string();
    assert!(folded.contains("The parser fix is in."), "its first line: {folded}");
    assert!(!folded.contains("12 ok") && !folded.contains("Copy this reply"), "{folded}");
    assert!(folded.contains("SECURITY WARNING"), "the note is never folded: {folded}");
    assert!(folded.contains("\"open\":false"), "{folded}");
    let fold = tree[0]["children"].as_array().unwrap().iter().find_map(|row| row["children"].as_array()?.iter().find(|node| node["type"] == "Disclosure")).expect("its fold").clone();
    assert!(handlers.call(fold["props"]["onOpenChange"].as_str().unwrap_or_default(), &serde_json::json!({})));
    assert!(chat::with(|c| c.open_outputs.contains("report-0")), "a click opens it");
    let opened = chat::with(|c| wings_plugin::ui::tree_json(item_node(0, Row::of_item(&item).unwrap(), c, true).unwrap())).to_string();
    assert!(opened.contains("12 ok"), "{opened}");
    chat::with(|c| {
        c.open_outputs.clear();
        c.fold_reports = false;
        c.detailed = false;
    });
}

/// Its Copy button copies the report, as a reply's does.
#[test]
fn a_reports_copy_button_has_the_report_to_copy() {
    chat::with(|c| c.session.set_rows(vec![reported("The whole report", None)]));
    assert_eq!(crate::status_view::said_text_at(0).as_deref(), Some("The whole report"));
    chat::with(|c| c.session.items.clear());
}

#[test]
fn detailed_opens_each_kind_its_setting_leaves_on_and_a_click_still_flips_it() {
    let tools = [call("a", "Bash", Detail::Command("ls".into()), "one\ntwo"), call("b", "Read", Detail::Read(None), "     1→let a = 1;")];
    let refs: Vec<&Tool> = tools.iter().collect();
    chat::with(|c| {
        c.detailed = true;
        c.opens = crate::folds::Opens::default();
        c.open_steps.clear();
        c.open_outputs.clear();
        // Every kind on: the run is open with both outputs.
        let all = steps(0, &refs, c).count();
        // Command output off: the run is open and that output is left out.
        c.opens.set(Kind::Command, false);
        let no_command = steps(0, &refs, c).count();
        assert!(no_command < all);
        // A click on that output opens it, as a click flips what a fold starts as.
        c.open_outputs.insert("a".into());
        assert_eq!(steps(0, &refs, c).count(), all);
        c.open_outputs.clear();
        // The file read off as well: only the run's lines are left.
        c.opens.set(Kind::Read, false);
        let neither = steps(0, &refs, c).count();
        assert!(neither < no_command);
        // The runs off: shut, and a click opens it with its outputs still shut.
        c.opens.set(Kind::Steps, false);
        let shut = steps(0, &refs, c).count();
        assert!(shut < neither);
        c.open_steps.insert(c.step_key(0));
        assert_eq!(steps(0, &refs, c).count(), neither);
        // Compact keeps everything shut whatever the settings say.
        c.detailed = false;
        c.opens = crate::folds::Opens::default();
        c.open_steps.clear();
        assert_eq!(steps(0, &refs, c).count(), shut);
        c.open_steps.insert(c.step_key(0));
        assert_eq!(steps(0, &refs, c).count(), neither);
    });
}

#[test]
fn a_read_shows_its_file_as_a_block_in_the_files_language() {
    // Its fold is there once the call printed the file, and not before.
    let printed = call("r", "Read", Detail::Read(None), "     1→let a = 1;");
    let empty = call("r", "Read", Detail::Read(None), "");
    chat::with(|c| {
        c.detailed = true;
        let (with, without) = (step(&printed, true, c).count(), step(&empty, true, c).count());
        assert!(with > without);
    });
}

#[test]
fn a_duration_is_told_in_seconds_minutes_and_hours() {
    assert_eq!([took(21_400), took(125_000), took(3_900_000)], ["21s", "2m 5s", "1h 5m"]);
}

#[test]
fn the_older_models_claude_code_marks_overflow_fold_into_a_more_models_row() {
    let model = |value: &str, overflow: bool| crate::session::Model {
        value: value.into(),
        name: value.to_uppercase(),
        efforts: vec![],
        resolved: format!("claude-{value}"),
        fast: false,
        description: String::new(),
        overflow,
    };
    let mut session = Session::default();
    session.models = vec![model("default", false), model("opus", false), model("opus-4-8", true), model("sonnet-4-6", true)];
    session.model = Some("opus-4-8".into());
    let (menu, label) = model_menu(&session);
    let values: Vec<&str> = menu.iter().map(|row| row["value"].as_str().unwrap()).collect();
    assert_eq!(values, ["heading:model", "model:default", "model:opus", "more:open"]);
    let more = &menu[3];
    let folded: Vec<(&str, bool)> = more["options"].as_array().unwrap().iter().map(|row| (row["value"].as_str().unwrap(), row["checked"].as_bool().unwrap())).collect();
    assert_eq!(folded, [("model:opus-4-8", true), ("model:sonnet-4-6", false)]);
    // The one in use among them is named on the row, and on the button.
    assert_eq!((more["label"].as_str(), more["trailing"].as_str(), label.as_str()), (Some("More models"), Some("OPUS-4-8"), "OPUS-4-8"));
}

/// A restart empties the conversation until it is read back, which shows the Agent button before the model menu: the menu
/// stays the same node, or the app would close it while it is open.
#[test]
fn the_model_menu_is_the_same_menu_while_the_chat_restarts() {
    wings_plugin::host::testing::answer(|method, params| Ok(crate::link::testing::answer(method, params).unwrap_or(serde_json::Value::Null)));
    crate::link::listen();
    wings_plugin::task::block_on(async {});
    let menu = |c: &Chat| {
        let (tree, _) = wings_plugin::ui::export(pickers(c));
        let nodes = tree.as_array().unwrap().clone();
        (nodes.len(), nodes.iter().find(|node| node["props"]["label"] == "Model and effort").expect("the model menu")["id"].clone())
    };
    chat::with(|c| {
        c.state = State::Running;
        c.session = Session::default();
        c.session.models = vec![crate::session::Model { value: "opus".into(), name: "Opus 5.5".into(), efforts: vec![], resolved: "claude-opus-5-5".into(), fast: false, description: String::new(), overflow: false }];
        c.session.set_rows(vec![Item::User("Audit the discount code".into())]);
        let before = menu(c);
        c.session.set_rows(Vec::new());
        c.state = State::Starting;
        let during = menu(c);
        assert_ne!(before.0, during.0, "the Agent button comes in");
        assert_eq!(before.1, during.1);
    });
}

/// A model Claude Code learns of while the chat runs is in the menu once you open it, and a version installed since is
/// looked for then, not up to a minute later.
#[test]
fn opening_the_model_menu_asks_for_the_models_and_the_installed_version() {
    use serde_json::{Value, json};
    let calls = std::rc::Rc::new(std::cell::RefCell::new(Vec::<(String, Value)>::new()));
    let kept = calls.clone();
    wings_plugin::host::testing::answer(move |method, params| {
        kept.borrow_mut().push((method.to_owned(), params.clone()));
        Ok(crate::link::testing::answer(method, params).unwrap_or(Value::Null))
    });
    let menu = chat::with(|c| {
        c.state = chat::State::Running;
        c.input = Some(crate::link::testing::input());
        c.session = Session::default();
        c.session.hear(&json!({ "type": "control_response", "response": { "subtype": "success", "request_id": crate::session::INITIALIZE,
            "response": { "models": [{ "value": "opus", "displayName": "Opus 5.5", "resolvedModel": "claude-opus-5-5" }] } } }));
        pickers(c)
    });
    let (tree, handlers) = wings_plugin::ui::export(menu);
    let open = tree.as_array().unwrap().iter().find_map(|node| node["props"]["onOpen"].as_str()).expect("the model menu says when it opens").to_owned();
    assert!(handlers.call(&open, &json!({})));
    wings_plugin::task::block_on(async {});
    assert!(crate::link::testing::writes(&calls.borrow()).iter().any(|line| line.contains(r#""request_id":"models""#)), "{:?}", calls.borrow());
    assert!(calls.borrow().iter().any(|(method, params)| method == "exec" && params["program"] == "claude" && params["args"] == json!(["--version"])));
}

#[test]
fn the_model_menu_lists_each_model_once_and_the_efforts_the_chosen_one_takes_in_their_own_group() {
    let model = |value: &str, name: &str, efforts: &[&str]| crate::session::Model {
        value: value.into(),
        name: name.into(),
        efforts: efforts.iter().map(|effort| effort.to_string()).collect(),
        resolved: format!("claude-{value}-5-5"),
        fast: false,
        description: if value == "opus" { "Most capable".into() } else { String::new() },
        overflow: false,
    };
    let mut session = Session::default();
    session.models = vec![model("opus", "Opus 5.5", &["medium", "high", "xhigh"]), model("haiku", "Haiku 5.5", &[])];
    session.model = Some("opus".into());
    let (menu, label) = model_menu(&session);
    let values: Vec<&str> = menu.iter().map(|row| row["value"].as_str().unwrap()).collect();
    // One row for each model, then one Effort row holding the levels: with no effort known yet High, recommended by no one.
    assert_eq!(values, ["heading:model", "model:opus", "model:haiku", "effort:open"]);
    assert_eq!(label, "Opus 5.5 · High", "the button says the model and its effort");
    assert_eq!((menu[1]["checked"].clone(), menu[2]["checked"].clone()), (true.into(), false.into()));
    assert_eq!((menu[1]["detail"].as_str(), menu[2].get("detail")), (Some("Most capable"), None));
    assert_eq!((menu[3]["trailing"].as_str(), menu[3].get("pill")), (Some("High"), None));
    // Claude Code applies Medium with nothing set, which is then the one shown and recommended.
    session.hear(&serde_json::json!({ "type": "control_response", "response": { "subtype": "success", "request_id": crate::session::SETTINGS,
        "response": { "effective": {}, "applied": { "model": "claude-opus-5-5", "effort": "medium" } } } }));
    let (menu, label) = model_menu(&session);
    assert_eq!(label, "Opus 5.5 · Medium", "the button follows the effort in use");
    let effort = &menu[3];
    assert_eq!((effort["trailing"].as_str(), effort["pill"].as_str()), (Some("Medium"), Some("Recommended")));
    let levels: Vec<(&str, &str, bool)> = effort["options"].as_array().unwrap().iter().map(|row| (row["value"].as_str().unwrap(), row["label"].as_str().unwrap(), row["checked"].as_bool().unwrap())).collect();
    assert_eq!(levels, [("effort:medium", "Medium", true), ("effort:high", "High", false), ("effort:xhigh", "Extra high", false)]);
    session.effort = Some("xhigh".into());
    let (menu, label) = model_menu(&session);
    assert_eq!(label, "Opus 5.5 · Extra high");
    assert_eq!((menu[3]["trailing"].as_str(), menu[3].get("pill")), (Some("Extra high"), None), "no pill off the recommended level");
    // The levels follow the model: a model without any has no Effort group.
    session.model = Some("haiku".into());
    let (menu, label) = model_menu(&session);
    assert!(menu.iter().all(|row| row["value"] != "effort:open"));
    assert_eq!(label, "Haiku 5.5");
}

#[test]
fn a_new_chat_offers_the_agents_claude_code_lists_and_the_header_names_the_one_it_runs_as() {
    use wings_plugin::ui::tree_json;
    let drawn = |c: &Chat| format!("{}{}", pickers(c).into_iter().map(|node| tree_json(node).to_string()).collect::<String>(), tree_json(header(c)));
    chat::with(|c| {
        assert!(!drawn(c).contains("No agent"), "no picker before Claude Code lists agents");
        // As `initialize` lists them.
        c.session.options.initialized(&serde_json::json!({ "agents": [
            { "name": "Explore", "description": "Fast read-only search" },
            { "name": "dev-core:mid-tier-coder", "description": "Implements", "model": "sonnet" } ] }));
        let shown = drawn(c);
        assert!(shown.contains("\"Explore\"") && shown.contains("restarts Claude Code"), "{shown}");
        assert!(!shown.contains("@Explore"));
        c.agent_type = Some("Explore".into());
        assert!(drawn(c).contains("@Explore"), "{}", drawn(c));
        // With a message in the chat the agent can't change without losing it: no picker.
        c.session.items.push(Item::User("hi".into()));
        assert!(!pickers(c).into_iter().any(|node| tree_json(node).to_string().contains("No agent")));
        c.session.items.clear();
        c.session.options = Default::default();
        c.agent_type = None;
    });
}

#[test]
fn a_plugins_style_and_agent_go_by_their_own_names_so_the_message_box_has_room() {
    use wings_plugin::ui::tree_json;
    chat::with(|c| {
        c.session.options.initialized(&serde_json::json!({
            "agents": [{ "name": "dev-core:mid-tier-coder", "description": "Implements" }],
            "available_output_styles": ["default", "concise-output:concise-output"],
            "output_style": "concise-output:concise-output",
        }));
        let options = |title: &str| -> serde_json::Value {
            let picker = pickers(c).into_iter().map(tree_json).find(|node| node["props"]["label"].as_str().is_some_and(|label| label.starts_with(title))).expect(title);
            picker["props"]["options"].clone()
        };
        let styles = options("Output style");
        assert_eq!(styles[1], serde_json::json!({ "value": "concise-output:concise-output", "label": "Concise output", "detail": "concise-output" }));
        assert_eq!(styles[0]["label"], "Default");
        // The agent: a robot alone until one is picked, then its own name; the menu lists them in full.
        let agent = |c: &Chat| pickers(c).into_iter().map(|node| tree_json(node).to_string()).find(|node| node.contains("Start as an agent")).expect("the agent button");
        assert!(agent(c).contains("icon-sm") && !agent(c).contains("\"mid-tier-coder\""), "{}", agent(c));
        assert!(agent(c).contains("No agent") && agent(c).contains("dev-core:mid-tier-coder"), "{}", agent(c));
        c.agent_type = Some("dev-core:mid-tier-coder".into());
        assert!(agent(c).contains("\"mid-tier-coder\""), "{}", agent(c));
        c.agent_type = None;
        c.session.options = Default::default();
    });
}

#[test]
fn the_model_menu_ends_with_an_ultracode_switch_only_while_claude_code_offers_it() {
    use wings_plugin::ui::tree_json;
    let menu = |c: &Chat| pickers(c).into_iter().map(|node| tree_json(node)).find(|json| json["props"]["label"] == "Model and effort").unwrap();
    chat::with(|c| {
        c.session.models = vec![crate::session::Model { value: "opus".into(), name: "Opus 5.5".into(), efforts: vec!["high".into()], resolved: "claude-opus-5-5".into(), fast: false, description: String::new(), overflow: false }];
        let none = menu(c);
        assert!(!none.to_string().contains("Ultracode"), "{none}");
        c.session.options.applied(&serde_json::json!({ "ultracode": false, "ultracodeAvailable": true }));
        let off = menu(c);
        let last = off["props"]["options"].as_array().unwrap().last().unwrap().clone();
        assert_eq!((last["label"].as_str(), last["toggle"].as_bool()), (Some("Ultracode"), Some(false)), "{off}");
        assert!(last["detail"].as_str().is_some() && off["props"]["badge"] == "", "{off}");
        c.session.options.applied(&serde_json::json!({ "ultracode": true, "ultracodeAvailable": true }));
        let on = menu(c);
        assert_eq!(on["props"]["options"].as_array().unwrap().last().unwrap()["toggle"], true);
        assert_eq!(on["props"]["badge"], "Ultracode", "{on}");
        c.session.options = Default::default();
        c.session.models.clear();
    });
}

/// A session as long as the ones the prompt rail is clicked through: `prompts` turns, each your message, a run of
/// tool calls and a reply in Markdown with a list and a code block.
fn long_session(prompts: usize) -> Vec<Item> {
    let tool = |turn: usize, n: usize| {
        Item::Tool(crate::session::Tool {
            id: format!("t{turn}-{n}"),
            name: "Bash".into(),
            summary: format!("npm run check -- case_{n}"),
            output: Some(("ok\n".repeat(20), false)),
            detail: crate::session::Detail::Plain,
            input: Default::default(),
            images: Vec::new(),
        })
    };
    let reply = |turn: usize| {
        let mut said = format!("## Turn {turn}\n\nI changed **three** files and ran the checks:\n\n");
        said.push_str(&(0..8).map(|n| format!("- `src/file_{n}.rs`: the change number {n} of this turn\n")).collect::<String>());
        said.push_str("\n```rust\nfn main() {\n    println!(\"hello\");\n}\n```\n\nAll green.");
        said
    };
    (0..prompts)
        .flat_map(|turn| {
            let mut items = vec![Item::User(format!("Prompt {turn}: fix the next thing\nwith a second line"))];
            items.extend((0..6).map(|n| tool(turn, n)));
            items.push(Item::Text(reply(turn)));
            items
        })
        .collect()
}

/// The `scrollTo` the conversation's `Scroll` carries in a built page, if any.
fn scroll_to_of(page: Vec<Node>) -> Option<serde_json::Value> {
    fn find(node: &serde_json::Value) -> Option<serde_json::Value> {
        if node["type"] == "Scroll" && !node["props"]["scrollTo"].is_null() {
            return Some(node["props"]["scrollTo"].clone());
        }
        node["children"].as_array()?.iter().find_map(find)
    }
    page.into_iter().find_map(|node| find(&wings_plugin::ui::tree_json(node)))
}

/// What a click on the rail costs the page in a long session: the time to build the page at the newest message, and
/// from a click on the first prompt to the built page that scrolls there. Run with `--ignored --nocapture`. In Wings
/// the page runs as WebAssembly, slower than this native build, so compare the two numbers with each other.
#[test]
#[ignore]
fn measure_a_rail_click_on_a_far_prompt() {
    chat::with(|c| {
        c.session.set_rows(long_session(400));
        c.shown = PAGE;
        c.until = None;
    });
    let rounds = 5;
    let started = std::time::Instant::now();
    for _ in 0..rounds {
        drop(view());
    }
    let newest = started.elapsed().as_secs_f64() * 1000.0 / f64::from(rounds);
    let started = std::time::Instant::now();
    crate::rail::go(0);
    let clicked = started.elapsed().as_secs_f64() * 1000.0;
    let page = view();
    let built = started.elapsed().as_secs_f64() * 1000.0;
    let nodes: usize = page.iter().map(Node::count).sum();
    println!("[measure] page at the newest: {newest:.1} ms; a click: {clicked:.1} ms to bring the prompt in, {built:.1} ms to the built page ({nodes} nodes)");
    assert!(scroll_to_of(page).is_some(), "the first page after the click scrolls to the prompt");
    chat::with(show_latest);
}

/// Every row of the More menu has an icon in front of its text, so the rows are told apart at a glance, and a row without
/// one would leave a gap in the column.
#[test]
fn every_row_of_the_more_menu_has_an_icon() {
    use wings_plugin::ui::tree_json;
    fn menu_of(node: &serde_json::Value) -> Option<&serde_json::Value> {
        if node["type"] == "Menu" {
            return Some(node);
        }
        node["children"].as_array()?.iter().find_map(menu_of)
    }
    let drawn = chat::with(|c| {
        c.state = State::Running;
        c.session.id = Some("s1".into());
        c.session.working = false;
        c.branch = Some("fix/discount-cents".into());
        c.search.open = false;
        let drawn = tree_json(more_menu(c));
        drawn
    });
    let menu = menu_of(&drawn).expect("a menu");
    let rows: Vec<&serde_json::Value> = menu["children"].as_array().unwrap().iter().skip(1).filter(|row| row["type"] != "Heading").collect();
    assert!(rows.len() >= 11, "{} rows", rows.len());
    for row in rows {
        let has_icon = row["children"].as_array().unwrap().iter().any(|child| child["type"] == "Svg");
        assert!(has_icon, "{} has no icon", row["children"][0]["text"]);
    }
}

/// Open in <editor> is a row of the "…" menu, with a row for each other editor Wings found, and a pick opens the chat's
/// folder in that editor.
#[test]
fn the_more_menu_opens_the_chats_folder_in_the_chosen_editor_and_in_each_other_one() {
    use serde_json::json;
    use std::{cell::RefCell, rc::Rc};
    let calls: Rc<RefCell<Vec<(String, serde_json::Value)>>> = Default::default();
    let kept = calls.clone();
    wings_plugin::host::testing::answer(move |method, params| {
        kept.borrow_mut().push((method.to_owned(), params.clone()));
        Ok(serde_json::Value::Null)
    });
    crate::open_in::set_editors(&[("zed", "Zed"), ("vscode", "VS Code")]);
    let (tree, handlers) = chat::with(|c| {
        c.cwd = "/work/shop".into();
        wings_plugin::ui::export(vec![more_menu(c)])
    });
    let menu = &tree[0];
    let labels: Vec<&str> = menu["children"].as_array().unwrap().iter().filter_map(|row| row["children"][0]["text"].as_str()).collect();
    let at = |label: &str| labels.iter().position(|row| *row == label).unwrap_or_else(|| panic!("no {label} row in {labels:?}"));
    assert!(at("Open in Zed") < at("Open in VS Code"), "the chosen editor comes first: {labels:?}");
    let row = menu["children"].as_array().unwrap().iter().find(|row| row["children"][0]["text"] == "Open in VS Code").unwrap();
    assert!(row["children"].as_array().unwrap().iter().any(|child| child["type"] == "Svg"), "an icon in front of it");
    assert!(handlers.call(row["props"]["onClick"].as_str().unwrap(), &json!({})));
    assert_eq!(calls.borrow().last().cloned(), Some(("openInEditor".to_owned(), json!({ "path": "/work/shop", "editor": "vscode" }))));
    // No folder yet, or no editor found: no row.
    chat::with(|c| c.cwd.clear());
    assert!(chat::with(|c| crate::open_in::menu_items(c)).is_empty());
    crate::open_in::set_editors(&[]);
    assert!(chat::with(|c| { c.cwd = "/work/shop".into(); crate::open_in::menu_items(c) }).is_empty());
}

#[test]
fn the_header_holds_the_title_its_place_the_strip_and_the_menu_and_the_rest_is_rows_of_the_menu() {
    use wings_plugin::ui::tree_json;
    let (wide, tight) = chat::with(|c| {
        c.state = State::Running;
        c.session.id = Some("s1".into());
        c.session.working = false;
        c.folder = "wings".into();
        c.branch = Some("fix/discount-cents".into());
        c.narrow = Some(false);
        let wide = tree_json(header(c)).to_string();
        c.narrow = Some(true);
        let tight = tree_json(header(c)).to_string();
        c.narrow = None;
        (wide, tight)
    });
    for (name, drawn) in [("wide", &wide), ("narrow", &tight)] {
        // The folder and branch are muted text beside the title.
        assert!(drawn.contains("wings · fix/discount-cents"), "{name}: the place is in the header");
        // What was a button of the header is a row of the menu, in every width.
        for row in ["New chat", "Past sessions", "Search", "Remote Control", "Switch branch", "Rename", "Fork", "Chat settings", "Normal", "Thinking", "Verbose", "This session", "View"] {
            assert!(drawn.contains(&format!("\"text\":\"{row}\"")), "{name}: {row} is a row of the menu");
        }
        for button in ["Past sessions", "New chat", "Search", "Remote Control", "View mode"] {
            assert!(!drawn.contains(&format!("\"label\":\"{button}\"")), "{name}: {button} is no button of the header");
        }
        assert_eq!(drawn.matches("\"shortcut\":\"ctrl-o\"").count(), 1, "{name}: Ctrl+O is on one row");
        for keys in ["cmd-shift-f", "cmd-y", "cmd-shift-n"] {
            assert_eq!(drawn.matches(&format!("\"shortcut\":\"{keys}\"")).count(), 1, "{name}: {keys} is on one control");
        }
        assert!(!drawn.contains("\"label\":\"Rename\"") && !drawn.contains("\"label\":\"Fork\""), "{name}: no icon buttons for them");
    }
}

/// Sixteen rows in one column gave nothing to look for: the menu is in groups, each under its heading.
#[test]
fn the_more_menu_groups_its_rows_with_the_version_at_the_foot() {
    let rows = |c: &Chat| -> Vec<String> {
        let menu = wings_plugin::ui::tree_json(more_menu(c));
        menu["children"].as_array().unwrap()[1..].iter().map(|row| match (row["type"].as_str(), row["children"][0]["text"].as_str()) {
            (Some("Heading"), None) => "-".to_owned(),
            (Some("Heading"), Some(said)) => format!("# {said}"),
            (_, said) => said.unwrap_or_default().to_owned(),
        }).collect()
    };
    crate::claude_version::set_for_tests("2.1.329");
    chat::with(|c| {
        c.session = Session::default();
        (c.state, c.branch, c.home) = (State::Running, Some("main".into()), None);
        c.session.id = Some("s1".into());
        assert_eq!(rows(c), ["New chat", "Past sessions", "Search", "-", "# This session", "Rename", "Fork", "Switch branch", "Continue after a limit", "Remote Control", "-", "# View", "Normal", "Thinking", "Verbose", "-", "Chat settings", "# Claude Code 2.1.329"]);
        // Before there is a session, its group is out, heading and all.
        (c.state, c.branch, c.session.id) = (State::Starting, None, None);
        assert!(!rows(c).contains(&"# This session".to_owned()), "{:?}", rows(c));
    });
}

/// A thread's chat drawn in its coordinator's pane drops its own header: the pane's head names the thread, so a page has one.
#[test]
fn a_chat_drawn_in_anothers_pane_has_no_header_of_its_own() {
    use wings_plugin::ui::tree_json;
    let drawn = |in_pane: bool| {
        chat::with(|c| c.in_pane = in_pane);
        view().into_iter().map(|node| tree_json(node).to_string()).collect::<String>()
    };
    assert!(drawn(false).contains("\"text\":\"New chat\""), "the header's menu is there in a page of its own");
    assert!(!drawn(true).contains("\"text\":\"New chat\""), "and gone in a pane");
    chat::with(|c| c.in_pane = false);
}

/// The shortcuts that sat on header buttons keep working with the buttons gone: Wings clicks the first control of the page
/// whose `shortcut` matches, a row of a menu included, so each key must be on one control whose click does what the button did.
#[test]
fn the_shortcuts_of_the_moved_header_buttons_still_run_their_actions_from_the_menu() {
    use std::{cell::RefCell, rc::Rc};
    let calls = Rc::new(RefCell::new(Vec::<String>::new()));
    let kept = calls.clone();
    wings_plugin::host::testing::answer(move |method, _| {
        kept.borrow_mut().push(method.to_owned());
        Ok(serde_json::Value::Null)
    });
    let (tree, handlers) = chat::with(|c| {
        c.state = State::Running;
        c.session.id = Some("s1".into());
        c.session.working = false;
        wings_plugin::ui::export(vec![header(c)])
    });
    let by_key = |keys: &str| {
        find_node(&tree[0], &|n| n["props"]["shortcut"] == keys).unwrap_or_else(|| panic!("{keys} is on no control of the header: {tree}"))
    };
    // Search: the bar opens.
    chat::with(|c| c.search.open = false);
    let search = by_key("cmd-shift-f");
    assert!(handlers.call(search["props"]["onClick"].as_str().unwrap(), &serde_json::json!({})));
    assert!(chat::with(|c| c.search.open), "the search shortcut opens the bar from its row");
    chat::with(|c| c.search.open = false);
    // Past sessions asks Wings for its sheet; New chat starts one.
    let past = by_key("cmd-y");
    assert!(handlers.call(past["props"]["onClick"].as_str().unwrap(), &serde_json::json!({})));
    wings_plugin::task::block_on(async {});
    assert!(calls.borrow().iter().any(|method| method == "openHistory"), "{:?}", calls.borrow());
    let new = by_key("cmd-shift-n");
    assert_eq!(new["type"], "Button");
    assert!(new["props"]["onClick"].is_string(), "the New chat row has its click");
}

#[test]
fn an_ambient_task_is_not_counted_as_running_in_the_header_or_for_a_new_chat() {
    chat::with(|c| {
        c.state = chat::State::Running;
        c.session = Session::default();
        c.session.hear(&serde_json::json!({ "type": "system", "subtype": "background_tasks_changed", "tasks": [
            { "task_id": "w1", "task_type": "local_bash", "description": "Watch the dev server", "ambient": true },
        ] }));
        assert_eq!(crate::tasks_view::background(c), 0);
        assert!(!chat::in_use(c));
        c.session.hear(&serde_json::json!({ "type": "system", "subtype": "background_tasks_changed", "tasks": [
            { "task_id": "w1", "task_type": "local_bash", "description": "Watch the dev server", "ambient": true },
            { "task_id": "b1", "task_type": "local_bash", "description": "Build" },
        ] }));
        assert_eq!(crate::tasks_view::background(c), 1);
        assert!(chat::in_use(c));
        c.session = Session::default();
    });
}

/// Verbose with File reads off leaves a Read's picture out as it leaves its text, until you open the call.
#[test]
fn file_reads_off_leaves_a_reads_picture_out_in_verbose() {
    let mut read = call("r", "Read", Detail::Read(None), "");
    read.images = vec!["pabc".into()];
    let drawn = |opened: bool, detailed: bool| chat::with(|c| {
        c.detailed = detailed;
        wings_plugin::ui::tree_json(step(&read, opened, c)).to_string().contains("pabc")
    });
    assert!(drawn(true, true), "File reads on");
    assert!(!drawn(false, true), "File reads off");
    assert!(drawn(false, false), "Compact shows it under the line as before");
}

/// A shut run shows the pictures its reads gave back under its line while File reads is on, and not twice once opened.
#[test]
fn a_shut_run_shows_its_reads_pictures_under_its_line_when_file_reads_is_on() {
    let (mut a, mut b) = (call("a", "Read", Detail::Read(None), ""), call("b", "Read", Detail::Read(None), ""));
    (a.images, b.images) = (vec!["pone".into()], vec!["ptwo".into()]);
    let bash = call("c", "Bash", Detail::Command("ls".into()), "x");
    let tools = [&bash, &a, &b];
    let count = |c: &Chat, id: &str| wings_plugin::ui::tree_json(steps(0, &tools, c)).to_string().matches(id).count();
    chat::with(|c| {
        c.detailed = false;
        c.opens = crate::folds::Opens::default();
        c.open_steps.clear();
        c.open_outputs.clear();
        assert_eq!((count(c, "pone"), count(c, "ptwo")), (1, 1), "shut, File reads on");
        c.opens.set(Kind::Read, false);
        assert_eq!((count(c, "pone"), count(c, "ptwo")), (0, 0), "shut, File reads off");
        c.opens.set(Kind::Read, true);
        c.open_steps.insert(c.step_key(0));
        assert_eq!((count(c, "pone"), count(c, "ptwo")), (1, 1), "opened: under each call, not again under the line");
    });
}

/// The input of a Write as Claude Code 2.1.334 streamed it (`--include-partial-messages`, a real capture): the tool is in
/// the start event, the path arrives in pieces, then the content.
const WRITE_STREAM: [&str; 6] = ["", "{\"file_path\": \"/private", "/tmp/shop", "/hello.txt", "\", \"content\": \"hi there", "\"}"];

#[test]
fn a_tool_input_streaming_in_changes_the_working_line_once_per_label_and_not_per_delta() {
    let event = |event: serde_json::Value| serde_json::json!({ "type": "stream_event", "event": event });
    let drawn = |c: &Chat| {
        let mut nodes = Vec::new();
        newest_end(c, &mut nodes);
        nodes.into_iter().map(|node| wings_plugin::ui::tree_json(node).to_string()).collect::<Vec<_>>()
    };
    let trees = chat::with(|c| {
        c.state = State::Running;
        c.session = Session::default();
        c.session.working = true;
        // As `chat::hear` keeps the label the line shows: it changes only when the words do.
        let hear = |c: &mut Chat, line: serde_json::Value| {
            c.session.hear(&line);
            let doing = c.session.activity();
            if doing != c.doing.0 {
                c.doing = (doing, 1);
            }
            drawn(c)
        };
        let mut trees = vec![hear(c, event(serde_json::json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "tool_use", "id": "toolu_1", "name": "Write", "input": {} } })))];
        for piece in WRITE_STREAM {
            trees.push(hear(c, event(serde_json::json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "input_json_delta", "partial_json": piece } }))));
        }
        trees
    });
    let changes = trees.windows(2).filter(|pair| pair[0] != pair[1]).count();
    assert_eq!(changes, 1, "the line is redrawn when the path is known, not for each of {} deltas", WRITE_STREAM.len());
    assert!(trees[0].join("").contains("Writing a file") && trees.last().unwrap().join("").contains("Writing hello.txt"), "{:?}", trees.last());
}

/// A long command on the working line is cut short, so the Run in background button beside it stays whole: it pushed the
/// button past the column's edge, "Run ir" left.
#[test]
fn the_working_line_is_cut_short_beside_its_button() {
    let line = chat::with(|c| {
        c.state = State::Running;
        c.session = Session::default();
        c.session.working = true;
        c.doing = ("Running sh scripts/build.sh cargo test --manifest-path apps/native/C…".into(), 1);
        let mut nodes = Vec::new();
        newest_end(c, &mut nodes);
        nodes.into_iter().map(|node| wings_plugin::ui::tree_json(node)).collect::<Vec<_>>()
    });
    let tree = serde_json::Value::Array(line).to_string();
    assert!(tree.contains("\"truncate\":true"), "{tree}");
}

/// A thought between two runs of calls doesn't split them, in any view mode: a busy turn was a column of alternating
/// thought and run lines. In the run a thought is a row like a call's, its first line with a chevron, which opens to all of
/// it. Where thoughts start open (Thinking, and Verbose with Thinking ticked) the run that holds one starts open too.
#[test]
fn thoughts_sit_in_the_run_of_calls_around_them_in_every_view_mode() {
    let bash = |id: &str| Item::Tool(crate::session::Tool { id: id.into(), name: "Bash".into(), summary: String::new(), output: Some(("ok".into(), false)), detail: crate::session::Detail::Plain, input: Default::default(), images: Vec::new() });
    chat::with(|c| {
        c.session = Session::default();
        (c.detailed, c.show_thinking, c.shown) = (false, false, 100);
        c.opens = crate::folds::Opens::default();
        c.open_steps.clear();
        c.open_outputs.clear();
        c.session.set_rows(vec![Item::User("go".into()), Item::Thought("look first\nthen the parser".into(), 2_000), bash("a"), Item::Thought("then this".into(), 3_000), bash("b"), Item::Text("Done.".into())]);
        let page = page_text(c);
        assert!(page.contains("Ran 2 commands · thought for 5s"), "{page}");
        assert!(!page.contains("look first") && !page.contains("Ran 1 command"), "{page}");
        for (detailed, thinking) in [(false, true), (true, false)] {
            (c.detailed, c.show_thinking) = (detailed, thinking);
            let page = page_text(c);
            assert!(page.contains("Ran 2 commands · thought for 5s") && !page.contains("Ran 1 command") && !page.contains("Thought for"), "one run: {page}");
            assert!(page.contains("look first\\nthen the parser") && page.contains("then this"), "its thoughts open in it: {page}");
        }
        // Shut, a thought in an open run is its first line; open, its words show once, under the line.
        assert_eq!(page_text(c).matches("look first").count(), 1);
        c.opens.set(Kind::Thought, false);
        let page = page_text(c);
        assert!(page.contains("\"look first\"") && !page.contains("then the parser"), "{page}");
        (c.detailed, c.show_thinking, c.opens) = (false, false, crate::folds::Opens::default());
    });
}

/// A finished turn folds what Claude did on the way, its runs, under one "Worked for" line, which opens them where they
/// were. A progress note stays in view, small and muted on a trail under the line, so the answer is the only full-size text;
/// a reply on the way that answers something, with a list or more than one paragraph, stays full size, as an answer to the
/// first of two questions does. Verbose starts it open, and a turn still under way never folds.
#[test]
fn a_finished_turn_folds_its_steps_under_one_worked_for_line_with_its_notes_on_a_quiet_trail() {
    let bash = |id: &str| Item::Tool(crate::session::Tool { id: id.into(), name: "Bash".into(), summary: String::new(), output: Some(("ok".into(), false)), detail: crate::session::Detail::Plain, input: Default::default(), images: Vec::new() });
    let turn = |worked: bool| {
        let mut items = vec![Item::User("Round the discount in cents".into()), bash("a"), Item::Text("Each line is rounded first.".into()), bash("b"), Item::Text("Two places round:\n\n- the line\n- the total".into()), bash("c"), Item::Text("Totals round once now.".into())];
        items.extend(worked.then(|| Item::Worked(72_000, crate::spend::Spend::default())));
        items
    };
    let (tree, handlers) = chat::with(|c| {
        c.session = Session::default();
        (c.state, c.detailed, c.show_thinking, c.shown) = (State::Running, false, false, 100);
        c.open_steps.clear();
        c.session.set_rows(turn(true));
        let page = page_text(c);
        assert!(page.contains("Round the discount in cents") && page.contains("Totals round once now.") && page.contains("Worked for 1m 12s"), "{page}");
        assert!(!page.contains("Ran 1 command") && !page.contains("note"), "the steps are folded, and the line counts no notes: {page}");
        let (line, note, reply, answer) = (page.find("Worked for 1m 12s"), page.find("Each line is rounded first.").expect("the note stays in view"), page.find("Two places round").expect("the reply that answers stays"), page.find("Totals round once now.").expect("the answer"));
        assert!(line < Some(note) && note < reply && reply < answer, "the line, its note, then the replies in order: {page}");
        assert_eq!(page.matches("Worked for").count(), 1, "the footer doesn't say it again: {page}");
        wings_plugin::ui::export(vec![chat_page(c)])
    });
    let trail = find_node(&tree[0], &|node| node["props"]["quote"] == true && node.to_string().contains("Each line is rounded first.")).expect("the note on a trail");
    assert!(find_node(&trail, &|node| node["type"] == "Text" && node["props"]["size"] == "small" && node["props"]["tone"] == "muted").is_some(), "small and muted: {trail}");
    assert!(!trail.to_string().contains("Two places round"), "the reply that answers is full size: {trail}");
    // The line opens the work where it was, over the answer.
    let line = find_node(&tree[0], &|node| node["type"] == "ListButton" && node["props"]["title"] == "Show the work").expect("the line");
    assert!(handlers.call(line["props"]["onClick"].as_str().unwrap_or_default(), &serde_json::json!({})));
    chat::with(|c| {
        let page = page_text(c);
        let (work, note, answer) = (page.find("Ran 1 command").expect("the work opened"), page.find("Each line is rounded first.").expect("the note"), page.find("Totals round once now.").expect("the answer"));
        assert!(page.find("Worked for 1m 12s") < Some(work) && work < note && note < answer, "the line, then the work and the notes where they were: {page}");
        assert_eq!(page.matches("Ran 1 command").count(), 3, "{page}");
        assert!(page.contains("Hide the work"), "{page}");
        // Verbose starts it open, and a click there shuts it.
        c.open_steps.clear();
        c.detailed = true;
        assert!(page_text(c).contains("Ran 1 command"));
        c.detailed = false;
        // Under way, nothing folds.
        c.session.set_rows(turn(false));
        c.session.working = true;
        let page = page_text(c);
        assert!(page.contains("Ran 1 command") && !page.contains("Worked for"), "{page}");
        c.session.working = false;
    });
}

/// A chat read back from its transcript, as every chat is again after Wings or the chat plugin updates, folds its finished
/// turns as a live chat does: a transcript keeps no turn's end, so before none had its "Worked for" line and none folded.
/// The line times the turn from your message to its answer. A turn you stopped, and the turn still under way when the
/// transcript ends, aren't closed.
#[test]
fn a_chat_read_back_folds_each_turn_that_ended_with_an_answer() {
    let at = |s: u32| format!("2026-12-21T08:{:02}:{:02}.000Z", s / 60, s % 60);
    let you = |uuid: &str, s: u32, said: &str| serde_json::json!({ "type": "user", "uuid": uuid, "timestamp": at(s), "message": { "role": "user", "content": said } });
    let said = |uuid: &str, s: u32, words: &str| serde_json::json!({ "type": "assistant", "uuid": uuid, "timestamp": at(s), "message": { "id": uuid, "role": "assistant", "model": "claude-opus", "content": [{ "type": "text", "text": words }] } });
    let ran = |uuid: &str, s: u32, call: &str| {
        [
            serde_json::json!({ "type": "assistant", "uuid": format!("{uuid}-call"), "timestamp": at(s), "message": { "id": format!("{uuid}-call"), "role": "assistant", "model": "claude-opus", "content": [{ "type": "tool_use", "id": call, "name": "Bash", "input": { "command": "pnpm test" } }] } }),
            serde_json::json!({ "type": "user", "uuid": format!("{uuid}-out"), "timestamp": at(s + 2), "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": call, "content": "ok" }] } }),
        ]
    };
    let stopped = serde_json::json!({ "type": "user", "uuid": "stop", "timestamp": at(400), "message": { "role": "user", "content": [{ "type": "text", "text": "[Request interrupted by user]" }] } });
    let mut entries = vec![you("u1", 0, "Round the discount in cents"), said("a1", 5, "Reading the cart first.")];
    entries.extend(ran("r1", 10, "t1"));
    entries.push(said("a2", 72, "Totals round once now."));
    entries.push(you("u2", 300, "And the shipping line?"));
    entries.extend(ran("r2", 310, "t2"));
    entries.push(said("a3", 320, "Shipping isn't discounted."));
    entries.push(stopped);
    entries.push(you("u3", 500, "Check the tax too"));
    entries.extend(ran("r3", 505, "t3"));
    entries.push(said("a4", 530, "Tax rounds per line as well."));
    entries.push(you("u4", 600, "Write it up"));
    entries.extend(ran("r4", 605, "t4"));
    chat::with(|c| {
        c.session = Session::default();
        (c.state, c.detailed, c.show_thinking, c.shown) = (State::Running, false, false, 100);
        c.open_steps.clear();
        c.session.read_back(&entries);
        let under_way = c.session.take_in_read(&entries);
        assert!(under_way.is_none(), "the last turn has no answer yet, so nothing is left to close");
        let page = page_text(c);
        assert!(page.contains("Worked for 1m 12s") && page.contains("Worked for 30s"), "each answered turn has its line: {page}");
        // The prompt rail's mark previews the turn's first reply, before the conversation.
        let line = page.find("Worked for 1m 12s").expect("the first turn's line");
        let (note, answer) = (page[line..].find("Reading the cart first.").expect("the note on its trail"), page[line..].find("Totals round once now.").expect("the answer"));
        assert!(note < answer, "the line, its note, then the answer: {page}");
        assert_eq!(page.matches("Worked for").count(), 2, "the stopped turn and the one under way have none: {page}");
        assert_eq!(page.matches("Ran 1 command").count(), 2, "the two closed turns fold their runs, the other two show them: {page}");
        assert!(page.contains("Shipping isn't discounted."), "{page}");
    });
    // A turn that ends with its answer as the transcript ends is closed by whoever knows it is over.
    entries.truncate(entries.len() - 3);
    chat::with(|c| {
        c.session = Session::default();
        c.open_steps.clear();
        let last = c.session.take_in_read(&entries).expect("the last turn ended with an answer");
        c.session.end_read_turn(last);
        let page = page_text(c);
        assert!(page.contains("Worked for 1m 12s") && page.contains("Worked for 30s"), "{page}");
        assert_eq!(page.matches("Ran 1 command").count(), 1, "only the stopped turn shows its run: {page}");
    });
}

/// A turn Claude starts to answer a subagent's report or a message sent from elsewhere, a scheduled run or a background task
/// that ended, folds its work under the message or the line it starts after, and those stay out, its note on the trail.
#[test]
fn a_turn_that_answers_a_report_a_message_a_schedule_or_an_ended_task_folds_only_its_work() {
    let bash = || Item::Tool(crate::session::Tool { id: "a".into(), name: "Bash".into(), summary: String::new(), output: Some(("ok".into(), false)), detail: crate::session::Detail::Plain, input: Default::default(), images: Vec::new() });
    let report = Item::Report(crate::session::Report { from: "a1".into(), name: "general-purpose".into(), text: "Two callers round twice.".into(), note: None, call: "h1".into() });
    let note = Item::Note("From the agent in another tab".into(), "The tests pass on main.".into());
    let scheduled = Item::Divider("Scheduled run · 16:42".into());
    let ended = Item::Finished(crate::session::Finished { task: "b1".into(), call: "b0".into(), kind: "Command", description: "Run the tests".into(), status: "failed".into(), took: None, report: String::new() });
    for (message, said) in [(report, "Two callers round twice."), (note, "From the agent in another tab"), (scheduled, "Scheduled run · 16:42"), (ended, "Run the tests")] {
        chat::with(|c| {
            c.session = Session::default();
            (c.state, c.detailed, c.show_thinking, c.shown) = (State::Running, false, false, 100);
            c.open_steps.clear();
            c.session.set_rows(vec![
                Item::User("Audit the discount code".into()),
                Item::Text("An agent audits it.".into()),
                Item::Worked(6_000, Default::default()),
                message,
                bash(),
                Item::Text("Checking the callers first.".into()),
                Item::Text("One place is left to fix.".into()),
                Item::Worked(3_000, Default::default()),
            ]);
            let page = page_text(c);
            assert!(page.contains(said) && page.contains("One place is left to fix.") && page.contains("Worked for 3s"), "{page}");
            assert!(!page.contains("Ran 1 command"), "the steps are folded: {page}");
            let (line, note, answer) = (page.find("Worked for 3s"), page.find("Checking the callers first.").expect("the note stays on its trail"), page.find("One place is left to fix.").expect("the answer"));
            assert!(page.find(said) < line && line < Some(note) && note < answer, "the message, the line, its note, then the answer: {page}");
        });
        // A click on the note opens the steps, as one on the line does.
        let (tree, handlers) = chat::with(|c| wings_plugin::ui::export(vec![chat_page(c)]));
        fn row<'a>(node: &'a serde_json::Value, said: &str) -> Option<&'a str> {
            let inner = node["children"].as_array().into_iter().flatten().find_map(|child| row(child, said));
            inner.or_else(|| (node["type"] == "ListButton" && node.to_string().contains(said)).then(|| node["props"]["onClick"].as_str())?)
        }
        let click = tree.as_array().unwrap().iter().find_map(|node| row(node, "Checking the callers first.")).expect("the note takes a click").to_owned();
        assert!(handlers.call(&click, &serde_json::json!({})));
        chat::with(|c| assert!(page_text(c).contains("Ran 1 command"), "the steps show"));
    }
}

/// Under a turn's answer: Copy, Bookmark, Fork from here and Rewind to here, which go back to before your next message as
/// its own buttons do. The newest answer forks the session as it is, and has nothing after it to rewind.
#[test]
fn an_answer_can_be_forked_and_rewound_to_and_the_newest_forks_the_whole_session() {
    use crate::session::Prompt;
    chat::with(|c| {
        c.session = Session::default();
        (c.state, c.shown) = (State::Running, 100);
        c.session.id = Some("s1".into());
        c.session.set_rows(vec![Item::User("first".into()), Item::Text("One.".into()), Item::Worked(3_000, Default::default()), Item::User("second".into()), Item::Text("Two.".into()), Item::Worked(4_000, Default::default())]);
        c.session.prompts = vec![Prompt { at: 0, uuid: "m1".into(), parent: None }, Prompt { at: 3, uuid: "m2".into(), parent: None }];
        let foot = |at: usize| wings_plugin::ui::tree_json(item_node(at, c.session.row_at(at).unwrap(), c, true).unwrap()).to_string();
        let older = foot(2);
        assert!(older.contains("Copy this reply") && older.contains("Fork from here") && older.contains("Rewind to here"), "{older}");
        let newest = foot(5);
        assert!(newest.contains("Copy this reply") && newest.contains("Fork from here") && !newest.contains("Rewind to here"), "{newest}");
    });
}

/// A message Claude read while it worked steered the turn that ran, and says so over its bubble; one read after the turn
/// ended didn't.
#[test]
fn a_message_claude_read_while_it_worked_says_it_steered() {
    let mut session = Session::default();
    session.send("count to 400", &[], 1, 1);
    session.working = true;
    session.queue("then say done", Vec::new(), 1, 2);
    let uuid = session.queued[0].uuid.clone();
    session.hear(&serde_json::json!({ "type": "user", "isReplay": true, "uuid": uuid, "session_id": "s", "message": { "role": "user", "content": "then say done" } }));
    assert!(session.steered.contains(&uuid), "{:?}", session.steered);
    let (first, second, page) = chat::with(|c| {
        c.session = session;
        c.shown = 100;
        let drawn = |at: usize| wings_plugin::ui::tree_json(item_node(at, c.session.row_at(at).unwrap(), c, true).unwrap()).to_string();
        (drawn(0), drawn(1), page_text(c))
    });
    assert!(!first.contains("\"Steer\"") && second.find("\"Steer\"") < second.find("then say done"), "over its bubble: {second}");
    assert_eq!(page.matches("\"Steer\"").count(), 1, "only the message read mid-turn: {page}");
}

/// After Stop the turn ends on "You stopped it", with a stop mark. In a thread its project chat may have stopped it, so it
/// says only that it stopped.
#[test]
fn a_stopped_turn_says_you_stopped_it() {
    chat::with(|c| {
        c.session = Session::default();
        c.shown = 100;
        c.session.set_rows(vec![Item::User("count to 400".into()), Item::Stopped]);
        let page = page_text(c);
        assert!(page.contains("You stopped it"), "{page}");
        c.thread = Some(("project".into(), "thread".into()));
        let page = page_text(c);
        assert!(!page.contains("You stopped it") && page.contains("\"Stopped\""), "{page}");
        c.thread = None;
    });
}

/// Copy sits under the turn's answer only: under each progress note it made the notes look as finished as the answer.
#[test]
fn only_the_answer_of_a_turn_has_its_copy_button() {
    chat::with(|c| {
        c.session = Session::default();
        c.session.set_rows(vec![Item::User("go".into()), Item::Text("Checking the codes first.".into()), Item::Text("The filter needs the extra option.".into())]);
        c.shown = 100;
        let page = page_text(c);
        assert_eq!(page.matches("Copy this reply").count(), 2, "one button's label and title, under the answer: {page}");
    });
}

/// Twelve notes under one answer read as a wall: past four the last three stay, under a row that opens the rest, which is not
/// the row that opens the work.
#[test]
fn a_long_trail_of_notes_keeps_its_last_three_under_a_row_that_opens_the_rest() {
    let bash = |id: String| Item::Tool(crate::session::Tool { id, name: "Bash".into(), summary: String::new(), output: Some(("ok".into(), false)), detail: crate::session::Detail::Plain, input: Default::default(), images: Vec::new() });
    let turn = |notes: usize| {
        let mut items = vec![Item::User("go".into())];
        for n in 1..=notes {
            items.extend([bash(format!("t{n}")), Item::Text(format!("Note number {n}."))]);
        }
        items.extend([bash("last".into()), Item::Text("All done.".into()), Item::Worked(72_000, crate::spend::Spend::default())]);
        items
    };
    let shown = |page: &str| (1..=12).filter(|n| page.contains(&format!("Note number {n}."))).collect::<Vec<_>>();
    let press = |title: &str| {
        let (tree, handlers) = chat::with(|c| wings_plugin::ui::export(vec![chat_page(c)]));
        let row = find_node(&tree[0], &|node| node["type"] == "ListButton" && node["props"]["title"] == title).unwrap_or_else(|| panic!("no {title}"));
        assert!(handlers.call(row["props"]["onClick"].as_str().unwrap(), &serde_json::json!({})));
    };
    chat::with(|c| {
        c.session = Session::default();
        (c.state, c.detailed, c.show_thinking, c.shown) = (State::Running, false, false, 100);
        c.open_steps.clear();
        c.session.set_rows(turn(4));
        let page = page_text(c);
        assert_eq!(shown(&page), [1, 2, 3, 4], "four are few enough to show whole");
        assert!(!page.contains("earlier note"));
        c.session.set_rows(turn(12));
        let page = page_text(c);
        assert_eq!(shown(&page), [10, 11, 12]);
        assert!(page.contains("9 earlier notes"), "{page}");
    });
    press("Show the earlier notes");
    chat::with(|c| {
        let page = page_text(c);
        assert_eq!(shown(&page).len(), 12);
        assert!(!page.contains("Ran 1 command"), "the work stays folded: {page}");
    });
    press("Hide the earlier notes");
    chat::with(|c| assert_eq!(shown(&page_text(c)), [10, 11, 12]));
}

fn find_node(node: &serde_json::Value, found: &dyn Fn(&serde_json::Value) -> bool) -> Option<serde_json::Value> {
    if found(node) {
        return Some(node.clone());
    }
    node["children"].as_array()?.iter().find_map(|child| find_node(child, found))
}

/// Times what a streamed delta costs the page of a long session. `--ignored --nocapture` prints it.
#[test]
#[ignore]
fn bench_a_streamed_delta_in_a_long_session() {
    let tool = |n: usize| Item::Tool(crate::session::Tool { id: format!("t{n}"), name: "Bash".into(), summary: format!("ls {n}"), output: Some(("ok\n".repeat(20), false)), detail: crate::session::Detail::Plain, input: Default::default(), images: Vec::new() });
    let answer = |n: usize| Item::Text(format!("## Answer {n}\n\nThis is **bold** and `code` with a [link](https://example.com) and a list:\n\n- one\n- two\n- three\n\n```rust\nfn main() {{ println!(\"{n}\"); }}\n```\n"));
    chat::with(|c| {
        c.state = chat::State::Running;
        c.session.set_rows((0..2_000).flat_map(|n| [Item::User(format!("Prompt {n}")), tool(n), tool(n + 1), answer(n)]).collect());
        c.session.working = true;
        c.shown = PAGE;
        c.until = None;
    });
    let n = 150;
    let (mut built, mut exported, mut printed) = (std::time::Duration::MAX, std::time::Duration::MAX, std::time::Duration::MAX);
    let start = std::time::Instant::now();
    for i in 0..n {
        chat::with(|c| c.session.live.push_str(&format!("word{i} ")));
        let t = std::time::Instant::now();
        let page = view();
        built = built.min(t.elapsed());
        let t = std::time::Instant::now();
        let (json, _) = wings_plugin::ui::export(page);
        exported = exported.min(t.elapsed());
        let t = std::time::Instant::now();
        std::hint::black_box(json.to_string());
        printed = printed.min(t.elapsed());
    }
    let per = start.elapsed() / n;
    println!("[measure] fastest build {built:?}, export {exported:?}, print {printed:?}");
    let nodes = chat::with(|c| chat_page(c).count());
    println!("[measure] {per:?} per delta, {nodes} nodes in the page");
    chat::with(|c| (c.session.items.clear(), c.session.live.clear(), c.until = None));
}

/// Times the page of a long session with a checklist, and reading that session back as a reopened chat does.
/// `--ignored --nocapture` prints it.
#[test]
#[ignore]
fn bench_a_checklist_page() {
    let call = |id: String, name: &str, input: serde_json::Value| serde_json::json!({ "type": "assistant", "message": { "id": format!("m-{id}"), "content": [{ "type": "tool_use", "id": id, "name": name, "input": input }] } });
    let result = |id: String, said: String| serde_json::json!({ "type": "user", "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": id, "content": said }] } });
    let steps = |n: usize| {
        let todos: Vec<serde_json::Value> = (0..6)
            .map(|k| serde_json::json!({ "content": format!("Step {k} of turn {n}"), "activeForm": format!("Doing step {k} of turn {n}"), "status": if k < 2 { "completed" } else if k == 2 { "in_progress" } else { "pending" } }))
            .collect();
        vec![
            serde_json::json!({ "type": "user", "message": { "role": "user", "content": format!("Prompt {n}") } }),
            call(format!("w{n}"), "TodoWrite", serde_json::json!({ "todos": todos })),
            result(format!("w{n}"), "Todos have been modified successfully.".into()),
            call(format!("b{n}"), "Bash", serde_json::json!({ "command": format!("ls {n}") })),
            result(format!("b{n}"), "ok\n".repeat(400)),
            serde_json::json!({ "type": "assistant", "message": { "id": format!("a{n}"), "content": [{ "type": "text", "text": format!("Answer {n}") }] } }),
        ]
    };
    let lines: Vec<serde_json::Value> = (0..2_000).flat_map(steps).collect();
    let n = 20;
    let mut read = std::time::Duration::MAX;
    for _ in 0..n {
        let mut session = Session::default();
        let t = std::time::Instant::now();
        lines.iter().for_each(|line| session.take_in(line));
        read = read.min(t.elapsed());
    }
    println!("[measure] fastest read-back of {} lines: {read:?}", lines.len());
    chat::with(|c| {
        c.state = chat::State::Running;
        c.session = Session::default();
        lines.iter().for_each(|line| c.session.take_in(line));
        c.session.working = true;
        c.shown = PAGE;
        c.until = None;
    });
    for pane in [None, Some(crate::pane::Pane::Blocked)] {
        chat::with(|c| c.pane = pane);
        let mut built = std::time::Duration::MAX;
        for _ in 0..150 {
            let t = std::time::Instant::now();
            std::hint::black_box(view());
            built = built.min(t.elapsed());
        }
        let nodes = chat::with(|c| chat_page(c).count());
        println!("[measure] {pane:?}: fastest page build {built:?}, {nodes} nodes in the page");
    }
    chat::with(|c| (c.session = Session::default(), c.until = None, c.pane = None));
}

/// Times the page of a long session that reports its context, limits and cache with every message, with the usage popover
/// shut and open, and reading that session back. `--ignored --nocapture` prints it.
#[test]
#[ignore]
fn bench_a_usage_page() {
    let usage = serde_json::json!({ "input_tokens": 12, "cache_read_input_tokens": 40_000, "cache_creation": { "ephemeral_5m_input_tokens": 300 }, "output_tokens": 800 });
    let turn = |n: usize| {
        let at = |k: usize| format!("2026-11-18T10:{:02}:{:02}Z", n / 60 % 60, k * 10 + n % 6);
        vec![
            serde_json::json!({ "type": "user", "message": { "role": "user", "content": format!("Prompt {n}") }, "timestamp": at(0) }),
            serde_json::json!({ "type": "assistant", "message": { "id": format!("a{n}"), "content": [{ "type": "text", "text": format!("Answer {n}") }], "usage": usage }, "timestamp": at(1) }),
            serde_json::json!({ "type": "rate_limit_event", "rate_limit_info": { "unifiedWindows": { "five_hour": { "utilization": (n % 100) as f64 / 100.0, "resetsAt": 1_795_012_199.0 }, "seven_day": { "utilization": 0.3, "resetsAt": 1_795_363_199.0 } } } }),
        ]
    };
    let context = serde_json::json!({ "type": "control_response", "response": { "subtype": "success", "request_id": crate::session::CONTEXT, "response": { "totalTokens": 41_000, "maxTokens": 200_000 } } });
    let lines: Vec<serde_json::Value> = std::iter::once(context).chain((0..4_000).flat_map(turn)).collect();
    let n = 20;
    let mut read = std::time::Duration::MAX;
    for _ in 0..n {
        let mut session = Session::default();
        let t = std::time::Instant::now();
        lines.iter().for_each(|line| session.take_in(line));
        read = read.min(t.elapsed());
    }
    println!("[measure] fastest read-back of {} lines: {read:?}", lines.len());
    chat::with(|c| {
        c.state = chat::State::Running;
        c.session = Session::default();
        lines.iter().for_each(|line| c.session.take_in(line));
        c.shown = PAGE;
        c.until = None;
        c.usage_in_ring = true;
    });
    for open in [false, true] {
        chat::with(|c| c.usage_open = open);
        let mut built = std::time::Duration::MAX;
        for _ in 0..150 {
            let t = std::time::Instant::now();
            std::hint::black_box(view());
            built = built.min(t.elapsed());
        }
        let shown = wings_plugin::ui::tree_json(chat::with(|c| chat_page(c))).to_string();
        assert!(shown.contains("wk 30%"), "the numbers are drawn");
        println!("[measure] popover open {open}: fastest page build {built:?}");
    }
    chat::with(|c| (c.session = Session::default(), c.until = None, c.usage_open = false, c.usage_in_ring = false));
}

/// Times the page of a session with a request card open at its foot: a command to allow, two questions, a plan, and an MCP
/// server's form. `--ignored --nocapture` prints it.
#[test]
#[ignore]
fn bench_a_request_page() {
    let turn = |n: usize| {
        vec![
            serde_json::json!({ "type": "user", "message": { "role": "user", "content": format!("Prompt {n}") } }),
            serde_json::json!({ "type": "assistant", "message": { "id": format!("a{n}"), "content": [{ "type": "text", "text": format!("Answer {n}") }] } }),
        ]
    };
    let ask = |tool: &str, input: serde_json::Value| serde_json::json!({ "type": "control_request", "request_id": "r1", "request": { "subtype": "can_use_tool", "tool_name": tool, "input": input, "decision_reason": "Not allowed yet",
        "permission_suggestions": [{ "type": "addRules", "rules": [{ "toolName": "Bash" }], "behavior": "allow", "destination": "session" }] } });
    let option = |n: usize| serde_json::json!({ "label": format!("Option {n}"), "description": format!("What option {n} does") });
    let cards = [
        ("permission", ask("Bash", serde_json::json!({ "command": "cargo test --workspace" })), "Claude wants to run a command"),
        ("question", ask("AskUserQuestion", serde_json::json!({ "questions": [
            { "question": "Which one?", "header": "Pick", "multiSelect": false, "options": (0..4).map(option).collect::<Vec<_>>() },
            { "question": "Which ones?", "header": "Many", "multiSelect": true, "options": (0..4).map(option).collect::<Vec<_>>() }] })), "Something else"),
        ("plan", ask("ExitPlanMode", serde_json::json!({ "plan": "## Plan\n\n1. One\n2. Two\n3. Three" })), "Keep planning"),
        ("form", serde_json::json!({ "type": "control_request", "request_id": "r1", "request": { "subtype": "elicitation", "mcp_server_name": "shop", "message": "Pick a flavour.", "mode": "form",
            "requested_schema": { "type": "object", "properties": { "flavour": { "type": "string", "title": "Flavour", "enum": ["vanilla", "mint"] }, "scoops": { "type": "integer", "title": "Scoops" } }, "required": ["flavour"] } } }), "Request from shop"),
    ];
    for (name, card, shows) in cards {
        chat::with(|c| {
            c.state = chat::State::Running;
            c.session = Session::default();
            (0..2_000).flat_map(turn).for_each(|line| c.session.take_in(&line));
            c.session.take_in(&card);
            c.shown = PAGE;
            c.until = None;
        });
        let shown = wings_plugin::ui::tree_json(chat::with(|c| chat_page(c))).to_string();
        assert!(shown.contains(shows), "the {name} card is drawn");
        let mut built = std::time::Duration::MAX;
        for _ in 0..300 {
            let t = std::time::Instant::now();
            std::hint::black_box(view());
            built = built.min(t.elapsed());
        }
        println!("[measure] {name} card open: fastest page build {built:?}");
    }
    chat::with(|c| (c.session = Session::default(), c.until = None));
}

/// What Claude shares with `SendUserFile` is its own block with the caption, the pictures and a card for the other files,
/// and it is not one of the run's calls.
#[test]
fn shared_files_are_their_own_block_with_pictures_and_file_cards_and_not_in_the_steps() {
    crate::images::mark_file("/tmp/shots/a.png", true);
    crate::images::mark_file("/tmp/shots/b.png", true);
    let call = |id: &str, name: &str, input: serde_json::Value| serde_json::json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "id": id, "name": name, "input": input }] } });
    let result = |id: &str, said: &str| serde_json::json!({ "type": "user", "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": id, "content": said }] } });
    let tree = chat::with(|c| {
        c.state = State::Running;
        c.session = Session::default();
        c.session.hear(&call("b1", "Bash", serde_json::json!({ "command": "ls" })));
        c.session.hear(&result("b1", "ok"));
        c.session.hear(&call("s1", "SendUserFile", serde_json::json!({ "files": ["/tmp/shots/a.png", "/tmp/shots/b.png", "/tmp/shots/notes.md"], "caption": "Two shots and the notes", "display": "render", "status": "proactive" })));
        c.session.hear(&result("s1", "3 files delivered to user."));
        let tree = page_text(c);
        c.session = Session::default();
        tree
    });
    assert!(tree.contains("Two shots and the notes"), "{tree}");
    assert_eq!(tree.matches("\"Image\"").count(), 2, "{tree}");
    assert!(tree.contains("notes.md") && tree.contains("/tmp/shots") && tree.contains("Show in Finder") && tree.contains("Open"), "{tree}");
    // The run's line counts the Bash call alone.
    assert!(tree.contains("Ran 1 command") && !tree.contains("Used 1 tool"), "{tree}");
}

/// A picture Wings can't read (an older Wings, a file that is gone) is a file card, and a call that failed says so.
#[test]
fn a_shared_picture_wings_cannot_read_is_a_file_card_and_a_failed_share_says_why() {
    crate::images::mark_file("/tmp/shots/gone.png", false);
    let call = |id: &str| serde_json::json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "id": id, "name": "SendUserFile", "input": { "files": ["/tmp/shots/gone.png"], "caption": "The shot" } }] } });
    let failed = serde_json::json!({ "type": "user", "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": "s2", "is_error": true, "content": "No such file" }] } });
    let (running, card, error) = chat::with(|c| {
        c.state = State::Running;
        c.session = Session::default();
        c.session.hear(&call("s1"));
        let running = page_text(c);
        c.session.hear(&serde_json::json!({ "type": "user", "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": "s1", "content": "1 file delivered to user." }] } }));
        let card = page_text(c);
        c.session.hear(&call("s2"));
        c.session.hear(&failed);
        let error = page_text(c);
        c.session = Session::default();
        (running, card, error)
    });
    assert!(running.contains("Sharing 1 file") && running.contains("Spinner"), "{running}");
    assert!(card.contains("gone.png") && card.contains("Show in Finder") && !card.contains("\"Image\""), "{card}");
    assert!(error.contains("Couldn't share 1 file: No such file"), "{error}");
}

fn ended(n: usize, status: &str) -> Item {
    Item::Finished(Finished { task: format!("t{n}"), call: String::new(), kind: "Command", description: format!("Build {n}"), status: status.into(), took: Some(2000), report: String::new() })
}

fn allowed(n: usize) -> Item {
    Item::Allowed("this command in the subagent “Audit”".into(), format!("git push {n}"))
}

/// Where each block of what the page shows starts and ends, oldest first.
fn blocks_of(items: Vec<Item>) -> Vec<(usize, usize)> {
    chat::with(|c| {
        c.session = Session::default();
        c.session.set_rows(items);
        c.session.rows_by_hand();
        c.open_steps.clear();
        c.detailed = false;
        let end = end_of(c);
        let mut shown: Vec<(usize, usize)> = window(c, &c.session.walk(), end, 0).0.iter().map(|block| (block.start, block.end)).collect();
        shown.reverse();
        shown
    })
}

fn drawn(at: usize) -> String {
    chat::with(|c| {
        let end = c.session.items.len();
        wings_plugin::ui::tree_json(block_before(c, &c.session.walk(), end, at).1.unwrap().node).to_string()
    })
}

#[test]
fn a_run_of_ended_tasks_and_approvals_is_one_line_that_counts_them() {
    let items = vec![ended(1, "completed"), ended(2, "completed"), allowed(1), ended(3, "completed"), allowed(2)];
    assert_eq!(blocks_of(items), [(0, 5)]);
    let tree = drawn(0);
    assert!(tree.contains("3 background tasks finished · 2 approvals"), "{tree}");
    assert!(!tree.contains("Build 1"), "shut, the notices are not built: {tree}");
}

#[test]
fn a_notice_alone_is_not_a_group_of_one() {
    assert_eq!(blocks_of(vec![ended(1, "completed")]), [(0, 1)]);
    let tree = drawn(0);
    assert!(tree.contains("Command “Build 1” finished") && !tree.contains("background task"), "{tree}");
}

#[test]
fn a_failed_task_stays_a_line_of_its_own_between_two_folded_runs() {
    let items = vec![ended(1, "completed"), ended(2, "completed"), ended(3, "failed"), ended(4, "completed"), ended(5, "completed")];
    assert_eq!(blocks_of(items), [(0, 2), (2, 3), (3, 5)]);
    let tree = chat::with(|c| wings_plugin::ui::tree_json(item_node(2, c.session.row_at(2).unwrap(), c, true).unwrap())).to_string();
    assert!(tree.contains("Command “Build 3” failed"), "{tree}");
}

#[test]
fn an_auto_mode_block_that_waits_for_you_stays_shown_and_an_allowed_one_folds() {
    let said = "Auto mode blocked Bash: push";
    let tool = |id: &str| Tool { id: id.into(), name: "Bash".into(), summary: "git push".into(), output: None, detail: Detail::Command("git push".into()), input: Default::default(), images: Vec::new() };
    let items = vec![ended(1, "completed"), ended(2, "completed"), Item::Tool(tool("t1")), Item::Notice(said.into()), ended(3, "completed"), ended(4, "completed")];
    let shown = chat::with(|c| {
        c.session = Session::default();
        c.session.set_rows(items);
        c.session.rows_by_hand();
        c.open_steps.clear();
        crate::blocked::keep(&mut c.session, crate::blocked::of(said, &tool("t1"), 1));
        let end = end_of(c);
        let mut shown: Vec<(usize, usize)> = window(c, &c.session.walk(), end, 0).0.iter().map(|block| (block.start, block.end)).collect();
        shown.reverse();
        shown
    });
    assert_eq!(shown, [(0, 2), (2, 3), (3, 4), (4, 6)], "the waiting block is its own row");
    chat::with(|c| c.session.blocked[0].allowed = Some(5));
    let shown = chat::with(|c| {
        let end = end_of(c);
        let mut shown: Vec<(usize, usize)> = window(c, &c.session.walk(), end, 0).0.iter().map(|block| (block.start, block.end)).collect();
        shown.reverse();
        shown
    });
    assert_eq!(shown, [(0, 2), (2, 3), (3, 6)], "once allowed, it folds with the tasks after it");
}

#[test]
fn a_click_on_the_line_opens_the_notices_as_they_are_drawn_alone() {
    blocks_of(vec![ended(1, "completed"), ended(2, "completed")]);
    let (tree, handlers) = chat::with(|c| wings_plugin::ui::export(vec![quiet_run(&c.session.walk(), 0, 2, c)]));
    assert!(!tree.to_string().contains("Build 1"), "{tree}");
    let fold = tree[0].clone();
    assert!(handlers.call(fold["props"]["onOpenChange"].as_str().unwrap_or_default(), &serde_json::json!({})), "{tree}");
    assert!(chat::with(|c| c.open_steps.contains(&c.step_key(0))));
    let opened = chat::with(|c| wings_plugin::ui::tree_json(quiet_run(&c.session.walk(), 0, 2, c))).to_string();
    for said in ["Command “Build 1” finished", "Command “Build 2” finished", "2 background tasks finished"] {
        assert!(opened.contains(said), "{said} in {opened}");
    }
}

/// The header's pane buttons, the docked pane and the account ring, driven as Wings does: through the page's handlers.
mod panes {
    use serde_json::{Value, json};
    use wings_plugin::{host::AccountChoice, ui::tree_json};

    use super::*;
    use crate::pane::{self, Pane};

    fn find<'a>(node: &'a Value, label: &str) -> Option<&'a Value> {
        if matches!(node["type"].as_str(), Some("Button" | "ListRow" | "ListButton")) && node["props"]["label"] == label {
            return Some(node);
        }
        node["children"].as_array()?.iter().find_map(|child| find(child, label))
    }

    fn has(label: &str) -> bool {
        let (tree, _) = chat::with(|c| wings_plugin::ui::export(vec![chat_page(c)]));
        find(&tree[0], label).is_some()
    }

    fn click(label: &str) {
        let (tree, handlers) = chat::with(|c| wings_plugin::ui::export(vec![chat_page(c)]));
        let button = find(&tree[0], label).unwrap_or_else(|| panic!("no {label} button"));
        let id = button["props"]["onClick"].as_str().expect("a click handler");
        assert!(handlers.call(id, &json!({})));
    }

    fn variant(label: &str) -> String {
        let (tree, _) = chat::with(|c| wings_plugin::ui::export(vec![chat_page(c)]));
        find(&tree[0], label).expect("the button")["props"]["variant"].as_str().unwrap_or_default().to_owned()
    }

    fn account(name: Option<&str>, email: &str, current: bool) -> AccountChoice {
        AccountChoice { name: name.map(str::to_owned), email: Some(email.to_owned()), signed_in: true, current, promotion: None }
    }

    fn reset() {
        chat::with(|c| {
            (c.pane, c.pane_width, c.pane_narrow, c.usage_open) = (None, None, None, false);
            c.accounts.clear();
            c.cwd = "/shop".into();
            c.session = Session::default();
        });
    }

    fn with_changes() {
        chat::with(|c| c.session.edits.heard_counts(18, 6));
    }

    /// Claude's checklist, as its TodoWrite call says it.
    fn checklist(todos: Value) {
        chat::with(|c| c.session.hear(&json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "id": "todos", "name": "TodoWrite", "input": { "todos": todos } }] } })));
    }

    fn with_todos() {
        let todo = |id: &str, status: &str| json!({ "content": format!("Step {id}"), "activeForm": format!("Doing step {id}"), "status": status });
        checklist(json!([todo("1", "completed"), todo("2", "completed"), todo("3", "pending")]));
    }

    /// The pane's head has a + menu: a new terminal, the changes while there are some, and each other pane with something to
    /// show, which opens in the pane's place.
    #[test]
    fn the_panes_plus_menu_adds_a_terminal_the_changes_or_another_pane() {
        fn menu(node: &Value) -> Option<&Value> {
            if node["type"] == "Menu" && node["children"][0]["props"]["label"] == "Add to the pane" {
                return Some(node);
            }
            node["children"].as_array()?.iter().find_map(menu)
        }
        reset();
        with_block();
        with_changes();
        with_helper();
        pane::show(Pane::Blocked);
        let (tree, _) = chat::with(|c| wings_plugin::ui::export(vec![chat_page(c)]));
        let rows: Vec<&Value> = menu(&tree[0]).expect("the + menu")["children"].as_array().unwrap().iter().skip(1).collect();
        let said: Vec<String> = rows.iter().map(|row| row["children"][0]["text"].as_str().unwrap_or_default().to_owned()).collect();
        assert_eq!(said, ["New terminal", "Changes", "Side chat"], "the pane in front isn't offered again");
        reset();
    }

    fn with_helper() {
        let agent = Item::Tool(crate::session::Tool { id: "a1".into(), name: "Agent".into(), summary: "Survey the callers".into(), output: Some(("Found 3 callers".into(), false)), detail: Detail::Plain, input: Default::default(), images: Vec::new() });
        chat::with(|c| {
            c.session.push_row(agent);
        });
    }

    #[test]
    fn each_header_button_shows_only_with_something_to_open_and_is_lit_while_its_pane_is_open() {
        reset();
        for label in ["Changes", "Tasks", "Helpers", "Blocked"] {
            assert!(!has(label), "{label} has nothing yet");
        }
        with_changes();
        with_todos();
        with_helper();
        with_block();
        for label in ["Changes", "Tasks", "Helpers", "Blocked"] {
            assert!(has(label), "{label} has something");
            assert_eq!(variant(label), "ghost");
        }
        click("Blocked");
        assert_eq!(variant("Blocked"), "secondary", "lit while its pane is open");
        assert_eq!(variant("Changes"), "ghost");
        click("Blocked");
        assert_eq!(chat::with(|c| c.pane), None, "a second click shuts it");
        assert_eq!(variant("Blocked"), "ghost");
    }

    #[test]
    fn one_pane_is_open_at_a_time() {
        reset();
        with_changes();
        with_block();
        with_helper();
        click("Changes");
        click("Blocked");
        assert_eq!(chat::with(|c| c.pane), Some(Pane::Blocked));
        assert_eq!(variant("Changes"), "ghost");
        assert_eq!(variant("Blocked"), "secondary");
    }

    #[test]
    fn the_widen_button_toggles_400_and_640() {
        reset();
        with_block();
        click("Blocked");
        assert_eq!(chat::with(|c| pane::width_of(c)), 400);
        click("Make the pane wider");
        assert_eq!(chat::with(|c| pane::width_of(c)), 640);
        click("Make the pane narrower");
        assert_eq!(chat::with(|c| pane::width_of(c)), 400);
    }

    #[test]
    fn the_changes_button_opens_the_diff_viewer_and_no_pane() {
        reset();
        with_changes();
        let calls = crate::uncommitted::tests::fake_repo();
        click("Changes");
        wings_plugin::task::block_on(async {});
        assert_eq!(chat::with(|c| c.pane), None, "the viewer is the way in, not a pane");
        assert!(calls.borrow().iter().any(|(method, params)| method == "openDiff" && params["allowNewComments"] == true));
    }

    #[test]
    fn a_pane_whose_content_went_is_not_drawn() {
        reset();
        with_block();
        click("Blocked");
        chat::with(|c| c.session.blocked.clear());
        assert!(chat::with(|c| pane::open(c)).is_none());
        assert!(!has("Blocked"));
    }

    /// The checklist is drawn from the session's frames: the one under way reads as its "while running" wording, and
    /// `/clear` takes the checklist away.
    #[test]
    fn the_checklist_reads_its_running_wording_and_goes_with_a_clear() {
        reset();
        checklist(json!([{ "content": "Write the test", "activeForm": "Writing the test", "status": "in_progress" }, { "content": "Run it", "status": "pending" }]));
        chat::with(|c| c.session.working = true);
        let page = chat::with(|c| page_text(c));
        assert!(page.contains("Writing the test") && page.contains("Run it") && !page.contains("\"Write the test\""), "{page}");
        chat::with(|c| c.session.hear(&json!({ "type": "conversation_reset", "new_conversation_id": "s2" })));
        assert!(!has("Tasks"));
    }

    #[test]
    fn a_page_too_narrow_for_both_shows_the_pane_in_place_of_the_chat_and_its_close_brings_the_chat_back() {
        reset();
        chat::with(|c| c.session.set_rows(vec![Item::User("Fix the build".into()), Item::Text("A long reply".into())]));
        with_block();
        click("Blocked");
        pane::set_narrow(false);
        assert!(chat::with(|c| page_text(c)).contains("A long reply"));
        pane::set_narrow(true);
        assert!(chat::with(|c| pane::replaces_chat(c)));
        assert!(!has("Make the pane wider"), "no widening when the pane has the whole page");
        click("Close");
        assert!(!chat::with(|c| pane::replaces_chat(c)));
        assert!(chat::with(|c| page_text(c)).contains("A long reply"));
    }

    #[test]
    fn the_ring_opens_a_popover_with_the_accounts_and_the_three_limits() {
        reset();
        chat::with(|c| {
            c.accounts = vec![account(None, "me@work.test", true), account(Some("home"), "me@home.test", false)];
            c.session.conversation.set_usage(Some((34_000, 100_000)), &[("5h", 12, Some(1_000_000)), ("7d", 61, Some(1_000_000))]);
        });
        assert!(has("Account and limits"));
        assert!(!chat::with(|c| page_text(c)).contains("This week"), "closed until clicked");
        click("Account and limits");
        assert_eq!(variant("Account and limits"), "secondary");
        let page = chat::with(|c| page_text(c));
        for want in ["me@work.test", "me@home.test", "This chat", "How much Claude can keep in mind", "Next 5 hours", "This week"] {
            assert!(page.contains(want), "the popover says {want}: {page}");
        }
    }

    /// The usage dialog said it, and the card one click away didn't.
    #[test]
    fn the_rings_popover_shows_a_usage_promotion_on_both_limits_and_until_when() {
        let at = |iso: &str| wings_plugin::format::parse_time(iso).unwrap();
        let shown = |now: &str, week: &str, provider: Option<&str>| {
            reset();
            wings_plugin::host::testing::set_now(at(now));
            chat::with(|c| {
                let holidays = wings_plugin::host::Promotion { label: "2x".into(), partial_label: Some("Up to 2x".into()), from: at("2026-12-21T19:00:00Z"), to: at("2027-01-04T00:00:00Z") };
                c.accounts = vec![AccountChoice { promotion: Some(holidays), ..account(None, "me@work.test", true) }];
                c.session.conversation.set_usage(Some((34_000, 100_000)), &[("5h", 42, Some(at("2026-12-29T13:50:00Z") as u64)), ("7d", 60, Some(at(week) as u64))]);
                (c.usage_open, c.provider) = (true, provider.map(str::to_owned));
            });
            let page = chat::with(|c| page_text(c));
            chat::with(|c| (c.usage_open, c.provider) = (false, None));
            page
        };
        let on = shown("2026-12-29T12:45:00Z", "2027-01-03T12:00:00Z", None);
        for want in ["On the first 1x, 84% used", "On the second 1x, 20% used", "\"2x\"", "\"Up to 2x\"", "Up to 2x usage until Jan 4 at 00:00"] {
            assert!(on.contains(want), "the popover says {want}: {on}");
        }
        assert_eq!(on.matches("\"parts\":2").count(), 2, "{on}");
        // A week that began before the promotion keeps one line, and its badge.
        let early = shown("2026-12-22T12:45:00Z", "2026-12-27T12:00:00Z", None);
        assert_eq!((early.matches("\"parts\":2").count(), early.matches("\"Up to 2x\"").count()), (1, 1), "{early}");
        for none in [shown("2027-01-04T00:00:00Z", "2027-01-10T12:00:00Z", None), shown("2026-12-29T12:45:00Z", "2027-01-03T12:00:00Z", Some("opencode/opencode"))] {
            assert!(none.contains("Next 5 hours") && !none.contains("2x"), "{none}");
        }
    }

    fn ring_text() -> String {
        let (tree, _) = chat::with(|c| wings_plugin::ui::export(vec![chat_page(c)]));
        find(&tree[0], "Account and limits").expect("the ring").to_string()
    }

    fn ring_numbers_scene(on: bool, narrow: bool) {
        reset();
        chat::with(|c| {
            c.accounts = vec![account(None, "me@work.test", true)];
            c.session.conversation.set_usage(Some((34_000, 100_000)), &[("5h", 12, Some(1_000_000)), ("7d", 61, Some(1_000_000))]);
            c.usage_in_ring = on;
            c.narrow = narrow.then_some(true);
        });
    }

    fn ring_numbers_end() {
        let _ = crate::prefs::usage_in_ring().set(false);
        chat::with(|c| (c.usage_in_ring, c.narrow) = (false, None));
    }

    #[test]
    fn the_ring_shows_no_numbers_until_the_setting_is_on() {
        ring_numbers_scene(false, false);
        let ring = ring_text();
        assert!(!ring.contains("5h 12%") && !ring.contains("wk 61%") && !ring.contains("\"Text\""), "{ring}");
        assert!(ring.contains("icon-sm"), "{ring}");
        ring_numbers_end();
    }

    #[test]
    fn the_ring_shows_the_chat_and_both_limits_when_on() {
        ring_numbers_scene(true, false);
        let ring = ring_text();
        assert!(ring.contains("34% · 5h 12% · wk 61%"), "{ring}");
        assert!(!ring.contains("icon-sm"), "{ring}");
        ring_numbers_end();
    }

    #[test]
    fn a_tight_header_shows_only_the_chats_percent() {
        ring_numbers_scene(true, true);
        let ring = ring_text();
        assert!(ring.contains("34%") && !ring.contains("5h 12%") && !ring.contains("wk"), "{ring}");
        ring_numbers_end();
    }

    #[test]
    fn the_popover_switch_turns_the_numbers_on() {
        ring_numbers_scene(false, false);
        let _ = crate::prefs::usage_in_ring().set(false);
        click("Account and limits");
        fn switch(node: &Value) -> Option<&Value> {
            if node["type"] == "Checkbox" && node["props"]["label"] == "Show numbers in the top row" {
                return Some(node);
            }
            node["children"].as_array()?.iter().find_map(switch)
        }
        let (tree, handlers) = chat::with(|c| wings_plugin::ui::export(vec![chat_page(c)]));
        let id = switch(&tree[0]).expect("the switch")["props"]["onChange"].as_str().expect("a handler").to_owned();
        let listened = std::rc::Rc::new(std::cell::Cell::new(None));
        let heard = listened.clone();
        crate::prefs::usage_in_ring().on_change(move |on| heard.set(Some(*on)));
        assert!(handlers.call(&id, &json!({ "checked": true })));
        assert_eq!(listened.get(), Some(true), "the switch writes the setting");
        ring_numbers_end();
    }

    #[test]
    fn the_ring_is_not_there_with_no_account_and_no_number() {
        reset();
        assert!(!has("Account and limits"));
    }

    fn helper(id: &str, summary: &str, done: bool) -> Item {
        let output = done.then(|| ("Async agent launched successfully. (This tool result is internal metadata)".to_owned(), false));
        Item::Tool(crate::session::Tool { id: id.into(), name: "Agent".into(), summary: summary.into(), output, detail: Detail::Plain, input: Default::default(), images: Vec::new() })
    }

    #[test]
    fn the_helpers_button_says_how_many_run_and_the_pane_lists_those_first_then_the_newest() {
        reset();
        chat::with(|c| {
            c.session.items.extend([helper("a1", "Oldest done", true), helper("a2", "First running", false), helper("a3", "Newest done", true), helper("a4", "Second running", false)]);
            c.session.rows_by_hand();
        });
        let face = chat::with(|c| tree_json(pane::strip(c, false).expect("the strip")).to_string());
        assert!(face.contains("2 running"), "the button says how many run: {face}");
        assert!(face.contains("working"), "with a working dot: {face}");
        // The pill folds and unfolds the strip over the message box, not a pane.
        let tip = |label: &str| {
            let (tree, _) = chat::with(|c| wings_plugin::ui::export(vec![chat_page(c)]));
            find(&tree[0], label).expect("the pill")["props"]["title"].as_str().unwrap_or_default().to_owned()
        };
        assert_eq!(tip("Helpers"), "Show the helpers above the message box. 4 helpers Claude started, 2 running");
        assert!(!chat::with(|c| page_text(c)).contains("Second running"), "folded: the rows aren't drawn");
        click("Helpers");
        assert_eq!(chat::with(|c| c.pane), None, "no pane opens");
        assert_eq!(variant("Helpers"), "secondary", "lit while the strip is open");
        assert_eq!(tip("Helpers"), "Hide the helpers above the message box. 4 helpers Claude started, 2 running");
        let page = chat::with(|c| page_text(c));
        let at = |name: &str| page.find(name).unwrap_or_else(|| panic!("{name} is listed: {page}"));
        assert!(at("Working · 2") < at("First running") && at("First running") < at("Finished · 2"), "{page}");
        assert!(!page.contains("Newest done"), "the finished ones are one line until it is unfolded: {page}");
        click("List the finished helpers");
        let page = chat::with(|c| page_text(c));
        assert!(page.contains("Newest done") && page.find("Newest done") < page.find("Oldest done"), "the newest finished first: {page}");
        // A row each: no result (a background helper's is only Claude Code's receipt) and no button per helper.
        assert!(!page.contains("Async agent launched") && !page.contains("Open its chat"), "{page}");
        click("Helpers");
        assert!(!chat::with(|c| page_text(c)).contains("Second running"), "a second click folds it");
    }

    #[test]
    fn once_every_helper_is_done_the_button_says_how_many_there_were() {
        reset();
        chat::with(|c| {
            c.session.items.extend([helper("a1", "One", true), helper("a2", "Two", true)]);
            c.session.rows_by_hand();
        });
        let face = chat::with(|c| tree_json(pane::strip(c, false).expect("the strip")).to_string());
        assert!(face.contains("2 helpers") && !face.contains("running"), "{face}");
    }

    /// A call auto mode blocked, which the Blocked pane lists.
    fn with_block() {
        chat::with(|c| {
            c.session.blocked.push(crate::blocked::Blocked {
                tool_id: "b1".into(),
                notice: "Auto mode blocked this command".into(),
                summary: "git push origin main".into(),
                approval: "I meant it".into(),
                allowed: None,
                dismissed: false,
                at: 1,
                subagent: None,
                helper: None,
                rule: None,
                refused: None,
                call: "Bash\ngit push origin main".into(),
                retried: false,
                pass: Vec::new(),
                again: None,
            })
        });
    }

    #[test]
    fn a_blocked_call_gets_a_top_row_button_whose_pane_allows_it() {
        reset();
        with_block();
        let face = chat::with(|c| tree_json(pane::strip(c, false).expect("the strip")).to_string());
        assert!(face.contains("1 blocked"), "{face}");
        click("Blocked");
        assert_eq!(chat::with(|c| c.pane), Some(Pane::Blocked));
        let page = chat::with(|c| page_text(c));
        assert!(page.contains("git push origin main") && page.contains("Allow and retry"), "{page}");
        // Dismissed, nothing waits and the button goes.
        chat::with(|c| c.session.blocked[0].dismissed = true);
        assert!(!has("Blocked"));
    }

    /// The card of where the chat works floated over the pane and hid most of it. Where both fit beside the conversation the
    /// page is set in for the card; where they don't, the pane shows and the header's button brings the card in its place.
    #[test]
    fn the_place_card_never_covers_the_pane() {
        const PLACE: &str = "Where this chat works";
        reset();
        with_block();
        crate::branch::show(true);
        let float = || {
            let (tree, _) = chat::with(|c| wings_plugin::ui::export(vec![chat_page(c)]));
            let split = find_node(&tree[0], &|node| node["type"] == "Split" && node["props"]["float"] == true).expect("the page's split");
            let card = split["children"][1]["children"].as_array().is_some_and(|end| !end.is_empty());
            (split["props"]["insetBelow"].as_u64().unwrap(), split["props"]["insetColumn"].as_u64(), card)
        };
        let (from, column, card) = float();
        assert_eq!((column, card), (Some(1), true), "with no pane the card floats and nothing moves");
        chat::set_narrow(false, true);
        click("Blocked");
        assert_eq!(float(), (from, None, true), "both fit: the page is set in by the card's width");
        chat::set_narrow(false, false);
        assert!(!float().2, "no room for both: the pane shows alone");
        assert_eq!(variant(PLACE), "ghost");
        click(PLACE);
        assert_eq!(chat::with(|c| c.pane), None, "the button brings the card in the pane's place");
        assert!(float().2);
        assert_eq!(variant(PLACE), "secondary");
        click(PLACE);
        assert!(!float().2);
    }

    #[test]
    fn the_pane_docks_with_no_line_beside_its_card() {
        reset();
        with_block();
        click("Blocked");
        let (tree, _) = chat::with(|c| wings_plugin::ui::export(vec![chat_page(c)]));
        let split = find_node(&tree[0], &|node| node["type"] == "Split" && node["props"]["minRest"] == crate::pane::CHAT_LEAST).expect("the pane's split");
        assert_eq!(split["props"]["dock"], true);
        assert_eq!(split["props"]["hairline"], false, "the pane is a card with its own edge");
    }

    /// The conversation and the message box are centred columns of the chosen width; the pane's split is told that width so
    /// opening the pane doesn't move them (Wings centres them in what the pane leaves otherwise). The width is the column's and
    /// the 14 points of the page's padding on each side.
    #[test]
    fn the_pane_split_keeps_the_centred_column_clear_of_the_pane() {
        reset();
        with_block();
        click("Blocked");
        for (width, column) in [("reading", crate::view::COLUMN), ("wide", 1000), ("full", 4000)] {
            chat::with(|c| c.chat_width = width.to_owned());
            let (tree, _) = chat::with(|c| wings_plugin::ui::export(vec![chat_page(c)]));
            let split = find_node(&tree[0], &|node| node["type"] == "Split" && node["props"]["minRest"] == crate::pane::CHAT_LEAST).expect("the pane's split");
            assert_eq!(split["props"]["insetColumn"], column + 28, "{width}");
            assert_eq!(split["props"]["insetLeast"], 508, "{width}");
        }
    }

    #[test]
    fn a_page_too_narrow_for_the_headers_words_keeps_it_to_icons_and_counts() {
        reset();
        with_todos();
        with_helper();
        chat::with(|c| c.narrow = None);
        let header_text = || chat::with(|c| tree_json(header(c)).to_string());
        assert!(header_text().contains("1 helper"), "{}", header_text());
        let (tree, handlers) = chat::with(|c| wings_plugin::ui::export(vec![chat_page(c)]));
        let full = chat::with(|c| crate::view::head_full(c));
        let split = find_node(&tree[0], &|node| node["type"] == "Split" && node["props"]["collapseBelow"] == full).expect("a split that measures the page");
        assert_eq!(split["props"]["pinned"], true, "the usage card still opens in a narrow page");
        assert!(handlers.call(split["props"]["onNarrow"].as_str().expect("its handler"), &json!({ "narrow": true })));
        let tight = header_text();
        chat::with(|c| c.narrow = None);
        let said = |words: &str| tight.contains(&format!("\"text\":\"{words}\""));
        assert!(!said("1 helper") && !said("2 of 3"), "icons and counts: {tight}");
        assert!(said("2/3") && said("1"), "{tight}");
    }

    /// The page is `width` points wide: every split that measures it hears so, as the app tells each one whose width crosses
    /// its `collapseBelow`. The docked columns' splits measure what the conversation leaves, so they are left out.
    fn measured_at(width: u64) {
        fn walk(node: &serde_json::Value, found: &mut Vec<(u64, String)>) {
            let props = &node["props"];
            if node["type"] == "Split" && props["dock"] != true {
                if let (Some(below), Some(handler)) = (props["collapseBelow"].as_u64(), props["onNarrow"].as_str()) {
                    found.push((below, handler.to_owned()));
                }
            }
            for child in node["children"].as_array().into_iter().flatten() {
                walk(child, found);
            }
        }
        let (tree, handlers) = chat::with(|c| wings_plugin::ui::export(vec![chat_page(c)]));
        let mut found = Vec::new();
        walk(&tree[0], &mut found);
        for (below, handler) in found {
            assert!(handlers.call(&handler, &json!({ "narrow": width < below })));
        }
    }

    /// Short of room, the header drops its least needed words first: the plugins' status, and only then the strip's. It dropped
    /// them all at once, the checklist's and the helpers' words with them, where only the status was too wide.
    #[test]
    fn a_header_short_of_room_drops_the_status_before_the_strips_words() {
        reset();
        with_todos();
        with_helper();
        chat::with(|c| {
            c.folder = "shop".into();
            c.branch = Some("feature/1972-round-the-discount-once-per-order".into());
            c.session.mods.status.insert("feedback".into(), "46 open · 3 high · 12 new this week".into());
        });
        let [full, chip, narrowest] = chat::with(|c| crate::view::head_at(c));
        assert!(full > chip && chip >= narrowest, "{full} {chip} {narrowest}");
        let header_text = || chat::with(|c| tree_json(header(c)).to_string());
        let said = |header: &str, words: &str| header.contains(&format!("\"text\":\"{words}\""));
        // In words, not only in a hover.
        let shows_status = |header: &str| header.contains("\"text\":\"feedback · 46 open");
        // Between the full header and the step only the status is an icon, and the one button of where the chat works stays.
        measured_at(u64::from(chip + (full - chip) / 2));
        let wider = header_text();
        assert!(!shows_status(&wider) && said(&wider, "2 of 3") && wider.contains("\"type\":\"Badge\"") && wider.contains("\"label\":\"Where this chat works\""), "{wider}");
        // Narrower than the step, all of it keeps to icons and counts, and wide enough, all is spelled out.
        measured_at(u64::from(narrowest - 1));
        let narrow = header_text();
        assert!(said(&narrow, "2/3") && !said(&narrow, "1 helper"), "{narrow}");
        measured_at(u64::from(full));
        let wide = header_text();
        assert!(shows_status(&wide) && said(&wide, "2 of 3"), "{wide}");
        chat::with(|c| (c.narrow, c.head_narrow) = (None, [None; 2]));
    }

    /// The plugins' status stands in the header as its own text, cut to about 240 points of characters. In a box at most 240
    /// points wide, a shorter line took all 240 while the header was measured with the line's own width, and the strip's last
    /// button ran under the next one.
    #[test]
    fn the_plugins_status_is_as_wide_as_its_words() {
        reset();
        let status = |said: &str| {
            chat::with(|c| {
                c.session.mods.status.clear();
                c.session.mods.status.insert("repo-docs".into(), said.into());
            });
            let header = chat::with(|c| tree_json(header(c)));
            find_node(&header, &|node| node["props"]["title"].as_str().is_some_and(|title| title.starts_with("repo-docs · "))).expect("the status")
        };
        let short = status("indexing docs 0% (0/301)");
        assert_eq!(short["type"], "Text", "no box round it: {short}");
        assert!(short.to_string().contains("\"text\":\"repo-docs · indexing docs 0% (0/301)\""), "{short}");
        let long = status("indexing docs 30% (90/301), embedding the changed ones");
        assert!(long.to_string().contains("\"text\":\"repo-docs · indexing docs 30% (90/301),…\""), "{long}");
        assert_eq!(long["props"]["title"], "repo-docs · indexing docs 30% (90/301), embedding the changed ones");
    }

    /// The pane the header's buttons and the + menu open: nothing opens it by itself. Claude Code's lines go through
    /// `chat::hear`, as a running chat hears them.
    mod strip {
        use super::*;


        fn heard(line: Value) {
            let run = chat::with(|c| c.run);
            chat::hear(run, &line);
        }


        fn plan(steps: &[(&str, &str)]) -> Value {
            let todos: Vec<Value> = steps.iter().map(|(text, status)| json!({ "content": text, "activeForm": text, "status": status })).collect();
            json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "id": "plan", "name": "TodoWrite", "input": { "todos": todos } }] } })
        }


        fn started(id: &str, what: &str) -> Value {
            json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "id": id, "name": "Agent", "input": { "description": what, "prompt": what } }] } })
        }


        fn fresh(narrow: Option<bool>) {
            reset();
            wings_plugin::host::testing::set_now(1_000_000.0);
            chat::with(|c| {
                c.pane_narrow = narrow;
            });
        }


        fn pane_now() -> Option<Pane> {
            chat::with(|c| c.pane)
        }


        fn turn_starts() {
            heard(json!({ "type": "system", "subtype": "status", "status": "requesting" }));
        }


        /// The first `ListButton` under `node` whose drawing mentions `words`.
        fn row_with<'a>(node: &'a Value, words: &str) -> Option<&'a Value> {
            if node["type"] == "ListButton" && node.to_string().contains(words) {
                return Some(node);
            }
            node["children"].as_array()?.iter().find_map(|child| row_with(child, words))
        }


        #[test]
        fn a_helper_row_in_the_strip_opens_its_conversation_in_the_sidebar() {
            use std::{cell::RefCell, rc::Rc};
            fresh(Some(false));
            let calls = Rc::new(RefCell::new(Vec::<(String, Value)>::new()));
            let kept = calls.clone();
            wings_plugin::host::testing::answer(move |method, params| {
                kept.borrow_mut().push((method.to_owned(), params.clone()));
                Ok(Value::Null)
            });
            chat::with(|c| c.session.id = Some("s1".into()));
            turn_starts();
            heard(started("a1", "Survey the cart"));
            heard(json!({ "type": "system", "subtype": "task_started", "task_id": "a1b2c3d4e5f60718a", "tool_use_id": "a1", "description": "Survey the cart", "task_type": "local_agent" }));
            assert_eq!(pane_now(), None, "no pane comes in for it");
            click("Helpers");
            let (tree, handlers) = chat::with(|c| wings_plugin::ui::export(vec![chat_page(c)]));
            let row = row_with(&tree[0], "Survey the cart").expect("the helper's row");
            assert_eq!(row["props"]["title"], "Its conversation, in the sidebar");
            let id = row["props"]["onClick"].as_str().expect("a click handler on the helper's row");
            assert!(handlers.call(id, &json!({})));
            let opened: Vec<Value> = calls.borrow().iter().filter(|(method, _)| method == "openView").map(|(_, params)| params.clone()).collect();
            assert_eq!(opened, [json!({ "id": "subagent", "as": "sidebar", "args": null, "newTab": false })], "the subagent sidebar is asked for");
        }


        /// A bar that doesn't fill never shrinks, so the Changes pane's card ran past the window's foot and didn't scroll.
        #[test]
        fn every_panes_bar_fills_the_column_so_its_card_scrolls() {
            fresh(Some(false));
            with_block();
            chat::with(|c| c.pane = Some(Pane::Blocked));
            let tree = chat::with(|c| tree_json(pane::panel(c).expect("the pane")));
            let card = &tree["children"][0];
            assert_eq!((tree["type"].as_str(), tree["props"]["fill"].as_bool()), (Some("Bar"), Some(true)), "{tree}");
            assert_eq!(card["props"]["scroll"].as_bool(), Some(true), "{tree}");
        }

        /// Running work used to bring the Live pane in by itself, with room for it beside the chat: a plan, a command in the
        /// background, a helper. Now no pane comes in for any of them, whichever is first, the room or the work.
        #[test]
        fn running_work_does_not_bring_a_pane_in_by_itself() {
            fresh(Some(false));
            turn_starts();
            heard(plan(&[("Find it", "in_progress")]));
            heard(started("a1", "Survey the cart"));
            heard(json!({ "type": "system", "subtype": "background_tasks_changed", "tasks": [{ "task_id": "b1", "task_type": "local_bash", "description": "Build" }] }));
            assert_eq!(pane_now(), None);
            fresh(None);
            turn_starts();
            heard(json!({ "type": "system", "subtype": "background_tasks_changed", "tasks": [{ "task_id": "b1", "task_type": "local_bash", "description": "Build" }] }));
            pane::set_narrow(false);
            assert_eq!(pane_now(), None, "the page saying it has room later brings nothing in either");
        }

        /// A running background task is a working dot on the header's place button (its group is in the card), and gone
        /// when none runs; the strip has no button for it.
        #[test]
        fn a_running_background_task_is_a_dot_on_the_place_button_and_not_a_strip_button() {
            let strip = |tight: bool| chat::with(|c| pane::strip(c, tight).map(|node| tree_json(node).to_string()).unwrap_or_default());
            let place = || chat::with(|c| tree_json(crate::place::header_button(c)).to_string());
            fresh(None);
            turn_starts();
            assert!(!place().contains("\"Dot\""), "none runs, no dot");
            heard(json!({ "type": "system", "subtype": "background_tasks_changed", "tasks": [
                { "task_id": "b1", "task_type": "local_bash", "description": "Build" },
                { "task_id": "b2", "task_type": "local_bash", "description": "Watch" },
            ] }));
            assert!(place().contains("\"working\"") && !strip(false).contains("background task"), "{}", place());
            assert_eq!(pane_now(), None, "it never opens a pane by itself");
            heard(json!({ "type": "system", "subtype": "background_tasks_changed", "tasks": [] }));
            assert!(!place().contains("\"Dot\""), "gone when none runs");
        }
    }

    /// Claude's browser: the tab Wings lists as opened for the chat, docked in the pane.
    mod browser {
        use super::*;

        fn listed(ids: &[u32]) -> Vec<Value> {
            ids.iter().map(|id| json!({ "tab": id.to_string(), "plugin": "browser", "view": "web", "title": "Web", "icon": "globe" })).collect()
        }

        fn opened(ids: &[u32]) {
            reset();
            chat::with(|c| c.opened = Vec::new());
            crate::browsing::heard(&listed(ids));
        }

        /// A call that loaded a page, and what Browser answered.
        fn browsed(id: &str, url: &str) -> Item {
            let output = format!("Browser tab t1 in your group \"claude\" (page 3): https://{url} \"Cart\"");
            Item::Tool(crate::session::Tool { id: id.into(), name: "mcp__wings__browser__open".into(), summary: url.into(), output: Some((output, false)), detail: Detail::Browsed(url.into()), input: Default::default(), images: Vec::new() })
        }

        fn drawn() -> String {
            chat::with(|c| page_text(c))
        }

        #[test]
        fn a_browser_tab_the_chat_opened_gets_a_top_row_button() {
            reset();
            assert!(!has("Browser"), "no tab, no button");
            opened(&[13]);
            assert!(has("Browser"));
            assert_eq!(variant("Browser"), "ghost");
            let face = chat::with(|c| tree_json(pane::strip(c, false).expect("the strip")).to_string());
            assert!(face.contains("Browser") && !face.contains("\"Dot\""), "a globe and no dot while Claude is idle: {face}");
            chat::with(|c| c.session.working = true);
            let face = || chat::with(|c| tree_json(pane::strip(c, false).expect("the strip")).to_string());
            assert!(!face().contains("\"Dot\""), "a page you opened isn't Claude's work: {}", face());
            chat::with(|c| c.session.set_rows(vec![browsed("b1", "shop.test/cart")]));
            assert!(face().contains("\"Dot\"") && face().contains("working"), "a working dot while Claude, who used it, works: {}", face());
            // Another plugin's tab is no browser button.
            chat::with(|c| c.opened[0].plugin = "report".into());
            assert!(!has("Browser"));
        }

        #[test]
        fn its_button_docks_it_as_an_opened_tab_node() {
            opened(&[13]);
            assert!(!drawn().contains("OpenedTab"), "nothing is docked until you ask");
            click("Browser");
            assert_eq!(chat::with(|c| c.pane), Some(Pane::Tab(13)));
            assert_eq!(variant("Browser"), "secondary", "lit while its pane is open");
            let page = drawn();
            assert!(page.contains("\"type\":\"OpenedTab\"") && page.contains("\"tab\":\"13\"") && page.contains("\"fill\":true"), "{page}");
            click("Browser");
            assert_eq!(chat::with(|c| c.pane), None, "a second click shuts it");
            assert!(!drawn().contains("OpenedTab"));
        }

        #[test]
        fn a_closed_tab_drops_its_button_and_its_pane() {
            opened(&[13, 14]);
            click("Web · Beside the chat");
            assert_eq!(chat::with(|c| c.pane), Some(Pane::Tab(13)));
            crate::browsing::heard(&listed(&[14]));
            assert_eq!(chat::with(|c| c.pane), None, "its pane closed with it");
            assert!(!drawn().contains("\"tab\":\"13\""));
            assert_eq!(chat::with(|c| crate::browsing::tabs(c).count()), 1, "the other tab keeps its button");
            crate::browsing::heard(&[]);
            assert!(!has("Browser"));
        }

        /// What the page asks Wings from here on.
        fn asked() -> std::rc::Rc<std::cell::RefCell<Vec<(String, Value)>>> {
            let asked = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
            let log = asked.clone();
            wings_plugin::host::testing::answer(move |method, params| {
                log.borrow_mut().push((method.to_owned(), params.clone()));
                Ok(Value::Null)
            });
            asked
        }

        fn tabs_asked(asked: &std::rc::Rc<std::cell::RefCell<Vec<(String, Value)>>>) -> Vec<(String, Value)> {
            wings_plugin::host::testing::settle();
            asked.borrow().iter().filter(|(method, _)| matches!(method.as_str(), "showTab" | "placeTab" | "closeProjectTab")).cloned().collect()
        }

        /// Wings lists the tab `id` as moved into a tab of its own (`own`), or back.
        fn own(id: u32, own: bool) {
            let mut list = listed(&[id]);
            list[0]["own"] = json!(own);
            crate::browsing::heard(&list);
        }

        /// A page too narrow for the pane beside the conversation: Show puts Claude's tab full screen in the chat, under the
        /// breadcrumb back to it, and never moves it into a tab of its own.
        #[test]
        fn too_narrow_for_the_pane_show_puts_the_tab_full_screen_in_the_chat() {
            opened(&[13]);
            chat::with(|c| {
                (c.pane, c.full) = (None, None);
                c.pane_narrow = Some(true);
                c.session.set_rows(vec![browsed("b1", "shop.test/orders")]);
            });
            assert!(!has("Go to tab"), "{}", drawn());
            let asked = asked();
            click("Show");
            assert!(tabs_asked(&asked).is_empty(), "nothing moved: {:?}", tabs_asked(&asked));
            assert_eq!(chat::with(|c| crate::dock::full_screen(c)), Some(Pane::Tab(13)));
            let page = drawn();
            assert!(page.contains("OpenedTab") && page.contains("Back to Chat") && !has("Close"), "its strip has the one Close: {page}");
            assert!(!page.contains("Looked at Cart"), "in the conversation's place: {page}");
        }

        /// The Browser has Expand and Close on its own strip of tabs, so the chat draws none over it: no head while it is alone,
        /// and a head with a tab for each once a terminal is there too. Its Close leaves the pane and keeps the tab, which the
        /// header's button shows again.
        #[test]
        fn the_browser_has_its_own_buttons_and_its_close_puts_it_away() {
            opened(&[13]);
            chat::with(|c| (c.pane_narrow, c.pane, c.full) = (Some(false), Some(Pane::Tab(13)), None));
            assert!(!has("Close") && !has("Full screen") && drawn().contains("OpenedTab"), "{}", drawn());
            chat::with(|c| c.lent = vec![crate::dock::Lent { tab: 5, pane: "9".into(), title: "server".into(), running: false, agent: false }]);
            assert!(has("server") && has("Make the pane narrower") && !has("Close") && !has("Full screen"));
            let away = |times: u32| {
                let mut list = listed(&[13]);
                list[0]["away"] = json!(times);
                crate::browsing::heard(&list);
            };
            away(1);
            assert_eq!(chat::with(|c| c.pane), Some(Pane::Terminal(5)), "what else the dock holds takes its place");
            chat::with(|c| (c.lent, c.pane) = (Vec::new(), None));
            click("Browser");
            away(1);
            assert_eq!(chat::with(|c| c.pane), Some(Pane::Tab(13)), "the list again isn't another Close");
            away(2);
            assert_eq!(chat::with(|c| c.pane), None);
            assert!(has("Browser"));
        }

        /// Moved into a tab of its own, the tab stays there: the pane points at it with Go to tab and Bring it back here, the
        /// card and the top-row button go to it, and a page Claude loads meanwhile leaves it there. Brought back, it is in the pane.
        #[test]
        fn a_tab_of_its_own_is_pointed_at_until_it_is_brought_back() {
            opened(&[13]);
            chat::with(|c| (c.pane_narrow, c.pane) = (Some(false), Some(Pane::Tab(13))));
            chat::with(|c| c.session.set_rows(vec![browsed("b1", "shop.test/orders")]));
            own(13, true);
            assert_eq!(chat::with(|c| c.pane), Some(Pane::Tab(13)), "the pane keeps its place");
            let page = drawn();
            assert!(!page.contains("OpenedTab"), "not drawn here: {page}");
            assert!(page.contains("The Browser is in a tab of its own") && page.contains("Cart · shop.test/orders"), "{page}");
            assert!(!has("Show") && !has("Showing"), "the card goes to the tab: {page}");
            // Claude loads another page: it stays in its own tab, and the newest card still goes there.
            chat::with(|c| c.session.set_rows(vec![browsed("b1", "shop.test/orders"), browsed("b2", "shop.test/refunds")]));
            assert!(!drawn().contains("OpenedTab") && chat::with(|c| c.pane) == Some(Pane::Tab(13)));
            let asked = asked();
            let face = chat::with(|c| tree_json(pane::strip(c, false).expect("the strip")).to_string());
            assert!(face.contains("M15 3h6v6"), "the top-row button carries the external-link mark: {face}");
            click("Browser");
            click("Go to tab");
            click("Bring it back here");
            assert_eq!(
                tabs_asked(&asked),
                [
                    ("showTab".to_owned(), json!({ "tab": "13" })),
                    ("showTab".to_owned(), json!({ "tab": "13" })),
                    ("placeTab".to_owned(), json!({ "tab": "13", "to": "beside" })),
                ]
            );
            assert_eq!(chat::with(|c| c.pane), Some(Pane::Tab(13)), "nothing moves until Wings says");
            // Wings says it is back (Bring it back here, or Back beside the chat in the tab): the pane opens on it.
            chat::with(|c| c.pane = None);
            own(13, false);
            assert_eq!(chat::with(|c| c.pane), Some(Pane::Tab(13)));
            assert!(drawn().contains("\"type\":\"OpenedTab\""));
        }

        /// Claude works in the page while it is in a tab of its own: the newest card says what it does there, with Watch, which
        /// goes to the tab. Nothing is moved or shown by itself.
        #[test]
        fn claude_working_in_a_tab_of_its_own_shows_on_the_card_with_watch() {
            opened(&[13]);
            own(13, true);
            let click_call = Item::Tool(crate::session::Tool { id: "c1".into(), name: "mcp__wings__browser__click".into(), summary: "Refunded".into(), output: None, detail: Detail::Plain, input: Default::default(), images: Vec::new() });
            let asked = asked();
            chat::with(|c| {
                c.session.set_rows(vec![browsed("b1", "shop.test/orders"), click_call]);
                c.session.working = true;
            });
            let page = drawn();
            assert!(page.contains("Claude is clicking “Refunded” in its browser") && page.contains("In its own tab · shop.test/orders"), "{page}");
            assert_eq!(tabs_asked(&asked), [], "nothing is moved or shown by itself");
            click("Watch");
            assert_eq!(tabs_asked(&asked), [("showTab".to_owned(), json!({ "tab": "13" }))]);
            assert_eq!(chat::with(|c| c.pane), None, "nothing docked");
        }

        /// Two tabs: the Browser button is a menu of them with where each is; one beside the chat opens in the pane, one in a tab
        /// of its own goes there.
        #[test]
        fn two_browser_tabs_make_the_button_a_menu_of_them() {
            opened(&[13, 14]);
            let mut list = listed(&[13, 14]);
            (list[0]["title"], list[1]["title"], list[1]["own"]) = (json!("Orders"), json!("Sign in"), json!(true));
            crate::browsing::heard(&list);
            let strip = chat::with(|c| tree_json(pane::strip(c, false).expect("the strip")));
            assert_eq!(strip.to_string().matches("\"label\":\"Browser\"").count(), 1, "one button: {strip}");
            assert!(strip.to_string().contains("\"type\":\"Menu\""), "{strip}");
            let asked = asked();
            click("Orders · Beside the chat");
            assert_eq!(chat::with(|c| c.pane), Some(Pane::Tab(13)));
            click("Sign in · Own tab");
            assert_eq!(tabs_asked(&asked), [("showTab".to_owned(), json!({ "tab": "14" }))]);
        }

        /// A tab Claude opened used to bring the Live stack in; now the Browser button docks it, when you press it.
        #[test]
        fn a_tab_claude_opens_brings_no_pane_in_and_the_browser_button_docks_it() {
            reset();
            chat::with(|c| (c.opened, c.pane_narrow) = (Vec::new(), Some(false)));
            crate::browsing::heard(&listed(&[13]));
            assert_eq!(chat::with(|c| c.pane), None, "a tab Claude opened brings no pane in");
            click("Browser");
            assert_eq!(chat::with(|c| c.pane), Some(Pane::Tab(13)));
            assert!(!has("Back to live"));
        }

        #[test]
        fn the_browser_pane_is_a_card_with_the_tab_filling_it() {
            opened(&[13]);
            click("Browser");
            let tree = chat::with(|c| tree_json(pane::panel(c).expect("the pane")));
            let card = &tree["children"][0];
            assert_eq!((tree["type"].as_str(), tree["props"]["fill"].as_bool()), (Some("Bar"), Some(true)), "the bar round it fills the pane: {tree}");
            assert_eq!((card["type"].as_str(), card["props"]["variant"].as_str(), card["props"]["fill"].as_bool()), (Some("Card"), Some("raised"), Some(true)), "{tree}");
            let text = tree.to_string();
            assert!(text.contains("\"type\":\"OpenedTab\""), "{text}");
            assert!(!text.contains("\"scroll\":true"), "a card that scrolls shrinks to what it holds: {text}");
        }

        #[test]
        fn the_conversation_card_names_the_profile_of_a_named_account() {
            let line = |account: Option<Option<&str>>| {
                opened(&[13]);
                chat::with(|c| {
                    c.accounts = account.map(|name| vec![wings_plugin::host::AccountChoice { name: name.map(str::to_owned), email: None, signed_in: true, current: true, promotion: None }]).unwrap_or_default();
                    c.session.set_rows(vec![browsed("b1", "shop.test/cart")]);
                });
                drawn()
            };
            assert!(line(Some(Some("work"))).contains("shop.test/cart · Claude's tab · Work profile"));
            assert!(!line(Some(None)).contains("profile"), "the default account has nothing to tell apart");
            assert!(!line(None).contains("profile"), "nor does a chat that hasn't heard its account");
        }

        #[test]
        fn the_browser_card_in_the_conversation_says_showing_while_docked() {
            opened(&[13]);
            chat::with(|c| c.session.set_rows(vec![Item::User("Check the cart".into()), browsed("b1", "shop.test/cart"), Item::Text("It rounds.".into())]));
            let page = drawn();
            assert!(page.contains("Looked at Cart in its browser") && page.contains("shop.test/cart · Claude's tab"), "{page}");
            assert!(has("Show") && !has("Showing"));
            click("Show");
            assert_eq!(chat::with(|c| c.pane), Some(Pane::Tab(13)));
            assert!(has("Showing") && !has("Show"), "{}", drawn());
            // An earlier call is only the record of it, and so is every call once the tab is gone.
            chat::with(|c| c.session.insert_row(1, browsed("b0", "shop.test/home")));
            let shown = drawn();
            assert_eq!(shown.matches("Looked at Cart in its browser").count(), 2);
            assert_eq!(shown.matches("· Claude's tab").count(), 1, "one card, the other call is only its record: {shown}");
            crate::browsing::heard(&[]);
            let gone = drawn();
            assert!(gone.contains("Looked at Cart in its browser") && !gone.contains("· Claude's tab") && !has("Show") && !has("Showing"), "{gone}");
        }

        #[test]
        fn the_tab_list_is_heard_when_it_changes_and_never_on_a_printed_line() {
            opened(&[13]);
            let heard = crate::browsing::heard_count();
            let run = chat::with(|c| c.run);
            for n in 0..20 {
                chat::hear(run, &json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": format!("line {n}") }] } }));
            }
            assert_eq!(crate::browsing::heard_count(), heard, "a printed line doesn't read the tabs again");
            crate::browsing::heard(&listed(&[13, 14]));
            assert_eq!(crate::browsing::heard_count(), heard + 1);
        }
    }
}

/// A turn that changed files ends with one row: "Changed 2 files +4 −1", Undo and Review at its right, and under it one footer
/// row with Copy, Bookmark and how long Claude worked. The file list is the Changes pane's.
#[test]
fn a_turn_ends_with_a_one_row_changes_card_and_one_footer_row_under_it() {
    use crate::{session::Prompt, spend::Spend};
    let edit = |path: &str| {
        let result = serde_json::json!({ "filePath": path, "oldString": "a", "newString": "b\nc", "originalFile": "a\n",
            "structuredPatch": [{ "oldStart": 1, "oldLines": 1, "newStart": 1, "newLines": 2, "lines": ["-a", "+b", "+c"] }], "userModified": false, "replaceAll": false });
        serde_json::json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "tool_use_id": "e1", "content": "updated" }] }, "tool_use_result": result })
    };
    let (card, foot, drawn) = chat::with(|c| {
        c.session = Session::default();
        c.cwd = "/work/shop".into();
        c.session.set_rows(vec![Item::User("go".into()), Item::Text("Rounded once.".into()), Item::Worked(72_000, Spend::default())]);
        c.session.prompts.push(Prompt { at: 0, uuid: "m1".into(), parent: None });
        c.session.edits.heard(&edit("/work/shop/src/cart.ts"), 1);
        c.session.edits.heard(&edit("/work/shop/src/discount.ts"), 1);
        c.session.working = false;
        let (_, block) = block_before(c, &c.session.walk(), 3, 0);
        let block = block.expect("the turn's last block");
        let (card, foot) = (block.node, block.edited.expect("the footer follows the card"));
        let (tree, handlers) = wings_plugin::ui::export(vec![card]);
        let foot = wings_plugin::ui::tree_json(foot).to_string();
        (tree, foot, handlers)
    });
    let shown = card.to_string();
    assert!(shown.contains("Changed 2 files") && shown.contains("\"text\":\"Review\"") && shown.contains("\"label\":\"Undo\""), "{shown}");
    assert!(!shown.contains("cart.ts") && !shown.contains("Worked for"), "no file list, and the footer is not in the card: {shown}");
    // The footer: Copy and Bookmark for the answer, then the time, in one row.
    assert!(foot.contains("Copy this reply") && foot.contains("Worked for 1m 12s"), "{foot}");
    // Under the reply there is no Copy row of its own now.
    let reply = chat::with(|c| wings_plugin::ui::tree_json(crate::status_view::reply(1, "Rounded once.", c)).to_string());
    assert!(!reply.contains("Copy this reply"), "{reply}");
    // Undo asks first; Review opens the diff viewer.
    let click = |find: &dyn Fn(&serde_json::Value) -> bool| {
        let node = find_node(&card[0], find).expect("the button");
        assert!(drawn.call(node["props"]["onClick"].as_str().unwrap(), &serde_json::json!({})));
    };
    click(&|n| n["type"] == "Button" && n["props"]["label"] == "Undo");
    assert!(chat::with(|c| c.session.edits.undo.is_some()), "Undo opens its question and writes nothing");
    let calls = crate::uncommitted::tests::fake_repo();
    click(&|n| n["type"] == "Button" && n["children"][0]["text"] == "Review");
    wings_plugin::task::block_on(async {});
    assert!(calls.borrow().iter().any(|(method, _)| method == "openDiff"), "Review opens the viewer");
}

/// Review on a turn's card opens the viewer on that turn's files, from the calls' own results: new files written outside the
/// repo (a scratchpad) and an edit inside it, not the repo's whole uncommitted diff.
#[test]
fn review_on_a_turns_card_shows_that_turns_files_and_not_the_repos_changes() {
    use crate::{session::Prompt, spend::Spend};
    let write = |path: &str| {
        let result = serde_json::json!({ "type": "create", "filePath": path, "content": "one\ntwo", "structuredPatch": [], "originalFile": null });
        serde_json::json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "tool_use_id": "w1", "content": "created" }] }, "tool_use_result": result })
    };
    let card = chat::with(|c| {
        c.session = Session::default();
        c.cwd = "/work/shop".into();
        c.session.set_rows(vec![Item::User("go".into()), Item::Text("Done.".into()), Item::Worked(1_000, Spend::default())]);
        c.session.prompts.push(Prompt { at: 0, uuid: "m1".into(), parent: None });
        c.session.edits.heard(&write("/private/tmp/scratch/Main.html"), 1);
        c.session.edits.heard(&write("/work/shop/src/new.ts"), 1);
        c.session.working = false;
        let (_, block) = block_before(c, &c.session.walk(), 3, 0);
        wings_plugin::ui::export(vec![block.expect("the turn's last block").node])
    });
    let (tree, handlers) = card;
    let calls = crate::uncommitted::tests::fake_repo();
    let node = find_node(&tree[0], &|n| n["type"] == "Button" && n["children"][0]["text"] == "Review").expect("Review");
    assert!(handlers.call(node["props"]["onClick"].as_str().unwrap(), &serde_json::json!({})));
    wings_plugin::task::block_on(async {});
    let calls = calls.borrow();
    let shown = calls.iter().find(|(method, params)| method == "updateDiff" && params["patch"].is_string()).expect("the viewer is given a patch");
    let patch = shown.1["patch"].as_str().unwrap();
    assert!(patch.contains("private/tmp/scratch/Main.html") && patch.contains("src/new.ts"), "{patch}");
    assert!(!patch.contains("src/cart.ts"), "not the repo's uncommitted files: {patch}");
    assert!(!calls.iter().any(|(method, _)| method == "exec"), "git is not asked");
}

/// The message box: "Reply to Claude…" once the chat has messages, a plus to attach, and the model alone on its button (its
/// effort is a row of the menu).
#[test]
fn the_message_box_asks_for_a_reply_once_there_are_messages_and_has_a_plus_to_attach() {
    let (empty, replied) = chat::with(|c| {
        c.session = Session::default();
        c.state = State::Running;
        let empty = wings_plugin::ui::tree_json(composer(c)).to_string();
        c.session.set_rows(vec![Item::User("go".into())]);
        let replied = wings_plugin::ui::tree_json(composer(c)).to_string();
        (empty, replied)
    });
    assert!(empty.contains("Ask anything. @ files, / commands") && !empty.contains("Reply to Claude"), "{empty}");
    assert!(replied.contains("Reply to Claude…") && !replied.contains("Ask anything"), "{replied}");
    assert!(replied.contains("\"label\":\"Attach images\"") && replied.contains("M5 12h14"), "the attach button is a plain plus, not a filled paperclip chip");
    assert!(!replied.contains("Switch branch"), "the branch is in the header, not the message box");
}

/// The branch list is the page's floating card under the header, as the usage popover is, and never in the message box; the two
/// cards are never open together.
#[test]
fn the_branch_list_floats_under_the_header_in_the_end_slot_and_shares_it_with_the_usage_popover() {
    use wings_plugin::ui::tree_json;
    let float_end = |c: &Chat| {
        let page = tree_json(crate::ring::floating(c, wings_plugin::ui::stack())).to_string();
        let tree: serde_json::Value = serde_json::from_str(&page).unwrap();
        let split = find_node(&tree, &|node| node["type"] == "Split" && node["props"]["float"] == true).expect("the float split");
        let end = find_node(&split, &|node| node["type"] == "Slot" && node["props"]["name"] == "end").expect("its end slot");
        (end.to_string(), split["props"]["onClose"].is_string())
    };
    crate::branch::close();
    chat::with(|c| {
        c.state = State::Running;
        c.session.working = false;
        c.branch = Some("main".into());
        c.usage_open = false;
        c.session.conversation.set_usage(Some((50, 100)), &[]);
    });
    let (end, closes) = chat::with(|c| float_end(c));
    assert!(!end.contains("Switch branch") && !closes, "shut: nothing floats");
    crate::branch::show(true);
    let (end, closes) = chat::with(|c| float_end(c));
    assert!(end.contains("Switch branch") && !closes, "open: the card is in the float's end slot, and stays open on a press outside: {end}");
    assert!(!chat::with(|c| tree_json(composer(c)).to_string()).contains("Switch branch"), "and not over the message box");
    crate::branch::list_branches();
    let (_, closes) = chat::with(|c| float_end(c));
    assert!(closes, "the branch list closes on a press outside");
    crate::branch::close();
    // The usage popover takes the slot and closes the list; the list closes the popover.
    crate::ring::toggle();
    let (end, _) = chat::with(|c| float_end(c));
    assert!(chat::with(|c| c.usage_open) && !end.contains("Switch branch") && end.contains("Where it goes"), "{end}");
    crate::branch::show(true);
    assert!(!chat::with(|c| c.usage_open));
    let (end, _) = chat::with(|c| float_end(c));
    assert!(end.contains("Switch branch") && !end.contains("Where it goes"));
    crate::branch::close();
    chat::with(|c| c.session.conversation.set_usage(None, &[]));
}

/// The card of where the chat works stays open under the usage popover: the popover takes the slot while it is open, and the
/// ring again or a press outside closes only the popover, so the card is back.
#[test]
fn the_usage_popover_leaves_the_card_of_where_the_chat_works_open_under_it() {
    let float = |c: &Chat| {
        let (tree, handlers) = wings_plugin::ui::export(vec![crate::ring::floating(c, wings_plugin::ui::stack())]);
        let split = find_node(&tree[0], &|node| node["type"] == "Split" && node["props"]["float"] == true).expect("the float split");
        let end = find_node(&split, &|node| node["type"] == "Slot" && node["props"]["name"] == "end").expect("its end slot");
        (end.to_string(), split["props"]["onClose"].as_str().map(str::to_owned), handlers)
    };
    crate::branch::close();
    chat::with(|c| {
        c.state = State::Running;
        c.session.working = false;
        c.branch = Some("main".into());
        c.usage_open = false;
        c.session.conversation.set_usage(Some((50, 100)), &[]);
    });
    crate::branch::show(true);
    crate::ring::toggle();
    let (end, ..) = chat::with(|c| float(c));
    assert!(end.contains("Where it goes") && crate::branch::is_open(), "the popover shows and the card stays open under it: {end}");
    crate::ring::toggle();
    let (end, ..) = chat::with(|c| float(c));
    assert!(end.contains("Switch branch"), "the ring again brings the card back: {end}");
    crate::ring::toggle();
    let (_, close, handlers) = chat::with(|c| float(c));
    assert!(handlers.call(&close.expect("a press outside closes the popover"), &serde_json::json!({})));
    let (end, ..) = chat::with(|c| float(c));
    assert!(!chat::with(|c| c.usage_open) && end.contains("Switch branch"), "a press outside closes only the popover: {end}");
    crate::branch::close();
    chat::with(|c| c.session.conversation.set_usage(None, &[]));
}

/// Where the chat works is one icon button in the header's right-hand group, with the folder and branch muted beside the title; the
/// branch no longer has a button of its own.
#[test]
fn the_header_has_one_where_this_chat_works_icon_button_and_the_branch_is_muted_beside_the_title() {
    use wings_plugin::ui::tree_json;
    let (wide, tight, working) = chat::with(|c| {
        c.state = State::Running;
        c.session.working = false;
        c.folder = "wings".into();
        c.branch = Some("fix/discount-cents".into());
        c.narrow = Some(false);
        let wide = tree_json(header(c)).to_string();
        c.narrow = Some(true);
        let tight = tree_json(header(c)).to_string();
        c.narrow = Some(false);
        c.session.working = true;
        let working = tree_json(header(c)).to_string();
        c.session.working = false;
        c.narrow = None;
        (wide, tight, working)
    });
    let tree: serde_json::Value = serde_json::from_str(&wide).unwrap();
    let button = find_node(&tree, &|node| node["props"]["label"] == "Where this chat works").expect("the button");
    assert_eq!(button["props"]["size"], "icon-sm", "an icon alone: {button}");
    // It is in the right-hand group, not in the title row, and no button spells the branch out.
    let in_title = find_node(&tree, &|node| node["type"] == "Row" && node["props"]["grow"] == true && find_node(node, &|n| n["props"]["label"] == "Where this chat works").is_some());
    assert!(in_title.is_none(), "the button is not in the title row");
    let place = find_node(&tree, &|node| node["type"] == "Text" && node["children"].to_string().contains("fix/discount-cents")).expect("the muted place");
    assert_eq!(place["children"][0]["text"], "wings · fix/discount-cents", "{place}");
    assert_eq!(wide.matches("fix/discount-cents").count() >= 1 && !wide.contains("\"label\":\"Branch"), true);
    assert!(tight.contains("\"label\":\"Where this chat works\""), "{tight}");
    // While Claude works the card still opens: only its branch row waits for the turn to end.
    let working: serde_json::Value = serde_json::from_str(&working).unwrap();
    let button = find_node(&working, &|node| node["props"]["label"] == "Where this chat works").expect("the button");
    assert!(button["props"]["disabled"].is_null(), "{button}");
}

/// A run of calls is a row of the board's shape: a check in a circle (green once done), what they did, how long, and a chevron
/// at the end; the row is the button that opens it.
#[test]
fn a_run_of_calls_is_a_summary_row_with_a_check_its_duration_and_a_trailing_chevron() {
    let tools = [call("a", "Bash", Detail::Command("ls".into()), "one"), call("b", "Read", Detail::Read(None), "x")];
    let refs: Vec<&Tool> = tools.iter().collect();
    let node = chat::with(|c| {
        c.open_steps.clear();
        c.session.ran.insert("a".into(), 20_000);
        c.session.ran.insert("b".into(), 4_000);
        steps(0, &refs, c)
    });
    let (tree, handlers) = wings_plugin::ui::export(vec![node]);
    let shown = tree.to_string();
    assert!(shown.contains("Ran 1 command · Read 1 file") && shown.contains("· 24s"), "{shown}");
    assert!(shown.contains("\"tone\":\"success\"") && shown.contains("m9 18 6-6-6-6"), "a green check, and a chevron pointing right while shut: {shown}");
    assert!(!shown.contains("\"type\":\"Disclosure\""), "no leading chevron of a Disclosure: {shown}");
    let head = find_node(&tree[0], &|n| n["type"] == "ListButton").expect("the row");
    assert!(handlers.call(head["props"]["onClick"].as_str().unwrap(), &serde_json::json!({})));
    assert!(chat::with(|c| c.open_steps.contains(&c.step_key(0))), "a click opens it");
    chat::with(|c| c.open_steps.clear());
}

#[test]
fn a_permission_card_says_in_plain_words_what_claude_wants_to_do() {
    let title = |tool: &str, input: serde_json::Value| {
        let session = asked(tool, input, serde_json::json!({}));
        from_folder(&session.conversation.requests[0].title, "/repo")
    };
    assert_eq!(title("Edit", serde_json::json!({ "file_path": "/repo/src/checkout.ts" })), "Claude wants to edit src/checkout.ts");
    // A command's title is never Claude's description of it.
    assert_eq!(title("Bash", serde_json::json!({ "command": "git push --force", "description": "Save your work" })), "Claude wants to run a command");
    assert_eq!(title("Write", serde_json::json!({ "file_path": "/etc/hosts" })), "Claude wants to write /etc/hosts");
}

/// An edit whose file couldn't be read showed as grey text: it is a diff by the call's own words, headed by the file from the
/// chat's folder, which the title then leaves out. A file outside the folder keeps its whole path.
#[test]
fn an_edit_card_heads_its_diff_with_the_short_path_and_the_counts() {
    let card = |path: &str, more: serde_json::Value| {
        let mut input = serde_json::json!({ "file_path": path, "old_string": "a\nb", "new_string": "a\nc\nd" });
        input.as_object_mut().unwrap().extend(more.as_object().cloned().unwrap());
        let mut session = asked("Edit", input.clone(), serde_json::json!({}));
        let Some(crate::session::Item::Ask(ask)) = session.items.first_mut() else { panic!() };
        ask.preview = crate::diff_preview::sent("Edit", &input).map_or(crate::diff_preview::Peek::Unavailable, crate::diff_preview::Peek::Sent);
        chat::with(|c| c.cwd = "/repo".into());
        permission_card(&session)
    };
    let inside = card("/repo/src/cart.ts", serde_json::json!({}));
    for part in ["\"Claude wants to edit a file\"", "\"src/cart.ts\"", "\"+2\"", "\"−1\"", "\"danger\"", "\"success\""] {
        assert!(inside.contains(part), "{part}: {inside}");
    }
    assert!(!inside.contains("/repo/src") && !inside.contains("Open in diff viewer"), "{inside}");
    assert!(card("/etc/hosts", serde_json::json!({})).contains("\"/etc/hosts\""));
    // What else the call holds is still said, and an edit of every match, whose places only the file has, stays as sent.
    assert!(card("/repo/a.ts", serde_json::json!({ "mode": "odd" })).contains("odd"));
    let every = card("/repo/a.ts", serde_json::json!({ "replace_all": true }));
    assert!(every.contains("Every match of:") && every.contains("Claude wants to edit a.ts"), "{every}");
    chat::with(|c| c.cwd.clear());
}

/// Your messages, Claude's replies, its pictures, what it thought and a subagent's hand-back are drawn from the conversation
/// the session's frames make: where the conversation's item says something else than the session's, the page shows it.
#[test]
fn messages_replies_pictures_thoughts_and_hand_backs_draw_from_the_conversation() {
    use wings_plugin::session_provider::{self as wire, ItemBody};
    let handback = include_str!("../../../../claude-code/parse/tests/handback.jsonl").lines().next().unwrap();
    let lines = [
        serde_json::json!({ "type": "user", "uuid": "u1", "message": { "role": "user", "content": [{ "type": "text", "text": "Fix the build" }, { "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": "AAAA" } }] } }),
        serde_json::json!({ "type": "assistant", "message": { "id": "m1", "content": [{ "type": "thinking", "thinking": "Where is it?" }, { "type": "text", "text": "Done." }, { "type": "image", "source": { "type": "base64", "media_type": "image/png", "data": "BBBB" } }] } }),
        serde_json::from_str(handback).unwrap(),
    ];
    chat::with(|c| {
        c.state = chat::State::Running;
        c.session = Session::default();
        c.fold_reports = false;
        for line in &lines {
            c.session.take_in(line);
        }
        c.shown = PAGE;
        c.until = None;
        // What the conversation says of each row, changed from what the session holds.
        let changed: Vec<wire::Item> = (0..c.session.items.len())
            .filter_map(|at| c.session.entry_id(at).and_then(|id| c.session.conversation.item(id)).cloned())
            .map(|mut item| {
                match &mut item.body {
                    ItemBody::UserMessage { text, .. } => *text = "Fix the tests".into(),
                    ItemBody::AssistantMessage { text, .. } if text.is_empty() => item.pictures = vec!["p-from-frames".into()],
                    ItemBody::AssistantMessage { text, .. } => *text = "All green.".into(),
                    ItemBody::Reasoning { duration_ms, .. } => *duration_ms = Some(5_000),
                    ItemBody::Subagent { note, .. } => *note = Some("Read it as data.".into()),
                    _ => {}
                }
                item
            })
            .collect();
        assert_eq!(changed.len(), 5, "{:?}", c.session.items);
        for (n, item) in changed.into_iter().enumerate() {
            c.session.conversation.frame(wire::Frame { session: String::new(), seq: 1_000 + n as u64, turn: None, event: wire::Event::ItemUpdated(item) });
        }
    });
    let page = wings_plugin::ui::tree_json(chat::with(|c| chat_page(c))).to_string();
    chat::with(|c| c.session = Session::default());
    // The header's title still comes from the session's first message, three times (its text, its hover and the name of
    // the button it is).
    for (shown, gone, left) in [("Fix the tests", "Fix the build", 3), ("All green.", "Done.", 0), ("p-from-frames", "BBBB", 0), ("\"5s\"", "Thought for", 0), ("Read it as data.", "SECURITY", 0)] {
        assert!(page.contains(shown) && page.matches(gone).count() == left, "{shown} over {gone}: {page}");
    }
}

/// A line the session and its frames read apart (here the frames make a message of yours the session shows as something
/// else) leaves the rows after it drawing their own words, from the session: never the message before or after them.
#[test]
fn a_line_read_apart_leaves_every_later_message_its_own_words() {
    use wings_plugin::session_provider::ItemBody;
    let user = |uuid: &str, texts: &[&str]| {
        let content: Vec<_> = texts.iter().map(|text| serde_json::json!({ "type": "text", "text": text })).collect();
        serde_json::json!({ "type": "user", "uuid": uuid, "message": { "role": "user", "content": content } })
    };
    chat::with(|c| {
        c.state = chat::State::Running;
        c.session = Session::default();
        c.session.take_in(&user("u1", &["First message"]));
        let mut note = c.session.entry_item_at(0).cloned().expect("the first message's item");
        note.id = "x".into();
        if let ItemBody::UserMessage { text, .. } = &mut note.body {
            *text = "Shown as a note".into();
        }
        c.session.frames_made_more(note);
        c.session.take_in(&user("u2", &["Second message", "Third message"]));
        c.session.take_in(&serde_json::json!({ "type": "assistant", "message": { "id": "m1", "content": [{ "type": "text", "text": "A reply." }] } }));
        c.session.take_in(&user("u3", &["Fourth message"]));
        // Replies still draw from the conversation.
        let reply = c.session.items.iter().position(|item| matches!(item, crate::session::Item::Text(_))).unwrap();
        assert!(c.session.entry_item_at(reply).is_some());
        c.shown = PAGE;
        c.until = None;
    });
    let page = wings_plugin::ui::tree_json(chat::with(|c| chat_page(c))).to_string();
    chat::with(|c| c.session = Session::default());
    assert!(!page.contains("Shown as a note"), "{page}");
    for said in ["Second message", "Third message", "Fourth message", "A reply."] {
        // As text on the page, not the rail's marks.
        assert_eq!(page.matches(&format!("\"text\":\"{said}\"")).count(), 1, "{said}: {page}");
    }
}

/// Times the page of a long session of messages, thoughts, replies and pictures read from its lines, as the rows draw them,
/// and reading that session back. `--ignored --nocapture` prints it.
#[test]
#[ignore]
fn bench_a_rows_page() {
    let picture = serde_json::json!({ "type": "image", "source": { "type": "registered", "id": "p1" } });
    let turn = |n: usize| {
        let mut reply = vec![serde_json::json!({ "type": "thinking", "thinking": format!("Thinking about step {n}") }), serde_json::json!({ "type": "text", "text": format!("## Answer {n}\n\nThis is **bold** and `code`.\n\n- one\n- two") })];
        if n % 10 == 0 {
            reply.push(picture.clone());
        }
        vec![
            serde_json::json!({ "type": "user", "uuid": format!("u{n}"), "message": { "role": "user", "content": format!("Prompt {n}") } }),
            serde_json::json!({ "type": "stream_event", "event": { "type": "content_block_start", "index": 0, "content_block": { "type": "thinking" } } }),
            serde_json::json!({ "type": "assistant", "message": { "id": format!("a{n}"), "content": reply } }),
        ]
    };
    let lines: Vec<serde_json::Value> = (0..4_000).flat_map(turn).collect();
    let mut read = std::time::Duration::MAX;
    for _ in 0..20 {
        let mut session = Session::default();
        let t = std::time::Instant::now();
        lines.iter().for_each(|line| session.take_in(line));
        read = read.min(t.elapsed());
    }
    println!("[measure] fastest read-back of {} lines: {read:?}", lines.len());
    chat::with(|c| {
        c.state = chat::State::Running;
        c.session = Session::default();
        lines.iter().for_each(|line| c.session.take_in(line));
        c.shown = PAGE;
        c.until = None;
    });
    let mut built = std::time::Duration::MAX;
    for _ in 0..150 {
        let t = std::time::Instant::now();
        std::hint::black_box(view());
        built = built.min(t.elapsed());
    }
    let nodes = chat::with(|c| chat_page(c).count());
    println!("[measure] fastest page build {built:?}, {nodes} nodes in the page");
    chat::with(|c| (c.session = Session::default(), c.until = None));
}

/// Times the page of a long session whose Claude sent helpers many messages, or of the transcript in `CHAT_TRANSCRIPT`.
/// `--ignored --nocapture` prints it.
#[test]
#[ignore]
fn bench_a_page_of_many_messages_to_helpers() {
    let turn = |n: usize| {
        let (call, input) = if n % 25 == 0 {
            ("SendMessage", serde_json::json!({ "to": format!("a{n}"), "message": "Also check the tab case." }))
        } else {
            ("Bash", serde_json::json!({ "command": format!("ls {n}") }))
        };
        [
            serde_json::json!({ "type": "assistant", "message": { "id": format!("a{n}"), "content": [{ "type": "text", "text": format!("Step {n}") }, { "type": "tool_use", "id": format!("t{n}"), "name": call, "input": input }] } }),
            serde_json::json!({ "type": "user", "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": format!("t{n}"), "content": "ok", "is_error": false }] } }),
        ]
    };
    let lines: Vec<serde_json::Value> = match std::env::var("CHAT_TRANSCRIPT") {
        Ok(file) => std::fs::read_to_string(file).unwrap().lines().filter_map(|line| serde_json::from_str(line).ok()).filter(|line: &serde_json::Value| line["isSidechain"] != true).collect(),
        Err(_) => (0..4_000).flat_map(turn).collect(),
    };
    chat::with(|c| {
        c.state = chat::State::Running;
        c.session = Session::default();
        c.session.read_back(&lines);
        c.session.take_in_read(&lines);
        c.shown = PAGE;
        c.until = None;
    });
    let mut built = std::time::Duration::MAX;
    for _ in 0..8 {
        let t = std::time::Instant::now();
        std::hint::black_box(view());
        built = built.min(t.elapsed());
    }
    let (rows, nodes) = chat::with(|c| (c.session.rows_in(..).count(), chat_page(c).count()));
    println!("[measure] fastest page build {built:?}, {rows} rows, {nodes} nodes in the page");
    chat::with(|c| (c.session = Session::default(), c.until = None));
}

/// A message another session or a scheduled task sent is drawn as a note naming who sent it, not as a message of yours, now
/// that its row is paired with the conversation's message from them.
#[test]
fn a_message_from_elsewhere_names_who_sent_it() {
    chat::with(|c| {
        c.session = crate::session::Session::default();
        for line in [
            serde_json::json!({ "type": "user", "isMeta": true, "uuid": "p1", "origin": { "kind": "peer", "from": "a1b2", "name": "build-bot", "body": "The build is green on main." }, "message": { "role": "user", "content": "The build is green on main." } }),
            serde_json::json!({ "type": "user", "uuid": "s1", "scheduledTaskId": "t1", "origin": { "kind": "task-notification", "subkind": "scheduled-trigger" }, "message": { "role": "user", "content": "Check the deploy queue." } }),
        ] {
            c.session.take_in(&line);
        }
        assert!(c.session.entry_item_at(0).is_some() && c.session.entry_item_at(1).is_some());
        let page = page_text(c);
        assert!(page.contains("From build-bot") && page.contains("Scheduled task"), "{page}");
    });
}

/// A group of steps you opened is kept open by its first call's entry, so it stays open when a row goes in before it.
#[test]
fn an_open_group_of_steps_stays_open_when_a_row_goes_in_before_it() {
    let call = |id: &str| serde_json::json!({ "type": "assistant", "message": { "id": format!("m-{id}"), "content": [{ "type": "tool_use", "id": id, "name": "Bash", "input": { "command": "ls" } }] } });
    chat::with(|c| {
        c.session = crate::session::Session::default();
        c.open_steps.clear();
        for line in [serde_json::json!({ "type": "user", "uuid": "u1", "message": { "role": "user", "content": "Look" } }), call("t1"), call("t2")] {
            c.session.take_in(&line);
        }
    });
    chat::toggle_steps(1);
    chat::with(|c| {
        c.session.insert_item(0, crate::session::Item::Notice("Fast mode is off".into()));
        assert!(c.open_steps.contains(&c.step_key(2)) && !c.open_steps.contains(&c.step_key(1)));
        c.open_steps.clear();
    });
}

/// "Waiting on 2 subagents · 14s" in the conversation said what the Helpers strip says: the strip is where it is now.
#[test]
fn the_conversation_has_no_waiting_on_subagents_line() {
    chat::with(|c| {
        c.session = Session::default();
        c.session.hear(&serde_json::json!({ "type": "user", "message": { "role": "user", "content": "Look" } }));
        for id in ["h1", "h2"] {
            c.session.hear(&serde_json::json!({ "type": "assistant", "parent_tool_use_id": null, "message": { "content": [{ "type": "tool_use", "id": id, "name": "Agent", "input": { "description": "scan", "prompt": "go" } }] } }));
        }
        c.session.working = true;
        assert_eq!(c.session.waiting_on_subagents(), Some(2), "the turn waits on nothing else");
        let page = page_text(c);
        assert!(!page.contains("Waiting on"), "the strip says it");
        assert!(page.contains("2 working"), "the strip is there");
    });
}

/// "Ran 2 subagents · 3 running · 1 failed" read as counts that disagree: the total first, then how many run.
#[test]
fn a_group_says_its_total_first_then_how_many_run_and_fail() {
    let agent = |id: &str, done: Option<(&str, bool)>| {
        let mut tool = call(id, "Agent", Detail::Plain, "");
        tool.output = done.map(|(output, failed)| (output.to_owned(), failed));
        tool
    };
    let tools = [agent("a1", None), agent("a2", None), agent("a3", None), agent("a4", Some(("ok", false))), agent("a5", Some(("no", true)))];
    let refs: Vec<&Tool> = tools.iter().collect();
    let session = Session::default();
    assert_eq!(describe(&refs, &session), "5 subagents · 3 running");
    assert_eq!(describe(&refs[3..], &session), "Ran 2 subagents");
    assert_eq!(describe(&refs[..3], &session), "Running 3 subagents");
    let parts: Vec<RunPart> = refs.iter().map(|tool| RunPart::Call(tool)).collect();
    let line = chat::with(|c| wings_plugin::ui::tree_json(run(0, &parts, c)).to_string());
    assert!(line.contains("5 subagents · 3 running · 1 failed"), "{line}");
}

/// A chat on another provider speaks of it by name on the question card, the queue and the browser strings.
#[test]
fn a_chat_on_another_provider_names_it_where_the_words_said_claude() {
    let input = serde_json::json!({ "questions": [{ "question": "Which?", "options": [{ "label": "A" }] }, { "question": "And?", "options": [{ "label": "B" }] }] });
    let session = asked("AskUserQuestion", input, serde_json::json!({}));
    let shown = chat::with(|c| {
        c.session = session;
        c.session.hear(&serde_json::json!({ "type": "assistant", "parent_tool_use_id": null, "message": { "content": [{ "type": "tool_use", "id": "h1", "name": "Agent", "input": { "description": "scan", "prompt": "go" } }] } }));
        let mut shown = Vec::new();
        for provider in [None, Some("test-agent/agent".to_owned())] {
            c.provider = provider;
            c.session.queued.clear();
            c.session.queue("and lint", Vec::new(), 1, 1);
            let Some(crate::session::Item::Ask(ask)) = c.session.items.iter().find(|item| matches!(item, crate::session::Item::Ask(_))) else { panic!() };
            let card = wings_plugin::ui::tree_json(ask_node(ask, c).unwrap()).to_string();
            let queue = wings_plugin::ui::tree_json(queued(c).unwrap()).to_string();
            let helpers = wings_plugin::ui::tree_json(crate::pane::strip(c, false).unwrap_or_else(|| Node::new("Row"))).to_string();
            shown.push(format!("{card}{queue}{helpers}"));
        }
        c.provider = None;
        c.session.queued.clear();
        shown
    });
    let (claude, other) = (&shown[0], &shown[1]);
    for said in ["Claude has 2 questions", "Notes for Claude (optional)", "Claude reads it after its current step", "Claude puts what it runs aside"] {
        assert!(claude.contains(said), "{said}");
    }
    for said in ["Test-agent has 2 questions", "Notes for Test-agent (optional)", "Test-agent reads it after its current step", "Test-agent puts what it runs aside"] {
        assert!(other.contains(said), "{said}");
    }
    assert!(!other.contains("Claude"), "nothing says Claude on another provider: {other}");
}

/// A picture pasted into the message box shows above its text as a chip before it is sent, while Claude works too.
#[test]
fn a_pasted_picture_shows_in_the_message_box_before_it_is_sent() {
    fn find(node: &serde_json::Value) -> Option<String> {
        node["props"]["onPasteImage"].as_str().map(str::to_owned).or_else(|| node["children"].as_array()?.iter().find_map(find))
    }
    for working in [false, true] {
        chat::with(|c| {
            c.state = chat::State::Running;
            c.draft = "and now I pasted the image".into();
            c.images.clear();
            c.session.working = working;
        });
        let (tree, handlers) = chat::with(|c| wings_plugin::ui::export(vec![chat_page(c)]));
        let paste = find(&tree[0]).expect("the message box takes pasted pictures");
        assert!(handlers.call(&paste, &serde_json::json!({ "mediaType": "image/png", "data": "AAAA" })));
        assert_eq!(chat::with(|c| c.images.len()), 1);
        let page = chat::with(|c| page_text(c));
        assert!(page.contains("Remove image 1") && page.contains("Image 1"), "working {working}: {page}");
        chat::with(|c| (c.images.clear(), c.draft.clear(), c.session.working = false));
    }
}

/// A picture Wings can't send, pasted or picked, says why in the message box until a picture is added.
#[test]
fn a_picture_that_cant_be_sent_says_why_in_the_message_box() {
    fn find(node: &serde_json::Value) -> Option<String> {
        node["props"]["onPasteImage"].as_str().map(str::to_owned).or_else(|| node["children"].as_array()?.iter().find_map(find))
    }
    chat::with(|c| (c.state = chat::State::Running, c.images.clear(), c.image_note = None));
    let (tree, handlers) = chat::with(|c| wings_plugin::ui::export(vec![chat_page(c)]));
    let paste = find(&tree[0]).expect("the message box takes pasted pictures");
    assert!(handlers.call(&paste, &serde_json::json!({ "error": "The pasted picture couldn't be read" })));
    let page = chat::with(|c| page_text(c));
    assert!(page.contains("The pasted picture couldn't be read"), "{page}");
    assert_eq!(chat::with(|c| c.images.len()), 0);
    chat::add_image("image/png", "AAAA");
    assert!(!chat::with(|c| page_text(c)).contains("couldn't be read"), "a picture added clears it");
    // Of a pick, the pictures are added and the files that aren't pictures said in one line.
    chat::add_picked(vec![
        Err("a.heic isn't a png, jpeg, gif or webp".into()),
        Ok(("image/png".into(), "BBBB".into())),
        Err("b.txt isn't a png, jpeg, gif or webp".into()),
    ]);
    assert_eq!(chat::with(|c| c.images.len()), 2);
    let page = chat::with(|c| page_text(c));
    assert!(page.contains("a.heic isn't a png, jpeg, gif or webp (and 1 more)"), "{page}");
    chat::with(|c| (c.images.clear(), c.image_note = None));
}

/// A picture pasted into the message box shows as a thumbnail of itself, and a click on it opens it large.
#[test]
fn a_pasted_picture_shows_as_itself_and_opens_large() {
    fn image(node: &serde_json::Value) -> Option<serde_json::Value> {
        if node["type"] == "Image" {
            return Some(node.clone());
        }
        node["children"].as_array()?.iter().find_map(image)
    }
    chat::with(|c| {
        c.state = chat::State::Running;
        c.images.clear();
        c.picture = None;
    });
    chat::add_image("image/png", "AAAA");
    let (tree, handlers) = chat::with(|c| wings_plugin::ui::export(vec![chat_page(c)]));
    let thumb = image(&tree[0]).expect("the pasted picture shows as itself");
    let id = crate::images::id("AAAA");
    assert_eq!(thumb["props"]["src"], serde_json::json!(id));
    assert!(handlers.call(thumb["props"]["onClick"].as_str().unwrap(), &serde_json::json!({})));
    assert_eq!(chat::with(|c| c.picture.clone()), Some(id));
    chat::with(|c| (c.images.clear(), c.picture = None));
}

/// Messages to other agents (`peers.rs`): the cards, the strip over the message box and the reply card.
mod peers {
    use super::*;
    use crate::peers::{Peer, State};
    use serde_json::{Value, json};

    fn peer(id: &str, name: &str, state: State) -> Peer {
        Peer { id: id.into(), name: name.into(), project: "shop-api".into(), terminal: false, mark: "claude".into(), state, since: Some(1_000), session: None }
    }

    /// A call of `name` and what it answered, as Claude Code writes them.
    fn called(id: &str, name: &str, input: Value, output: &str, failed: bool) -> Vec<Value> {
        vec![
            json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "id": id, "name": name, "input": input }] } }),
            json!({ "type": "user", "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": id, "content": output, "is_error": failed }] } }),
        ]
    }

    fn sent(id: &str, to: &str, said: &str, output: &str, failed: bool) -> Vec<Value> {
        called(id, crate::peer_call::SEND, json!({ "pane_id": to, "message": said }), output, failed)
    }

    fn reply(text: &str) -> Value {
        json!({ "type": "user", "message": { "role": "user", "content": text } })
    }

    /// The conversation's rows and the strip, as trees in one string.
    fn start(lines: Vec<Value>, peers: Vec<Peer>) -> String {
        crate::peers::hear(peers);
        chat::with(|c| {
            c.session = Session::default();
            for line in &lines {
                c.session.hear(line);
            }
            let rows: Vec<String> = c.session.rows_in(..).filter_map(|(at, row)| item_node(at, row, c, true)).map(|node| wings_plugin::ui::tree_json(node).to_string()).collect();
            let strip = crate::peers::strip(c).map(|node| wings_plugin::ui::tree_json(node).to_string());
            rows.into_iter().chain(strip).collect::<Vec<_>>().join("\n")
        })
    }

    #[test]
    fn a_call_that_messaged_an_agent_is_a_card_with_who_and_what_and_how_it_is_doing() {
        let lines = sent("p1", "tab-4", "Rerun the payment tests", r#"{"sent":true,"submitted":true}"#, false);
        let page = start(lines, vec![peer("tab-4", "Fix checkout", State::Working)]);
        assert!(page.contains("Messaged") && page.contains("Fix checkout") && page.contains("Rerun the payment tests"), "{page}");
        assert!(page.contains("Working") && page.contains("\"since\":1000"), "{page}");
        assert!(page.contains("Waiting for a reply"), "the strip names who Claude waits on: {page}");
    }

    /// Wings restarted and numbered its tabs again: the chat Claude messaged as tab-6 is tab-9 now, and tab-6 another chat.
    /// The card names the chat its last `list_sessions` listed as tab-6, and Open shows tab-9; with no tab running that
    /// session it opens the chat again.
    #[test]
    fn a_card_follows_the_chat_it_messaged_after_wings_numbers_its_tabs_again() {
        let listed = json!({ "panes": [], "tabs": [{ "tabId": "tab-6", "project": "shop-web", "projectPath": "/p/shop-web", "plugin": "chat", "agent": { "state": "idle", "sessionId": "s-meds", "name": "Medication lines" } }] });
        let mut lines = called("l1", "mcp__wings__list_sessions", json!({}), &listed.to_string(), false);
        lines.extend(sent("p1", "tab-6", "It's the environment", r#"{"sent":true,"submitted":true}"#, false));
        let moved = Peer { session: Some("s-meds".into()), ..peer("tab-9", "Medication lines", State::Idle) };
        let other = Peer { session: Some("s-roles".into()), ..peer("tab-6", "Roles step", State::Working) };
        let page = start(lines.clone(), vec![moved, other.clone()]);
        assert!(page.contains("Medication lines") && !page.contains("Roles step"), "{page}");
        assert!(!page.contains("Waiting for a reply"), "the other chat now at tab-6 isn't waited on: {page}");
        let sent_at = || chat::with(|c| c.session.rows_in(..).filter(|(_, row)| matches!(row, crate::session::Row::Call(_))).last().unwrap().0);
        let at = sent_at();
        assert_eq!(chat::with(|c| crate::peers::opens_at(c, at, "tab-6")), crate::peers::Opens::Tab("tab-9".into()), "Open shows the chat where it is now");
        let page = start(lines, vec![other]);
        assert!(page.contains("Medication lines") && page.contains("shop-web"), "named from the list while no tab runs it: {page}");
        let at = sent_at();
        assert!(matches!(chat::with(|c| crate::peers::opens_at(c, at, "tab-6")), crate::peers::Opens::Again(listed) if listed.session == "s-meds" && listed.project_path == "/p/shop-web"), "with none, Open opens its chat again");
    }

    #[test]
    fn a_message_left_in_a_message_box_and_one_that_was_refused_say_so() {
        let mut lines = sent("p1", "tab-6", "Notes", r#"{"sent":true,"submitted":false}"#, false);
        lines.extend(sent("p2", "tab-7", "Check it", "Someone typed into this chat's message box", true));
        let page = start(lines, vec![peer("tab-6", "Docs", State::Working)]);
        assert!(page.contains("In its message box"), "{page}");
        assert!(page.contains("Not sent") && page.contains("Someone typed into this chat"), "{page}");
        assert!(!page.contains("Waiting for a reply"), "a message nobody reads yet is no reply to wait for: {page}");
    }

    #[test]
    fn what_an_agent_sends_back_is_a_reply_card_and_ends_the_wait() {
        let mut lines = sent("p1", "tab-4", "Rerun the tests", r#"{"sent":true,"submitted":true}"#, false);
        lines.push(reply("(Message from the agent in Wings tab tab-4, sent through Wings.)\nTwo still fail."));
        let page = start(lines, vec![peer("tab-4", "Fix checkout", State::Working)]);
        assert!(page.contains("Reply from") && page.contains("Two still fail.") && page.contains("Rerun the tests"), "{page}");
        assert!(!page.contains("(Message from the agent"), "the prefix is not shown as your words: {page}");
        assert!(page.contains("Replied"), "{page}");
        assert!(!page.contains("Waiting for a reply"), "{page}");
    }

    #[test]
    fn a_wake_up_call_is_a_card_from_schedules_and_not_your_words() {
        let page = start(vec![reply("(Message from the Schedules plugin, sent through Wings.)\nYour wake-up call, set for: Every hour.\nCheck the build.")], vec![]);
        assert!(page.contains("Message from") && page.contains("Schedules") && page.contains("Check the build."), "{page}");
        assert!(!page.contains("(Message from the"), "{page}");
    }

    #[test]
    fn a_chat_opened_for_an_agent_is_followed_by_the_tab_its_result_names() {
        let output = "Opened a chat tab in shop-web. Its tabId is tab-5: send_to_agent with it sends the chat a message.";
        let lines = called("o1", crate::peer_call::OPEN, json!({ "project": "shop-web", "prompt": "Review the retry work" }), output, false);
        let page = start(lines, vec![peer("tab-5", "Review retry", State::Needs)]);
        assert!(page.contains("Started a chat") && page.contains("Review retry") && page.contains("Needs you"), "{page}");
    }
}

/// A `SendMessage` to a helper (`peers.rs`).
mod helper_messages {
    use super::*;
    use serde_json::{Value, json};

    fn called(id: &str, name: &str, input: Value, output: &str, failed: bool) -> Vec<Value> {
        vec![
            json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "id": id, "name": name, "input": input }] } }),
            json!({ "type": "user", "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": id, "content": output, "is_error": failed }] } }),
        ]
    }

    fn page(lines: Vec<Value>) -> String {
        chat::with(|c| {
            c.session = Session::default();
            for line in &lines {
                c.session.hear(line);
            }
            let rows: Vec<String> = c.session.rows_in(..).filter_map(|(at, row)| item_node(at, row, c, true)).map(|node| wings_plugin::ui::tree_json(node).to_string()).collect();
            rows.join("\n")
        })
    }

    fn message(to: &str, result: &str, failed: bool) -> Vec<Value> {
        called("m1", "SendMessage", json!({ "to": to, "summary": "Follow up", "message": "Also check the tab case." }), result, failed)
    }

    #[test]
    fn a_message_to_a_helper_is_a_card_that_names_it_and_says_it_was_delivered() {
        let mut lines = called("h1", "Task", json!({ "description": "Survey the parser", "prompt": "x" }), "Surveyed.", false);
        lines.extend(message("Survey the parser", "Message queued for delivery to a1b2c3d4 at its next tool round.", false));
        let page = page(lines);
        assert!(page.contains("Messaged") && page.contains("Survey the parser") && page.contains("helper") && page.contains("Also check the tab case."), "{page}");
        assert!(page.contains("\"text\":\"Done\""), "{page}");
        assert!(!page.contains("SendMessage"), "no plain tool row: {page}");
    }

    #[test]
    fn a_session_that_is_no_helper_and_a_refusal_are_told_apart() {
        let other = page(message("a94c7ef", "Message queued for delivery to a94c7ef at its next tool round.", false));
        assert!(other.contains("another session") && other.contains("Delivered") && other.contains("read at its next step"), "{other}");
        let refused = page(message("zz99", "No agent or teammate is named zz99.", true));
        assert!(refused.contains("Not sent to") && refused.contains("No agent or teammate is named zz99."), "{refused}");
    }

    #[test]
    fn a_refusal_that_is_no_error_result_is_a_failed_message_with_its_first_line() {
        let gone = page(message("host", r#"{"success":false,"message":"No agent named 'host' is reachable.\nUse ListAgents to see everyone you can message."}"#, false));
        assert!(gone.contains("Not sent to") && gone.contains("host") && gone.contains("No agent named 'host' is reachable."), "{gone}");
        assert!(!gone.contains("ListAgents") && !gone.contains("Delivered"), "only the first line, and not delivered: {gone}");
        let stopped = page(message("a1b2c3d4", r#"{"success":false,"message":"Agent \"a1b2c3d4\" was stopped by the user and was not resumed. Start it again."}"#, false));
        assert!(stopped.contains("was stopped by the user and was not resumed"), "{stopped}");
        let refused = page(message("a1b2c3d4", "<tool_use_error>Not allowed in auto mode</tool_use_error>", true));
        assert!(refused.contains("Not sent to") && refused.contains("Not allowed in auto mode"), "{refused}");
    }

    #[test]
    fn a_resumed_agent_a_team_inbox_and_the_varied_queue_texts_are_told_apart_from_failures() {
        let resumed = page(message("a1b2c3d4", r#"{"success":true,"message":"Resuming agent a1b2c3d4","resumedAgentId":"a1b2c3d4"}"#, false));
        assert!(resumed.contains("Picked it up"), "{resumed}");
        let transcript = page(message("a1b2c3d4", r#"{"success":true,"message":"Agent \"a1b2c3d4\" had no active task; resumed from transcript in the background with your message."}"#, false));
        assert!(transcript.contains("Picked it up"), "{transcript}");
        let inbox = page(message("notes", r#"{"success":true,"message":"Message sent to notes's inbox","msg_id":"m1","routing":{}}"#, false));
        assert!(inbox.contains("Delivered") && !inbox.contains("Couldn't"), "{inbox}");
        for tail in ["If it finishes first, it reads this then.", "Moved 1 running tool call to the background."] {
            let text = format!(r#"{{"success":true,"message":"Message queued for delivery to a94c7ef at its next tool round. {tail}"}}"#);
            let page = page(message("a94c7ef", &text, false));
            assert!(page.contains("read at its next step") && !page.contains("Not sent"), "{page}");
        }
    }
}

/// A run with a failed call showed a red tick.
#[test]
fn a_run_with_a_failed_call_is_marked_with_a_cross() {
    let mark = |failed: bool| {
        chat::with(|c| {
            c.session = Session::default();
            let mut tool = call("t1", "Bash", Detail::Plain, "");
            tool.output = Some(("out".into(), failed));
            wings_plugin::ui::tree_json(run(0, &[RunPart::Call(&tool)], c)).to_string()
        })
    };
    let cross = crate::forge_card::CIRCLE_X[1];
    assert!(mark(true).contains(cross) && !mark(true).contains(crate::pane::TASKS[1]));
    assert!(!mark(false).contains(cross) && mark(false).contains(crate::pane::TASKS[1]));
}

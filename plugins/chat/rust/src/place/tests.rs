use std::{cell::RefCell, rc::Rc};

use serde_json::{Value, json};

use super::*;
use crate::pull;

/// The first node of `tree` that `matches`.
fn find<'a>(tree: &'a Value, matches: &dyn Fn(&Value) -> bool) -> Option<&'a Value> {
    if matches(tree) {
        return Some(tree);
    }
    tree["children"].as_array().into_iter().flatten().find_map(|child| find(child, matches))
}

fn titled<'a>(tree: &'a Value, title: &str) -> Option<&'a Value> {
    find(tree, &|node| node["props"]["title"] == title)
}

/// Wings as the card asks it: every call kept, and git's answers by subcommand.
fn world() -> Rc<RefCell<Vec<(String, Value)>>> {
    world_with(None)
}

/// `world`, with the PR tracker answering `tracker` for the branch's pull request.
fn world_with(tracker: Option<&'static str>) -> Rc<RefCell<Vec<(String, Value)>>> {
    git::forget_repo_roots();
    let calls: Rc<RefCell<Vec<(String, Value)>>> = Rc::default();
    let kept = calls.clone();
    host::testing::answer(move |method, params| {
        kept.borrow_mut().push((method.to_owned(), params.clone()));
        if let (Some(text), "callTool") = (tracker, method) {
            return Ok(json!({ "text": text }));
        }
        if method != "exec" {
            return Ok(json!({ "id": "chat:1" }));
        }
        let args: Vec<&str> = params["args"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        let stdout = match (params["program"].as_str().unwrap(), args[0]) {
            (_, "rev-parse") if args.contains(&"--show-toplevel") => "/work/shop\n",
            (_, "rev-parse") => "origin/main\n",
            (_, "merge-base") => "c0ffee1\n",
            (_, "for-each-ref") => "refs/heads/feature/pay\nrefs/heads/main\n",
            (_, "diff") if args.contains(&"--numstat") => "12\t3\tsrc/cart.ts\0",
            (_, "diff") if args.contains(&"--name-status") => "M\0src/cart.ts\0",
            (_, "diff") => "diff --git a/src/cart.ts b/src/cart.ts\n--- a/src/cart.ts\n+++ b/src/cart.ts\n@@ -1 +1,2 @@\n-a\n+b\n+c\n",
            _ => "",
        };
        Ok(json!({ "code": 0, "stdout": stdout, "stderr": "" }))
    });
    calls
}

fn ready(branch: &str) {
    crate::branch::close();
    with(|s| *s = State::default());
    chat::with(|c| {
        c.cwd = "/work/shop".into();
        c.folder = "shop".into();
        c.branch = Some(branch.into());
        c.session.working = false;
    });
    crate::open_in::set_editors(&[("vscode", "VS Code"), ("zed", "Zed")]);
    pull::with(|p| (p.branch, p.load) = (Some(branch.into()), pull::Load::NoPr));
}

fn done() {
    crate::branch::close();
    crate::open_in::set_editors(&[]);
    pull::with(|p| p.load = pull::Load::Idle);
    chat::with(|c| (c.session.working, c.session.edits) = (false, Default::default()));
}

fn found_pull() {
    let pr = pull::Pr {
        number: 412,
        reference: "#412".into(),
        title: "Round the discount in cents".into(),
        url: "https://github.com/acme/shop/pull/412".into(),
        state: pull::State::Open,
        draft: false,
        review: String::new(),
        checks: (3, 0, 0, 0),
        pending: Vec::new(),
        mergeable: true,
        github: true,
        auto: false,
        base: Some("release".into()),
    };
    pull::with(|p| p.load = pull::Load::Found(pr));
}

fn card_json() -> String {
    chat::with(|c| wings_plugin::ui::tree_json(crate::branch::panel(c).expect("the card")).to_string())
}

/// What the card's node that `pick` finds does when pressed (or changed to `payload`), and lets what it starts run.
fn press(pick: &dyn Fn(&Value) -> bool, event: &str, payload: Value) {
    let (tree, handlers) = chat::with(|c| wings_plugin::ui::export(vec![crate::branch::panel(c).expect("the card")]));
    let node = find(&tree[0], pick).unwrap_or_else(|| panic!("nothing to press in {tree}"));
    assert!(handlers.call(node["props"][event].as_str().unwrap(), &payload));
    task::block_on(async {});
}

fn click(title: &str) {
    press(&|node| node["props"]["title"] == title, "onClick", json!({}));
}

fn args_of(calls: &Rc<RefCell<Vec<(String, Value)>>>) -> Vec<Vec<String>> {
    calls.borrow().iter().filter(|(method, _)| method == "exec").map(|(_, params)| params["args"].as_array().unwrap().iter().map(|arg| arg.as_str().unwrap().to_owned()).collect()).collect()
}

#[test]
fn a_script_is_a_one_line_command_that_is_not_an_option() {
    assert!(valid("make check"));
    assert!(!valid("") && !valid("-rf /") && !valid("a\nb") && !valid(&"x".repeat(COMMAND_MAX + 1)));
}

/// The header's one button opens the card in two groups: the folder, the editor and the scripts, then the branch, its pull
/// request with Merge and the changes. It is lit while open.
#[test]
fn the_header_button_opens_a_card_with_the_folder_group_and_the_branch_group() {
    world();
    ready("feature/pay");
    found_pull();
    let button = wings_plugin::ui::tree_json(chat::with(|c| header_button(c))).to_string();
    assert!(button.contains("Where this chat works") && button.contains("\"variant\":\"ghost\""), "{button}");
    assert!(chat::with(|c| crate::branch::panel(c)).is_none());
    toggle();
    task::block_on(async {});
    assert!(wings_plugin::ui::tree_json(chat::with(|c| header_button(c))).to_string().contains("\"variant\":\"secondary\""), "lit while open");
    let card = card_json();
    assert!(card.contains("\"variant\":\"rows\""), "two groups split by a hairline: {card}");
    let (folder, branch) = card.split_once("\"text\":\"feature/pay\"").expect("the branch group comes second");
    for said in ["shop", "Show the folder in the file manager", "Open in VS Code", "Open in another editor", "Add project script"] {
        assert!(folder.contains(said), "{said}: {folder}");
    }
    for said in ["Round the discount in cents", "#412", "Merge", "Changes vs release", "+12", "−3"] {
        assert!(branch.contains(said), "{said}: {branch}");
    }
    assert!(!branch.contains("Create PR"), "{branch}");
    // Zed is the other editor, under the chevron; the chosen one is the row.
    assert!(folder.contains("Open in Zed") && folder.matches("Open in VS Code").count() == 1, "{folder}");
    toggle();
    assert!(chat::with(|c| crate::branch::panel(c)).is_none());
    done();
}

#[test]
fn without_a_pull_request_the_card_offers_create_pr_and_the_branch_row_opens_the_list() {
    world();
    ready("feature/pay");
    toggle();
    let card = card_json();
    assert!(card.contains("Create PR") && !card.contains("Merge"), "{card}");
    click("Switch branch");
    assert!(chat::with(|c| wings_plugin::ui::tree_json(crate::branch::panel(c).unwrap()).to_string()).contains("Find a branch"));
    // The branch row is off while Claude works, as before.
    crate::branch::close();
    chat::with(|c| c.session.working = true);
    toggle();
    let working = chat::with(|c| wings_plugin::ui::tree_json(crate::branch::panel(c).unwrap()));
    let row = titled(&working, "Claude is working on a turn: switch branch when it is done").expect("the branch row");
    assert_eq!(row["props"]["disabled"], true, "{working}");
    done();
}

/// The card shows the pull request once, as a row with its state and Merge; what else can be done to it is in the row's "…"
/// menu, by what the pull request is (the side panel's section is gone).
#[test]
fn the_card_has_one_pull_request_entry_and_its_menu_holds_the_other_actions() {
    world();
    ready("feature/pay");
    let set = |review: &str, checks: (u64, u64, u64, u64), mergeable: bool, auto: bool| {
        found_pull();
        pull::with(|p| {
            if let pull::Load::Found(pr) = &mut p.load {
                (pr.review, pr.checks, pr.mergeable, pr.auto) = (review.into(), checks, mergeable, auto);
            }
        });
        toggle();
        let card = card_json();
        toggle();
        card
    };
    let ready_card = set("Approved", (4, 0, 0, 0), true, false);
    assert!(!ready_card.contains("\"Pull request\""), "no section: {ready_card}");
    assert_eq!(ready_card.matches("\"text\":\"Round the discount in cents\"").count(), 1, "one entry: {ready_card}");
    assert!(ready_card.contains("#412 · Approved · 4 passed") && ready_card.contains("\"text\":\"Merge\""), "{ready_card}");
    for said in ["View in the browser", "Address review comments"] {
        assert!(ready_card.contains(said), "{said}: {ready_card}");
    }
    assert!(!ready_card.contains("Fix CI") && !ready_card.contains("Merge when ready") && !ready_card.contains("Cancel auto-merge"), "{ready_card}");
    let failing = set("Changes requested", (3, 1, 0, 0), false, false);
    assert!(failing.contains("Changes requested · 1 failed, 3 passed") && failing.contains("Fix CI") && failing.contains("Merge when ready"), "{failing}");
    assert!(!failing.contains("\"text\":\"Merge\""), "Merge only where it can merge: {failing}");
    let waiting = set("Approved", (3, 0, 2, 0), false, false);
    assert!(waiting.contains("2 running") && waiting.contains("Merge when ready") && !waiting.contains("Fix CI"), "{waiting}");
    let armed = set("Approved", (3, 0, 2, 0), false, true);
    assert!(armed.contains("auto-merge on") && armed.contains("Cancel auto-merge") && !armed.contains("Merge when ready"), "{armed}");
    done();
}

/// "Changes vs <target>": the working tree against the merge base with the pull request's target branch, else the remote's
/// default, with the counts; a click opens that in the diff viewer under that title.
#[test]
fn changes_vs_the_target_read_the_merge_base_and_open_in_the_viewer() {
    let calls = world();
    ready("feature/pay");
    toggle();
    task::block_on(async {});
    let card = card_json();
    assert!(card.contains("Changes vs main") && card.contains("+12") && card.contains("−3"), "{card}");
    let git = args_of(&calls);
    assert!(git.iter().any(|args| args == &["merge-base", "HEAD", "origin/main"]), "{git:?}");
    assert!(git.iter().any(|args| args[0] == "diff" && args.contains(&"c0ffee1".to_owned()) && args.contains(&"--numstat".to_owned())), "read against the merge base: {git:?}");
    click("1 file changed against main, in the diff viewer");
    let opened: Vec<Value> = calls.borrow().iter().filter(|(method, _)| method == "openDiff").map(|(_, params)| params.clone()).collect();
    assert_eq!(opened.len(), 1);
    assert_eq!((opened[0]["title"].as_str(), opened[0]["cwd"].as_str(), opened[0]["allowNewComments"].as_bool()), (Some("Changes vs main"), Some("/work/shop"), Some(true)));
    let shown: Vec<Value> = calls.borrow().iter().filter(|(method, _)| method == "updateDiff").map(|(_, params)| params.clone()).collect();
    assert!(shown[0]["patch"].as_str().is_some_and(|patch| patch.contains("src/cart.ts")), "{shown:?}");
    // With an open pull request the target is the branch it goes to.
    found_pull();
    toggle();
    toggle();
    task::block_on(async {});
    assert!(card_json().contains("Changes vs release"));
    assert!(args_of(&calls).iter().any(|args| args == &["merge-base", "HEAD", "origin/release"]));
    done();
}

/// On the target branch itself nothing is compared: the uncommitted changes show, as the card did before.
#[test]
fn on_the_target_branch_the_row_is_the_uncommitted_changes() {
    world();
    ready("main");
    let result = json!({ "filePath": "/work/shop/src/cart.ts", "oldString": "a", "newString": "b\nc", "originalFile": "a\n",
        "structuredPatch": [{ "oldStart": 1, "oldLines": 1, "newStart": 1, "newLines": 2, "lines": ["-a", "+b", "+c"] }], "userModified": false, "replaceAll": false });
    let edit = json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "tool_use_id": "e1", "content": "updated" }] }, "tool_use_result": result });
    chat::with(|c| c.session.edits.heard(&edit, 1));
    toggle();
    task::block_on(async {});
    let card = card_json();
    assert!(!card.contains("Changes vs") && card.contains("1 changed file"), "{card}");
    done();
}

/// A saved script shows as a row, and a click runs it in a terminal beside the chat, in the folder, through `sh -c` so the
/// pane's shell stays open afterwards. Adding keeps one for this folder only, and its x removes it.
#[test]
fn a_saved_project_script_shows_and_a_click_opens_a_terminal_that_runs_it() {
    let calls = world();
    ready("feature/pay");
    let mut all = prefs::ProjectScripts::new();
    all.insert("/work/shop".into(), vec![Script { name: "Test".into(), command: "make check".into() }]);
    all.insert("/work/other".into(), vec![Script { name: "Elsewhere".into(), command: "make".into() }]);
    toggle();
    with(|s| s.scripts = Some(all));
    let card = card_json();
    assert!(card.contains("\"text\":\"Test\"") && !card.contains("Elsewhere"), "only this folder's scripts: {card}");
    click("Run `make check` in a terminal beside the chat");
    let opened: Vec<Value> = calls.borrow().iter().filter(|(method, _)| method == "openPane").map(|(_, params)| params.clone()).collect();
    assert_eq!(opened.len(), 1, "{:?}", calls.borrow());
    let run = (opened[0]["command"].as_str(), opened[0]["args"].clone(), opened[0]["cwd"].as_str(), opened[0]["placement"].as_str());
    assert_eq!(run, (Some("sh -c"), json!(["make check"]), Some("/work/shop"), Some("beside")));
    // The x takes it away from this folder and leaves the other's.
    press(&|node| node["props"]["label"] == "Remove the script", "onClick", json!({}));
    let kept = with(|s| s.scripts.clone()).unwrap();
    assert_eq!((kept.get("/work/shop"), kept.get("/work/other").map(Vec::len)), (None, Some(1)));
    done();
}

#[test]
fn the_add_form_keeps_a_named_script_for_this_folder_and_needs_a_command() {
    world();
    ready("feature/pay");
    toggle();
    press(&|node| node["props"]["title"] == "Save a command for this folder, to run in a terminal beside the chat", "onClick", json!({}));
    let form = card_json();
    assert!(form.contains("\"label\":\"Name\"") && form.contains("\"label\":\"Command\""), "{form}");
    let save = |tree: &Value| find(tree, &|node| node["type"] == "Button" && node["children"][0]["text"] == "Save").map(|node| node["props"]["disabled"] == true);
    assert_eq!(save(&serde_json::from_str(&form).unwrap()), Some(true), "no command yet");
    press(&|node| node["props"]["label"] == "Name", "onChange", json!({ "value": "Check" }));
    press(&|node| node["props"]["label"] == "Command", "onChange", json!({ "value": "make check" }));
    press(&|node| node["type"] == "Button" && node["children"][0]["text"] == "Save", "onClick", json!({}));
    assert_eq!(with(|s| s.scripts.clone()).unwrap().get("/work/shop"), Some(&vec![Script { name: "Check".into(), command: "make check".into() }]));
    let card = card_json();
    assert!(card.contains("\"Check\"") && !card.contains("\"label\":\"Command\""), "{card}");
    done();
}

/// A pull request found after the card opened (a chat that opens with the card already open) moves the comparison to the
/// branch it goes to, on any forge: here one on Azure DevOps that goes to `develop`.
#[test]
fn a_pull_request_found_later_moves_the_comparison_to_the_branch_it_goes_to() {
    const AZURE: &str = r##"{ "supported": true, "found": true, "github": false, "number": 8376, "ref": "#8376", "title": "Add the roles", "url": "https://dev.azure.com/acme/shop/_git/shop/pullrequest/8376", "state": "open", "draft": false, "checks": {}, "mergeable": false, "base": "develop" }"##;
    let calls = world_with(Some(AZURE));
    ready("feature/pay");
    show(true);
    task::block_on(async {});
    assert!(card_json().contains("Changes vs main"));
    pull::refresh();
    task::block_on(async {});
    let card = card_json();
    assert!(card.contains("Changes vs develop") && card.contains("#8376"), "{card}");
    assert!(args_of(&calls).iter().any(|args| args == &["merge-base", "HEAD", "origin/develop"]));
    done();
}

/// While the card is open its changes follow what the chat reads of git (a turn's edits, a switch); a shut card reads
/// nothing.
#[test]
fn an_open_card_reads_the_changes_again_and_a_shut_one_does_not() {
    let calls = world();
    ready("feature/pay");
    toggle();
    task::block_on(async {});
    assert!(card_json().contains("Changes vs main"));
    found_pull();
    refresh();
    task::block_on(async {});
    assert!(card_json().contains("Changes vs release"));
    toggle();
    let before = args_of(&calls).len();
    refresh();
    task::block_on(async {});
    assert_eq!(args_of(&calls).len(), before);
    done();
}

/// The card stays as you left it: its button keeps open or closed for every chat, a chat opens with the card so, and one
/// opened from another chat while it already is reads nothing again.
#[test]
fn the_card_is_kept_open_or_closed_for_every_chat() {
    let calls = world();
    ready("feature/pay");
    let heard: Rc<RefCell<Vec<bool>>> = Rc::default();
    let kept = heard.clone();
    prefs::place_card().on_change(move |open| kept.borrow_mut().push(*open));
    toggle();
    toggle();
    assert_eq!(*heard.borrow(), [true, false]);
    show(true);
    task::block_on(async {});
    assert!(card_json().contains("Changes vs main"));
    let reads = args_of(&calls).len();
    show(true);
    task::block_on(async {});
    assert_eq!(args_of(&calls).len(), reads, "already open: nothing read again");
    show(false);
    assert!(chat::with(|c| crate::branch::panel(c)).is_none());
    done();
}

/// The card's third group lists the session's background tasks as the side panel does, and is not there without any.
#[test]
fn the_card_lists_a_running_background_task_in_a_third_group_and_has_none_without_one() {
    world();
    ready("feature/pay");
    toggle();
    task::block_on(async {});
    assert!(!card_json().contains("Background tasks"), "no group without tasks");
    assert!(!wings_plugin::ui::tree_json(chat::with(|c| header_button(c))).to_string().contains("\"Dot\""));
    chat::with(|c| {
        c.session.tasks = vec![crate::session::Task { id: "a".into(), kind: "local_bash".into(), description: "Run the dev server".into(), call: String::new(), started: 1000, ended: None, ended_at: 0, stopping: false, output: None, error: None, ambient: false }];
    });
    let card = card_json();
    assert!(card.contains("Background tasks · 1 running") && card.contains("Run the dev server"), "{card}");
    assert!(card.contains("Stop this task"), "{card}");
    toggle();
    let button = wings_plugin::ui::tree_json(chat::with(|c| header_button(c))).to_string();
    assert!(button.contains("\"Dot\"") && button.contains("A background task is running"), "{button}");
    chat::with(|c| c.session.tasks.clear());
    done();
}

/// What the side panel used to hold is in the card now, each group only while it has something: a subagent is a group of
/// its own, a block auto mode made another, and none of them is there before.
#[test]
fn the_card_has_the_subagents_group_while_the_session_has_one() {
    world();
    ready("feature/pay");
    chat::with(|c| c.session = crate::session::Session::default());
    toggle();
    task::block_on(async {});
    assert!(!card_json().contains("Subagents"), "no group without subagents");
    chat::with(|c| {
        c.session.hear(&json!({ "type": "assistant", "parent_tool_use_id": null, "message": { "role": "assistant", "content": [{ "type": "tool_use", "id": "toolu_8", "name": "Agent", "input": { "description": "scan the parser", "subagent_type": "Explore", "prompt": "scan" } }] } }));
    });
    let card = card_json();
    assert!(card.contains("Subagents · ") && card.contains("scan the parser"), "{card}");
    assert!(card.contains("\"scroll\":true"), "the card scrolls inside itself: {card}");
    chat::with(|c| c.session = crate::session::Session::default());
    done();
}

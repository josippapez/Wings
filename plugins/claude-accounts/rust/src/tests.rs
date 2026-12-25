use crate::{
    accounts::{Account, Loaded, Project, account_label, distinct_start_label, load, name_problem, sign_in_label, start_label},
    actions,
    state::{set_project, with},
    views::{self, form_problem, start_aria_label, start_title},
};
use serde_json::{Value, json};
use std::{cell::RefCell, rc::Rc};
use wings_plugin::{host::testing, task::block_on};

type Calls = Rc<RefCell<Vec<(String, Value)>>>;

/// Answers Wings' calls with made-up accounts and projects, and keeps each call. `fail` is a method that is refused.
fn wings(fail: Option<&'static str>) -> Calls {
    let calls: Calls = Rc::default();
    let seen = calls.clone();
    testing::answer(move |method, params| {
        seen.borrow_mut().push((method.to_owned(), params.clone()));
        if fail == Some(method) {
            return Err(format!("{method} refused"));
        }
        Ok(match method {
            "claudeAccounts" => json!({
                "accounts": [
                    { "name": null, "dir": "/home/ada/.claude", "email": "ada@example.com", "signedIn": true, "authMethod": "claude.ai", "sharesSetup": false },
                    { "name": "work", "dir": "/home/ada/.claude-work", "email": "ada@acme.example", "signedIn": true, "authMethod": "claude.ai", "sharesSetup": true },
                    { "name": "client-a", "dir": "/home/ada/.claude-client-a", "email": null, "signedIn": false, "authMethod": "none", "sharesSetup": true },
                ],
                "projects": { "/p/web": "work" },
            }),
            "projects" => json!([{ "id": "/p/web", "name": "web", "path": "/p/web" }, { "id": "/p/api", "name": "api", "path": "/p/api" }]),
            "openPane" => json!({ "paneId": "7" }),
            "exec" => json!({ "code": 0, "stdout": "", "stderr": "" }),
            _ => Value::Null,
        })
    });
    calls
}

fn made(calls: &Calls, method: &str) -> Vec<Value> {
    calls.borrow().iter().filter(|(m, _)| m == method).map(|(_, p)| p.clone()).collect()
}

fn account(name: Option<&str>, email: Option<&str>, signed_in: bool) -> Account {
    Account { name: name.map(str::to_owned), dir: String::new(), email: email.map(str::to_owned), signed_in, shares_setup: false }
}

fn web() -> Project {
    Project { id: "/p/web".into(), name: "web".into(), path: "/p/web".into() }
}

fn loaded() -> Loaded {
    block_on(load()).unwrap()
}

#[test]
fn an_account_is_called_by_its_email_when_known_else_its_name() {
    let (default, named, bare) = (account(None, Some("ada@example.com"), true), account(Some("work"), Some("ada@acme.example"), true), account(Some("client-a"), None, true));
    assert_eq!(account_label(&default), "ada@example.com (default)");
    assert_eq!(account_label(&named), "ada@acme.example (work)");
    assert_eq!(account_label(&bare), "client-a");
    assert_eq!(account_label(&account(None, None, true)), "Default");
    assert_eq!(start_label(&named), "ada@acme.example");
    assert_eq!(start_label(&bare), "client-a");
    assert_eq!(start_label(&account(None, None, true)), "Default");
}

#[test]
fn the_list_says_who_is_signed_in_or_that_nobody_is() {
    assert_eq!(sign_in_label(&account(None, Some("ada@example.com"), true)), "ada@example.com");
    assert_eq!(sign_in_label(&account(None, None, true)), "Signed in");
    assert_eq!(sign_in_label(&account(Some("old"), Some("ada@example.com"), false)), "Not signed in (was ada@example.com)");
    assert_eq!(sign_in_label(&account(Some("new"), None, false)), "Not signed in");
}

#[test]
fn a_name_is_what_wings_accepts_and_not_taken() {
    let existing = [account(Some("work"), None, true)];
    assert_eq!(name_problem("client-a", &existing), None);
    assert_eq!(name_problem(&"a".repeat(32), &existing), None);
    assert_eq!(name_problem(&"a".repeat(33), &existing).as_deref(), Some("Use 32 characters or fewer."));
    assert_eq!(name_problem("Work", &existing).as_deref(), Some("Use only lowercase letters, digits and dashes."));
    assert_eq!(name_problem("my_work", &existing).as_deref(), Some("Use only lowercase letters, digits and dashes."));
    assert_eq!(name_problem("-work", &existing).as_deref(), Some("Start with a letter or a digit."));
    assert_eq!(name_problem("work", &existing).as_deref(), Some("There is an account called work already."));
}

#[test]
fn wrong_characters_show_as_typed_and_an_empty_name_waits_for_add() {
    assert_eq!(form_problem("", false, &[]), None);
    assert_eq!(form_problem("", true, &[]).as_deref(), Some("Enter a name for the account."));
    assert_eq!(form_problem("No", false, &[]).as_deref(), Some("Use only lowercase letters, digits and dashes."));
}

#[test]
fn the_accounts_and_the_projects_that_use_them_load_together() {
    let calls = wings(None);
    let data = loaded();
    assert_eq!(data.accounts.len(), 3);
    assert_eq!(data.account_of("/p/web"), Some("work"));
    assert_eq!(data.account_of("/p/api"), None);
    // The default account is the one a project that isn't listed uses.
    assert_eq!(data.projects_using(&data.accounts[0]), ["api"]);
    assert_eq!(data.projects_using(&data.accounts[1]), ["web"]);
    assert!(data.projects_using(&data.accounts[2]).is_empty());
    assert!(!data.accounts[2].signed_in && data.accounts[2].shares_setup);
    assert_eq!(made(&calls, "claudeAccounts").len(), 1);
}

#[test]
fn a_load_that_fails_says_why_and_keeps_what_it_had() {
    wings(Some("claudeAccounts"));
    with(|s| s.data = Some(Loaded::default()));
    block_on(actions::reload());
    with(|s| {
        assert_eq!(s.error.as_deref(), Some("claudeAccounts refused"));
        assert_eq!(s.data, Some(Loaded::default()));
    });
}

#[test]
fn picking_an_account_gives_it_to_the_project_and_says_so() {
    let calls = wings(None);
    block_on(actions::reload());
    block_on(actions::pick(web(), "~default".into()));
    // The default account goes as null.
    assert_eq!(made(&calls, "setClaudeAccount"), [json!({ "projectId": "/p/web", "name": null })]);
    // It loaded again after, and nothing started Claude.
    assert_eq!(made(&calls, "claudeAccounts").len(), 2);
    assert!(made(&calls, "openPane").is_empty());
    with(|s| {
        assert_eq!(s.note.as_ref().map(|n| (n.added, n.label.as_str())), Some((false, "ada@example.com (default)")));
        assert_eq!(s.picked, None);
    });
    block_on(actions::pick(web(), "client-a".into()));
    assert_eq!(made(&calls, "setClaudeAccount")[1], json!({ "projectId": "/p/web", "name": "client-a" }));
}

#[test]
fn picking_the_account_the_project_has_does_nothing() {
    let calls = wings(None);
    block_on(actions::reload());
    block_on(actions::pick(web(), "work".into()));
    assert!(made(&calls, "setClaudeAccount").is_empty());
    with(|s| assert_eq!(s.note, None));
}

#[test]
fn a_refused_switch_shows_the_error_and_no_message() {
    wings(None);
    block_on(actions::reload());
    let calls = wings(Some("setClaudeAccount"));
    block_on(actions::pick(web(), "client-a".into()));
    with(|s| {
        assert_eq!(s.action("swap").error.as_deref(), Some("setClaudeAccount refused"));
        assert_eq!((s.note.clone(), s.picked.clone()), (None, None));
    });
    // The list isn't loaded again for a change that didn't happen.
    assert_eq!(made(&calls, "claudeAccounts").len(), 0);
}

#[test]
fn open_claude_runs_it_in_the_project_under_the_projects_own_account() {
    let calls = wings(None);
    block_on(actions::open_claude(web()));
    // No `claudeAccount` at all: the project's own.
    assert_eq!(made(&calls, "openPane"), [json!({ "command": "claude", "args": [], "cwd": "/p/web", "placement": "tab" })]);
}

#[test]
fn start_claude_runs_it_as_another_account_and_leaves_the_project_alone() {
    let calls = wings(None);
    block_on(actions::start_claude(web(), Some("client-a".into())));
    block_on(actions::start_claude(web(), None));
    let panes = made(&calls, "openPane");
    assert_eq!(panes[0]["claudeAccount"], "client-a");
    // The default account is an explicit null.
    assert!(panes[1].as_object().unwrap().get("claudeAccount").is_some_and(Value::is_null));
    assert_eq!(panes[1]["command"], "claude");
    assert!(made(&calls, "setClaudeAccount").is_empty());
}

#[test]
fn use_my_default_setup_is_turned_on_and_off_by_name_and_the_list_loads_again() {
    let calls = wings(None);
    block_on(actions::share_setup("work".into(), false));
    assert_eq!(made(&calls, "shareClaudeSetup"), [json!({ "name": "work", "on": false })]);
    assert_eq!(made(&calls, "claudeAccounts").len(), 1);
    // The box stops showing the choice just made.
    with(|s| assert!(s.shares.is_empty()));
}

#[test]
fn a_refused_setup_change_says_why() {
    wings(Some("shareClaudeSetup"));
    block_on(actions::share_setup("work".into(), true));
    with(|s| assert_eq!(s.action("share:work").error.as_deref(), Some("shareClaudeSetup refused")));
}

#[test]
fn signing_in_runs_claude_auth_login_as_the_account_and_loads_the_accounts_again() {
    let calls = wings(None);
    block_on(actions::sign_in("k".into(), Some("client-a".into()), "/p/web".into()));
    let ran = made(&calls, "exec");
    assert_eq!((ran.len(), ran[0]["program"].clone(), ran[0]["args"].clone(), ran[0]["cwd"].clone()), (1, json!("claude"), json!(["auth", "login"]), json!("/p/web")), "{ran:?}");
    assert_eq!(ran[0]["account"]["pick"]["name"], "client-a");
    assert!(made(&calls, "openPane").is_empty(), "no terminal to type in");
    assert_eq!(made(&calls, "claudeAccounts").len(), 1, "the list is read again once the sign-in ends");
    with(|s| assert!(!s.action("k").busy && s.action("k").error.is_none()));
}

#[test]
fn a_sign_in_that_does_not_finish_says_why_and_leaves_the_list_alone() {
    let calls = wings(None);
    with(|s| s.actions.clear());
    testing::answer(|method, _| Ok(if method == "exec" { json!({ "code": 1, "stdout": "", "stderr": "Login timed out\n" }) } else { Value::Null }));
    block_on(actions::sign_in("k".into(), None, "/p/web".into()));
    with(|s| assert_eq!(s.action("k").error.as_deref(), Some("Login timed out")));
    assert!(made(&calls, "claudeAccounts").is_empty());
}

/// The buttons of `tree` labelled `label`.
fn buttons<'a>(tree: &'a Value, label: &str, found: &mut Vec<&'a Value>) {
    // A button's label is its text, or the text after its icon.
    let says = |child: &Value| child["text"] == label || (child["type"] == "Text" && child["children"][0]["text"] == label);
    if tree["type"] == "Button" && tree["children"].as_array().is_some_and(|children| children.iter().any(says)) {
        found.push(tree);
    }
    for child in tree["children"].as_array().into_iter().flatten() {
        buttons(child, label, found);
    }
}

/// The sidebar's "Sign in" buttons with the accounts from `wings` loaded and `project` on screen.
fn sidebar_sign_ins(project: Option<Project>) -> Vec<Value> {
    wings(None);
    block_on(actions::reload());
    with(|s| s.project = Some(project));
    let tree = json!({ "children": wings_plugin::ui::export(views::sidebar()).0 });
    let mut found = vec![];
    buttons(&tree, "Sign in", &mut found);
    found.into_iter().cloned().collect()
}

#[test]
fn a_signed_out_account_has_a_sign_in_button_that_works_with_no_project_open() {
    let found = sidebar_sign_ins(None);
    assert_eq!(found.len(), 1, "client-a is the one signed out: {found:?}");
    assert!(found[0]["props"]["disabled"].is_null(), "a sign-in only needs somewhere to run claude: {found:?}");
}

#[test]
fn adding_an_account_names_it_for_the_project_and_opens_claude_there() {
    let calls = wings(None);
    block_on(actions::reload());
    with(|s| {
        s.adding = true;
        s.name = "client-b".into();
    });
    block_on(actions::add_account(web()));
    let order: Vec<String> = calls.borrow().iter().map(|(m, _)| m.clone()).filter(|m| m != "projects").collect();
    assert_eq!(order, ["claudeAccounts", "setClaudeAccount", "claudeAccounts", "openPane"]);
    assert_eq!(made(&calls, "setClaudeAccount"), [json!({ "projectId": "/p/web", "name": "client-b" })]);
    // `claude` opens under the new account, which is the project's now: no `claudeAccount` is sent.
    assert_eq!(made(&calls, "openPane"), [json!({ "command": "claude", "args": [], "cwd": "/p/web", "placement": "tab" })]);
    with(|s| {
        assert_eq!(s.note.as_ref().map(|n| (n.added, n.label.as_str())), Some((true, "client-b")));
        // The form is closed and empty.
        assert!((!s.adding, s.name.is_empty(), !s.submitted) == (true, true, true));
    });
}

#[test]
fn adding_an_account_with_no_name_or_a_bad_one_calls_nothing() {
    let calls = wings(None);
    block_on(actions::reload());
    for name in ["", "Work", "work"] {
        with(|s| s.name = name.into());
        block_on(actions::add_account(web()));
    }
    assert!(made(&calls, "setClaudeAccount").is_empty() && made(&calls, "openPane").is_empty());
    with(|s| assert!(s.submitted));
}

#[test]
fn another_project_starts_without_the_last_ones_message() {
    wings(None);
    set_project(&json!({ "id": "/p/web", "name": "web", "path": "/p/web" }));
    with(|s| s.note = Some(crate::state::Note { added: false, label: "work".into() }));
    // Renamed, still the same project: the message stays.
    set_project(&json!({ "id": "/p/web", "name": "website", "path": "/p/web" }));
    with(|s| assert!(s.note.is_some()));
    set_project(&json!({ "id": "/p/api", "name": "api", "path": "/p/api" }));
    with(|s| assert!(s.note.is_none()));
    // No project open is known, and is not the same as not knowing.
    set_project(&Value::Null);
    with(|s| assert_eq!(s.project, Some(None)));
}

#[test]
fn a_start_button_is_named_as_it_was_for_a_screen_reader() {
    assert_eq!(start_aria_label("ada@acme.example", false), "Start Claude as ada@acme.example");
    assert_eq!(start_aria_label("client-a", true), "Start Claude as client-a, not signed in");
}

#[test]
fn a_start_button_says_what_it_does_as_the_screen_before_the_port_did() {
    assert_eq!(start_title("ada@acme.example", false, true), "Start Claude as ada@acme.example in a new terminal. The project keeps the default account.");
    assert_eq!(start_title("client-a", true, false), "Start Claude as client-a in a new terminal. It is not signed in, so Claude won't use its plan. The project keeps its own account.");
}

#[test]
fn a_signed_out_account_is_told_once_and_again_after_it_has_signed_in_and_out() {
    use crate::signed_out::newly_signed_out;
    use std::collections::HashSet;
    let mut told = HashSet::new();
    let (mut default, mut work) = (account(None, None, true), account(Some("work"), None, false));
    let names = |found: Vec<&Account>| found.iter().map(|a| a.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(newly_signed_out(&mut told, &[default.clone(), work.clone()])), [Some("work".to_owned())]);
    assert!(newly_signed_out(&mut told, &[default.clone(), work.clone()]).is_empty(), "not again while it stays signed out");
    work.signed_in = true;
    assert!(newly_signed_out(&mut told, &[default.clone(), work.clone()]).is_empty());
    work.signed_in = false;
    default.signed_in = false;
    assert_eq!(names(newly_signed_out(&mut told, &[default, work])), [None, Some("work".to_owned())]);
}

#[test]
fn the_project_name_is_a_page_title_not_a_larger_one() {
    wings(None);
    block_on(actions::reload());
    with(|s| s.project = Some(Some(web())));
    let tree = wings_plugin::ui::tree_json(views::sidebar().remove(1)).to_string();
    let at = tree.find(r#""text":"web""#).expect(&tree);
    let name = &tree[at..at + tree[at..].find(r#""type":"Text""#).expect(&tree)];
    assert!(!name.contains("large"), "{tree}");
}

fn nodes<'a>(tree: &'a Value, kind: &str, found: &mut Vec<&'a Value>) {
    if tree["type"] == kind {
        found.push(tree);
    }
    for child in tree["children"].as_array().into_iter().flatten() {
        nodes(child, kind, found);
    }
}

#[test]
fn the_accounts_sit_in_a_card_under_a_heading_row_that_centres_its_add_button() {
    wings(None);
    block_on(actions::reload());
    with(|s| s.project = Some(Some(web())));
    let tree = json!({ "children": wings_plugin::ui::export(views::sidebar()).0 });
    let mut cards = vec![];
    nodes(&tree, "Card", &mut cards);
    let accounts = cards.iter().find(|card| card["props"]["variant"] == "rows").expect("the accounts are the rows of one rows_card");
    assert_eq!(accounts["children"].as_array().unwrap().len(), 3, "one row per account, split by the card's hairlines");
    let mut rows = vec![];
    nodes(&tree, "Row", &mut rows);
    let head = rows.iter().find(|row| row.to_string().contains("Add account")).expect("the heading row");
    assert_eq!((head["props"]["align"].as_str(), head["props"]["justify"].as_str()), (Some("center"), Some("between")));
}

#[test]
fn signing_out_runs_claude_auth_logout_as_the_account_and_loads_the_accounts_again() {
    let calls = wings(None);
    with(|s| s.signing_out = Some("work".into()));
    block_on(actions::sign_out(Some("work".into()), "/p/web".into()));
    let ran = made(&calls, "exec");
    assert_eq!((ran.len(), ran[0]["program"].clone(), ran[0]["args"].clone(), ran[0]["cwd"].clone()), (1, json!("claude"), json!(["auth", "logout"]), json!("/p/web")), "{ran:?}");
    assert_eq!(ran[0]["account"]["pick"]["name"], "work");
    assert_eq!(made(&calls, "claudeAccounts").len(), 1, "the list is read again, so the account shows Sign in");
    with(|s| {
        assert!(s.signing_out.is_none(), "the card closes");
        assert!(s.action("signout:work").error.is_none());
    });
}

#[test]
fn a_sign_out_that_fails_says_why_and_keeps_the_card_open() {
    let calls = wings(None);
    with(|s| s.signing_out = Some(actions::DEFAULT.into()));
    testing::answer(|method, _| Ok(if method == "exec" { json!({ "code": 1, "stdout": "", "stderr": "Keychain locked\n" }) } else { Value::Null }));
    block_on(actions::sign_out(None, "/p/web".into()));
    with(|s| {
        assert_eq!(s.action(&actions::sign_out_key(None)).error.as_deref(), Some("Keychain locked"));
        assert_eq!(s.signing_out.as_deref(), Some(actions::DEFAULT));
    });
    assert!(made(&calls, "claudeAccounts").is_empty());
}

/// The sidebar's tree with the accounts from `wings` loaded, the project `web` on screen and `asking` the account whose
/// "Sign out?" card is open.
fn sidebar_tree(asking: Option<&str>) -> Value {
    wings(None);
    block_on(actions::reload());
    with(|s| {
        s.project = Some(Some(web()));
        s.signing_out = asking.map(str::to_owned);
    });
    json!({ "children": wings_plugin::ui::export(views::sidebar()).0 })
}

fn count(tree: &Value, kind: &str) -> usize {
    usize::from(tree["type"] == kind) + tree["children"].as_array().into_iter().flatten().map(|child| count(child, kind)).sum::<usize>()
}

#[test]
fn each_signed_in_account_has_a_sign_out_button_that_asks_first() {
    let tree = sidebar_tree(None);
    let mut found = vec![];
    buttons(&tree, "Sign out", &mut found);
    assert_eq!(found.len(), 2, "the default and work are signed in, client-a isn't: {found:?}");
    assert_eq!(count(&tree, "Confirm"), 0, "nothing asks until you press it");

    let tree = sidebar_tree(Some("work"));
    assert_eq!(count(&tree, "Confirm"), 1);
    let mut found = vec![];
    buttons(&tree, "Sign out", &mut found);
    assert_eq!(found.iter().filter(|b| b["props"]["variant"] == "destructive").count(), 1, "the card's own button signs out: {found:?}");
}

#[test]
fn an_account_you_signed_out_here_is_not_told_about() {
    use crate::signed_out::{newly_signed_out, signed_out_here};
    use std::collections::HashSet;
    let mut told = HashSet::new();
    signed_out_here(&mut told, &json!("work"));
    assert!(newly_signed_out(&mut told, &[account(None, None, true), account(Some("work"), None, false)]).is_empty());
    signed_out_here(&mut told, &Value::Null);
    assert!(newly_signed_out(&mut told, &[account(None, None, false)]).is_empty(), "the default account too");
}

#[test]
fn accounts_signed_in_with_one_email_are_told_apart_by_their_names() {
    let (default, work, other) = (account(None, Some("ada@example.com"), true), account(Some("work"), Some("ada@example.com"), true), account(Some("client-a"), Some("ada@acme.example"), true));
    let all = [default.clone(), work.clone(), other.clone()];
    assert_eq!(distinct_start_label(&default, &all), "ada@example.com (default)");
    assert_eq!(distinct_start_label(&work, &all), "ada@example.com (work)");
    assert_eq!(distinct_start_label(&other, &all), "ada@acme.example", "an email nobody else has stays alone");
}

/// The labels of the sidebar's "Start Claude as" buttons, with `api` on screen (it uses the default account) and the
/// work account signed in with the default's email.
#[test]
fn start_buttons_name_the_account_when_two_share_an_email() {
    testing::answer(|method, _| {
        Ok(match method {
            "claudeAccounts" => json!({
                "accounts": [
                    { "name": null, "dir": "/home/ada/.claude", "email": "ada@example.com", "signedIn": true },
                    { "name": "work", "dir": "/home/ada/.claude-work", "email": "ada@example.com", "signedIn": true },
                    { "name": "private", "dir": "/home/ada/.claude-private", "email": "ada@example.com", "signedIn": true },
                ],
                "projects": { "/p/api": "private" },
            }),
            "projects" => json!([{ "id": "/p/api", "name": "api", "path": "/p/api" }]),
            _ => Value::Null,
        })
    });
    block_on(actions::reload());
    with(|s| s.project = Some(Some(Project { id: "/p/api".into(), name: "api".into(), path: "/p/api".into() })));
    let tree = json!({ "children": wings_plugin::ui::export(views::sidebar()).0 }).to_string();
    for label in ["ada@example.com (default)", "ada@example.com (work)"] {
        assert!(tree.contains(&format!(r#""text":"{label}""#)), "{label} in {tree}");
    }
    assert!(tree.contains("Start Claude as ada@example.com (work)"), "the screen reader and the tooltip say it too");
}

#[test]
fn the_sign_in_warning_has_no_tooltip_that_keeps_it_from_wrapping() {
    wings(None);
    block_on(actions::reload());
    with(|s| s.project = Some(Some(web())));
    let tree = json!({ "children": wings_plugin::ui::export(views::sidebar()).0 });
    let mut texts = vec![];
    nodes(&tree, "Text", &mut texts);
    let warnings: Vec<&&Value> = texts.iter().filter(|t| t["props"]["tone"] == "warn").collect();
    assert!(!warnings.is_empty());
    for warning in warnings {
        assert!(warning["props"]["title"].is_null(), "a text that grows with a title doesn't narrow in Wings 0.2.189: {warning}");
    }
}

#[test]
fn only_named_accounts_have_remove_and_it_asks_first() {
    let tree = sidebar_tree(None);
    let mut found = vec![];
    buttons(&tree, "Remove", &mut found);
    assert_eq!(found.len(), 2, "work and client-a, never the default account: {found:?}");
    assert_eq!(count(&tree, "Confirm"), 0);

    with(|s| s.removing = Some("work".into()));
    let tree = json!({ "children": wings_plugin::ui::export(views::sidebar()).0 });
    with(|s| s.removing = None);
    assert_eq!(count(&tree, "Confirm"), 1);
    let text = tree.to_string();
    assert!(text.contains("Remove work?") && text.contains("web goes back to the default account") && text.contains("/home/ada/.claude-work, goes to the Trash"), "{text}");
    let mut found = vec![];
    buttons(&tree, "Remove", &mut found);
    // Both rows' red Remove buttons, and the card's.
    assert_eq!(found.iter().filter(|b| b["props"]["variant"] == "destructive").count(), 3, "{found:?}");
}

#[test]
fn removing_an_account_gives_its_projects_the_default_then_trashes_its_folder() {
    let calls = wings(None);
    block_on(actions::reload());
    calls.borrow_mut().clear();
    with(|s| s.removing = Some("work".into()));
    block_on(actions::remove_account("work".into(), "/home/ada/.claude-work".into()));
    let order: Vec<String> = calls.borrow().iter().map(|(m, _)| m.clone()).filter(|m| m != "projects").collect();
    assert_eq!(order, ["setClaudeAccount", "exec", "claudeAccounts"]);
    assert_eq!(made(&calls, "setClaudeAccount"), [json!({ "projectId": "/p/web", "name": null })]);
    let ran = made(&calls, "exec");
    assert_eq!((ran[0]["program"].clone(), ran[0]["args"].clone()), (json!("trash"), json!(["/home/ada/.claude-work"])), "{ran:?}");
    with(|s| {
        assert!(s.removing.is_none(), "the card closes");
        assert!(s.action("remove:work").error.is_none());
    });
}

#[test]
fn a_windows_account_folder_goes_first_so_a_missing_trash_changes_nothing() {
    wings(None);
    block_on(actions::reload());
    let calls: Rc<RefCell<Vec<String>>> = Rc::default();
    let seen = calls.clone();
    testing::answer(move |method, _| {
        seen.borrow_mut().push(method.to_owned());
        if method == "exec" { Err("trash is not installed or not on PATH".into()) } else { Ok(Value::Null) }
    });
    block_on(actions::remove_account("work".into(), r"C:\Users\ada\.claude-work".into()));
    assert_eq!(*calls.borrow(), ["exec"]);
    with(|s| assert!(s.action("remove:work").error.as_deref().is_some_and(|why| why.contains(r"Delete the folder yourself") || why.contains("Recycle Bin"))));
}

#[test]
fn removing_never_moves_a_folder_that_is_not_the_accounts_own() {
    let calls = wings(None);
    block_on(actions::reload());
    calls.borrow_mut().clear();
    for dir in ["/home/ada/.claude", "/home/ada/.claude-work/..", "", "~/.claude-work"] {
        block_on(actions::remove_account("work".into(), dir.into()));
    }
    assert!(calls.borrow().is_empty(), "{:?}", calls.borrow());
    with(|s| assert!(s.action("remove:work").error.is_some()));
}

#[test]
fn a_folder_that_will_not_go_to_the_trash_says_why() {
    wings(None);
    block_on(actions::reload());
    testing::answer(|method, _| Ok(if method == "exec" { json!({ "code": 1, "stdout": "", "stderr": "Operation not permitted\n" }) } else { Value::Null }));
    with(|s| s.removing = Some("client-a".into()));
    block_on(actions::remove_account("client-a".into(), "/home/ada/.claude-client-a".into()));
    with(|s| {
        assert_eq!(s.action("remove:client-a").error.as_deref(), Some("Operation not permitted"));
        assert_eq!(s.removing.as_deref(), Some("client-a"), "the card stays open with why");
    });
}

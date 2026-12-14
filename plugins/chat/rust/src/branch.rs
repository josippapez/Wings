//! Where the chat works, from the header's branch button: a card with the folder (shown in the file manager), the editor it
//! opens in, the branch, its pull request with Merge, and the uncommitted changes. The branch row, and the "…" menu's row,
//! open a list to find another branch and switch to it with `git switch`. Switching is off while Claude works on a turn,
//! and a switch git refuses (changes in the way) shows git's own words in the conversation: nothing is forced or stashed.

use std::cell::RefCell;

use serde_json::Value;
use wings_plugin::{
    format::truncate,
    git, host, task,
    ui::{Node, button, card, icon, loading, muted, row, stack, text},
};

use crate::{chat, session::Item};

/// Lucide's `git-branch`, in a 24-point box.
pub(crate) const BRANCH: [&str; 4] = ["M6 3v12", "M15 6a3 3 0 1 0 6 0a3 3 0 1 0-6 0", "M3 18a3 3 0 1 0 6 0a3 3 0 1 0-6 0", "M18 9a9 9 0 0 1-9 9"];
const CLOSE: &str = "M3.5 3.5l7 7M10.5 3.5l-7 7";

/// The branches the list shows at once: a repo can have hundreds, and typing narrows them.
const SHOWN: usize = 12;

/// A branch to switch to: a local one, or one that is only on a remote, which `git switch` makes a local one that follows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Branch {
    pub name: String,
    pub remote_only: bool,
}

#[derive(Default)]
struct Switcher {
    open: bool,
    /// The list of branches, rather than the card of where the chat works.
    listing: bool,
    /// The search since the field took the keyboard, as the field keeps it.
    query: Option<Option<String>>,
    /// The branches read when the list opened, none until git answers.
    branches: Option<Vec<Branch>>,
}

thread_local! {
    static SWITCHER: RefCell<Switcher> = RefCell::new(Switcher::default());
}

fn with<T>(change: impl FnOnce(&mut Switcher) -> T) -> T {
    SWITCHER.with(|switcher| change(&mut switcher.borrow_mut()))
}

/// The branches in `git for-each-ref --format=%(refname) refs/heads refs/remotes`, but `current`: local ones first, then
/// those only on a remote (`origin/x` as `x`, which is what `git switch x` takes), each once, in git's order.
pub fn parse_branches(refs: &str, current: &str) -> Vec<Branch> {
    let mut local: Vec<String> = Vec::new();
    let mut remote: Vec<String> = Vec::new();
    for line in refs.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix("refs/heads/") {
            local.push(name.to_owned());
        } else if let Some((_, name)) = line.strip_prefix("refs/remotes/").and_then(|rest| rest.split_once('/')) {
            // `origin/HEAD` is a pointer, not a branch.
            if name != "HEAD" && !remote.iter().any(|seen| seen == name) {
                remote.push(name.to_owned());
            }
        }
    }
    let local_names = local.clone();
    local
        .into_iter()
        .map(|name| Branch { name, remote_only: false })
        .chain(remote.into_iter().filter(|name| !local_names.contains(name)).map(|name| Branch { name, remote_only: true }))
        .filter(|branch| branch.name != current)
        .collect()
}

/// The branches whose name holds `query` (case does not matter), at most `limit`, and how many matched in all.
pub fn matching<'a>(branches: &'a [Branch], query: &str, limit: usize) -> (Vec<&'a Branch>, usize) {
    let wanted = query.trim().to_lowercase();
    let found: Vec<&Branch> = branches.iter().filter(|branch| branch.name.to_lowercase().contains(&wanted)).collect();
    let total = found.len();
    (found.into_iter().take(limit).collect(), total)
}

/// What `git switch` answered: done, or what it said, which for changes that would be overwritten names the files.
pub fn outcome(answer: Result<Value, String>) -> Result<(), String> {
    let answer = answer?;
    if answer["code"] == 0 {
        return Ok(());
    }
    let said = |field: &str| answer[field].as_str().map(str::trim).filter(|said| !said.is_empty()).map(str::to_owned);
    Err(said("stderr").or_else(|| said("stdout")).unwrap_or_else(|| "git switch failed".to_owned()))
}

async fn list(cwd: &str, current: &str) -> Vec<Branch> {
    git::ok(cwd, &["for-each-ref", "--format=%(refname)", "refs/heads", "refs/remotes"]).await.map_or_else(Vec::new, |refs| parse_branches(&refs, current))
}

async fn switch(cwd: &str, name: &str) -> Result<(), String> {
    outcome(host::exec_in(cwd, "git", &["switch", name]).await)
}

/// The header's button opens the card of where the chat works, and closes it again.
pub fn toggle() {
    // One floating card at a time: opening this one closes the usage popover.
    crate::ring::close();
    with(|s| *s = Switcher { open: !s.open, ..Switcher::default() });
}

/// Opens the list of branches, from the card's branch row or the "…" menu. Reading the branches starts each time it opens,
/// so a branch made meanwhile is there.
pub fn list_branches() {
    let (cwd, run, current, working) = chat::with(|c| (c.cwd.clone(), c.run, c.branch.clone().unwrap_or_default(), c.session.working));
    if working {
        return;
    }
    crate::ring::close();
    with(|s| *s = Switcher { open: true, listing: true, ..Switcher::default() });
    task::spawn(async move {
        let branches = list(&cwd, &current).await;
        if chat::with(|c| c.run) == run {
            with(|s| {
                if s.open {
                    s.branches = Some(branches);
                }
            });
        }
    });
}

pub fn close() {
    with(|s| *s = Switcher::default());
}

fn searched(text: Option<String>) {
    with(|s| s.query = Some(text));
}

/// Switches to `name`, then has the chat read its branch again for the header. A refusal is a line in the conversation.
pub fn pick(name: &str) {
    let (cwd, run, working) = chat::with(|c| (c.cwd.clone(), c.run, c.session.working));
    if working {
        return;
    }
    close();
    let name = name.to_owned();
    task::spawn(async move {
        match switch(&cwd, &name).await {
            Ok(()) => chat::load_git(run, cwd),
            Err(error) => chat::with(|c| {
                if c.run == run {
                    c.session.say(Item::Error(format!("Couldn't switch to {name}: {error}")));
                }
            }),
        }
    });
}

/// The "…" menu's row for switching branch, which the message box no longer has a button for (the header shows the branch).
/// Only where the folder is on a branch and Claude is not in a turn.
pub fn menu_item(c: &chat::Chat) -> Option<Node> {
    let name = c.branch.as_deref()?;
    (!c.session.working).then(|| crate::view::menu_item("Switch branch", list_branches).prop("title", format!("Branch {name}. Switch branch").as_str()))
}

/// The header's branch button: the branch the chat is on, which opens the card of where the chat works. Only where the
/// folder is on a branch. A header that keeps to icons shows the icon alone, and the title says the branch.
pub fn header_button(c: &chat::Chat, tight: bool) -> Option<Node> {
    let name = c.branch.as_deref()?;
    let open = with(|s| s.open);
    let title = format!("Branch {name}: the folder, the editor, the pull request and the changes");
    let glyph = icon(24, 2.0, &BRANCH).prop("size", 14);
    let variant = if open { "secondary" } else { "ghost" };
    let node = if tight {
        button("", variant, false, toggle).prop("size", "icon-sm").child(glyph)
    } else {
        button("", variant, false, toggle).prop("size", "sm").child(glyph).child(text(truncate(name, 28)).prop("truncate", true))
    };
    Some(node.prop("label", "Where this chat works").prop("title", title.as_str()).key("branch"))
}

/// A row of the card: its icon, what it says, and muted words at its end, which a click acts on.
fn place_row(glyph: &[&str], said: Node, end: Option<Node>, on_click: impl Fn() + 'static) -> Node {
    let parts = [Some(icon(24, 2.0, glyph).prop("size", 14).prop("tone", "muted")), Some(said.prop("grow", true)), end];
    wings_plugin::ui::list_button(parts.into_iter().flatten(), on_click)
}

fn row_words(said: &str) -> Node {
    text(said).prop("size", "small").prop("truncate", true)
}

fn end_words(said: impl Into<String>) -> Node {
    muted(said).prop("size", "small").prop("truncate", true)
}

/// The branch's pull request, with Merge while GitHub would merge it, or a row that has Claude make one.
fn pull_row(c: &chat::Chat) -> Option<Node> {
    let branch = c.branch.as_deref()?;
    let found = crate::pull::with(|p| match (&p.load, p.branch.as_deref() == Some(branch)) {
        (crate::pull::Load::Found(pr), true) => Some(pr.clone()),
        _ => None,
    });
    let Some(pr) = found else {
        return crate::pull::can_create(c).then(|| {
            place_row(&crate::pull_view::PR_ICON, row_words("Create a pull request"), None, crate::pull::create)
                .prop("disabled", c.input.is_none())
                .prop("title", "Ask Claude to push the branch and open a pull request for it")
                .key("place-create-pr")
        });
    };
    let open = pr.url.clone();
    let checks = (pr.state == crate::pull::State::Open).then(|| end_words(crate::pull::checks_text(pr.checks)));
    let said = format!("{} {}", pr.reference, pr.title);
    let head = place_row(&crate::pull_view::PR_ICON, row_words(&said), checks, move || crate::refs_view::open_pull_request(&open)).prop("title", pr.title.as_str());
    let merge = (pr.state == crate::pull::State::Open && pr.github && pr.mergeable)
        .then(|| button("Merge", "outline", false, crate::pull::ask_merge).prop("size", "sm").prop("title", "Merge it on GitHub, after you confirm"));
    Some(row().prop("gap", "s").prop("align", "center").child(stack().prop("grow", true).child(head)).maybe(merge).key("place-pr"))
}

/// The card of where the chat works, under the header while it is open.
fn place_card(c: &chat::Chat, branch: &str) -> Node {
    // The folder's name over its path, which a long path cuts short rather than the name.
    let place = stack().prop("gap", "xs").child(row_words(&c.folder)).child(end_words(c.cwd.as_str()));
    let folder = c.cwd.clone();
    let shown = place_row(&wings_plugin::ui::icons::FOLDER_OPEN, place, Some(end_words("Show")), move || drop(host::reveal_file(&folder)))
        .prop("title", "Show the folder in the file manager")
        .key("place-folder");
    let editor = crate::open_in::chosen().map(|editor| {
        let folder = c.cwd.clone();
        place_row(&crate::open_in::CODE, row_words(&format!("Open in {}", editor.name)), None, move || drop(host::open_in_editor(&folder, Some(&editor.id)))).key("place-editor")
    });
    let working = c.session.working;
    let switch = place_row(&BRANCH, row_words(branch), Some(end_words("Switch")), list_branches)
        .prop("disabled", working)
        .prop("title", if working { "Claude is working on a turn: switch branch when it is done" } else { "Switch branch" })
        .key("place-branch");
    let changes = chat::changes(c).map(|total| {
        let counts = row().prop("gap", "xs").child(crate::edits_view::counts(total.added, total.removed));
        place_row(&crate::pane::DIFF, row_words(&wings_plugin::format::plural(total.files, "changed file")), Some(counts), chat::review_changes)
            .prop("title", "Open the uncommitted changes in the diff viewer")
            .key("place-changes")
    });
    let rows: Vec<Node> = [Some(shown), editor, Some(switch), pull_row(c), changes].into_iter().flatten().collect();
    card().prop("variant", "raised").key("place").child(stack().prop("gap", "xs").children(rows))
}

/// The card or the list floating under the header while it is open (`ring::floating` draws it). The list is a search
/// field and the branches that match, which a click switches to.
pub fn panel(c: &chat::Chat) -> Option<Node> {
    let branch = c.branch.as_deref()?;
    let (open, listing, query, branches) = with(|s| (s.open, s.listing, s.query.clone().flatten(), s.branches.clone()));
    if !open {
        return None;
    }
    if !listing {
        return Some(place_card(c, branch));
    }
    if c.session.working {
        return None;
    }
    let body = match branches {
        None => loading(),
        Some(branches) if branches.is_empty() => muted("There is no other branch in this folder.").prop("size", "small"),
        Some(branches) => {
            let (shown, total) = matching(&branches, query.as_deref().unwrap_or_default(), SHOWN);
            // The matches are rows of the card itself: a combobox draws its list as a second box over the page, which hung off the
            // card's foot.
            let first = shown.first().map(|branch| branch.name.clone());
            let field = wings_plugin::ui::text_input("Branch", query.as_deref().unwrap_or_default(), |text| searched(Some(text)))
                .prop("placeholder", "Find a branch")
                .prop("maxLength", 2000)
                .prop("autoFocus", true)
                .prop("submitOnEnter", true)
                .on("onKeyDown", move |event| {
                    if let (Some(name), Some("Enter")) = (&first, event["key"].as_str()) {
                        pick(name);
                    }
                });
            let rows: Vec<Node> = shown
                .iter()
                .map(|branch| {
                    let name = branch.name.clone();
                    let line = row()
                        .prop("gap", "s")
                        .prop("align", "center")
                        .child(text(name.as_str()).prop("size", "small").prop("truncate", true).prop("grow", true))
                        .maybe(branch.remote_only.then(|| muted("remote").prop("size", "small")));
                    wings_plugin::ui::list_button([line], move || pick(&name)).key(branch.name.clone())
                })
                .collect();
            let picker = stack().prop("gap", "s").child(field).child(if rows.is_empty() { muted("No branch matches").prop("size", "small") } else { stack().prop("gap", "xs").children(rows) });
            stack().prop("gap", "s").child(picker).maybe((total > SHOWN).then(|| muted(format!("{} more: type to narrow the list", total - SHOWN)).prop("size", "small")))
        }
    };
    let head = row()
        .prop("gap", "xs")
        .prop("align", "center")
        .child(text("Switch branch").prop("weight", "strong"))
        .child(stack().prop("grow", true))
        .child(
            button("", "ghost", false, close)
                .prop("size", "icon-sm")
                .prop("label", "Close")
                .prop("title", "Close")
                .child(icon(14, 2.0, &[CLOSE]).prop("size", 12)),
        );
    Some(card().prop("variant", "raised").key("branches").child(stack().prop("gap", "s").child(head).child(body)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{cell::RefCell, rc::Rc};

    const REFS: &str = "refs/heads/feature/pay\nrefs/heads/main\nrefs/heads/Release-2\nrefs/remotes/origin/HEAD\nrefs/remotes/origin/main\nrefs/remotes/origin/feature/search\nrefs/remotes/upstream/feature/search\n";

    fn names(branches: &[Branch]) -> Vec<&str> {
        branches.iter().map(|branch| branch.name.as_str()).collect()
    }

    #[test]
    fn local_branches_come_first_then_the_ones_only_on_a_remote_each_once_without_the_current_one() {
        let all = parse_branches(REFS, "main");
        assert_eq!(names(&all), ["feature/pay", "Release-2", "feature/search"]);
        assert!(!all[0].remote_only && !all[1].remote_only && all[2].remote_only);
        // `origin/HEAD` is no branch, and a branch on a remote and here is the local one.
        assert!(!names(&parse_branches(REFS, "")).contains(&"HEAD"));
        assert!(parse_branches(REFS, "").iter().any(|branch| branch.name == "main" && !branch.remote_only));
    }

    #[test]
    fn typing_narrows_the_list_whatever_the_case_and_caps_what_shows() {
        let all = parse_branches(REFS, "main");
        assert_eq!(names(&matching(&all, "", 12).0.into_iter().cloned().collect::<Vec<_>>()), ["feature/pay", "Release-2", "feature/search"]);
        let (found, total) = matching(&all, " FEATURE", 12);
        assert_eq!((found.iter().map(|branch| branch.name.as_str()).collect::<Vec<_>>(), total), (vec!["feature/pay", "feature/search"], 2));
        assert_eq!(matching(&all, "release", 12).1, 1);
        assert_eq!(matching(&all, "nothing like it", 12), (vec![], 0));
        let (shown, total) = matching(&all, "", 2);
        assert_eq!((shown.len(), total), (2, 3));
    }

    #[test]
    fn git_switch_is_done_on_code_0_and_otherwise_says_what_git_said() {
        assert_eq!(outcome(Ok(json!({ "code": 0, "stdout": "", "stderr": "Switched to branch 'x'\n" }))), Ok(()));
        let blocked = "error: Your local changes to the following files would be overwritten by checkout:\n\tsrc/a.rs\nPlease commit your changes or stash them before you switch branches.\nAborting\n";
        assert_eq!(outcome(Ok(json!({ "code": 1, "stdout": "", "stderr": blocked }))), Err(blocked.trim().to_owned()));
        assert_eq!(outcome(Ok(json!({ "code": 128, "stdout": "fatal on stdout\n", "stderr": "  " }))), Err("fatal on stdout".to_owned()));
        assert_eq!(outcome(Ok(json!({ "code": 1 }))), Err("git switch failed".to_owned()));
        assert_eq!(outcome(Err("git is not installed or not on PATH".into())), Err("git is not installed or not on PATH".to_owned()));
    }

    /// Wings, as the switcher asks it: every `exec`'s arguments kept, git's answers by subcommand.
    fn git(switched: Value) -> Rc<RefCell<Vec<Vec<String>>>> {
        let calls = Rc::new(RefCell::new(Vec::new()));
        let kept = calls.clone();
        host::testing::answer(move |method, params| {
            if method != "exec" {
                return Ok(Value::Null);
            }
            let args: Vec<String> = params["args"].as_array().unwrap().iter().map(|arg| arg.as_str().unwrap().to_owned()).collect();
            kept.borrow_mut().push(args.clone());
            Ok(match args[0].as_str() {
                "for-each-ref" => json!({ "code": 0, "stdout": REFS, "stderr": "" }),
                "switch" => switched.clone(),
                "rev-parse" => json!({ "code": 0, "stdout": "feature/pay\n", "stderr": "" }),
                _ => json!({ "code": 1, "stdout": "", "stderr": "" }),
            })
        });
        calls
    }

    fn ready(working: bool) {
        close();
        chat::with(|c| {
            c.cwd = "/work/shop".into();
            c.branch = Some("main".into());
            c.session.working = working;
        });
    }

    fn page(c: &chat::Chat) -> String {
        wings_plugin::ui::tree_json(panel(c).unwrap_or_else(|| stack())).to_string()
    }

    #[test]
    fn the_list_reads_the_branches_when_it_opens_and_a_pick_switches_and_refreshes_the_header() {
        let calls = git(json!({ "code": 0, "stdout": "", "stderr": "Switched to branch 'feature/pay'\n" }));
        ready(false);
        list_branches();
        task::block_on(async {});
        let shown = chat::with(|c| page(c));
        assert!(shown.contains("feature/pay") && shown.contains("feature/search") && shown.contains("remote") && !shown.contains("\"main\""), "{shown}");
        assert_eq!(calls.borrow()[0], ["for-each-ref", "--format=%(refname)", "refs/heads", "refs/remotes"]);
        // A pick closes the list, runs `git switch` and reads the branch again: the header's.
        pick("feature/pay");
        task::block_on(async {});
        assert!(calls.borrow().iter().any(|args| args == &["switch", "feature/pay"]));
        assert!(calls.borrow().iter().any(|args| args[0] == "rev-parse"), "the header's branch is read again");
        assert_eq!(chat::with(|c| c.branch.clone()), Some("feature/pay".to_owned()));
        assert!(chat::with(|c| panel(c)).is_none());
        assert!(!chat::with(|c| c.session.items.iter().any(|item| matches!(item, Item::Error(_)))));
    }

    /// The matches are rows inside the card, under the search field: a combobox drew them as a second box that hung off the
    /// card's foot and overlapped its border.
    #[test]
    fn the_matches_are_inside_the_card_with_its_search_field_and_not_a_second_box() {
        git(json!({ "code": 0, "stdout": "", "stderr": "" }));
        ready(false);
        list_branches();
        task::block_on(async {});
        let tree = chat::with(|c| wings_plugin::ui::tree_json(panel(c).unwrap()));
        fn walk<'a>(node: &'a Value, out: &mut Vec<&'a Value>) {
            out.push(node);
            for child in node["children"].as_array().into_iter().flatten() {
                walk(child, out);
            }
        }
        let mut all = Vec::new();
        walk(&tree, &mut all);
        assert!(all.iter().all(|node| node["type"] != "Combobox"), "no separate list box: {tree}");
        let text = |node: &Value| node.to_string();
        assert!(text(&tree).contains("feature/pay") && text(&tree).contains("feature/search"), "the matches are in the card: {tree}");
        assert!(all.iter().any(|node| node["type"] == "TextInput" || node["props"]["placeholder"] == "Find a branch"), "{tree}");
    }

    #[test]
    fn a_switch_git_refuses_shows_git_s_error_in_the_conversation_and_the_branch_stays() {
        let blocked = "error: Your local changes to the following files would be overwritten by checkout:\n\tsrc/a.rs\nAborting";
        let calls = git(json!({ "code": 1, "stdout": "", "stderr": blocked }));
        ready(false);
        chat::with(|c| c.session.items.clear());
        pick("feature/pay");
        task::block_on(async {});
        let said = chat::with(|c| c.session.items.iter().filter_map(|item| if let Item::Error(said) = item { Some(said.clone()) } else { None }).collect::<Vec<_>>());
        assert_eq!(said.len(), 1);
        assert!(said[0].starts_with("Couldn't switch to feature/pay: error: Your local changes") && said[0].contains("src/a.rs"), "{said:?}");
        // No force, no stash, and no re-read of the branch: nothing changed.
        assert_eq!(calls.borrow().iter().filter(|args| args[0] == "switch").count(), 1);
        assert!(calls.borrow().iter().all(|args| args[0] != "rev-parse" && args[0] != "stash" && !args.iter().any(|arg| arg == "--force" || arg == "-f")));
        assert_eq!(chat::with(|c| c.branch.clone()), Some("main".to_owned()));
    }

    /// The node of `tree` whose tooltip is `title`.
    fn titled<'a>(tree: &'a Value, title: &str) -> Option<&'a Value> {
        if tree["props"]["title"] == title {
            return Some(tree);
        }
        tree["children"].as_array().into_iter().flatten().find_map(|child| titled(child, title))
    }

    /// The header's button opens a card of where the chat works: the folder, the editor, the branch, its pull request with
    /// Merge and the changes. The branch row opens the list, and waits while Claude works; the rest doesn't.
    #[test]
    fn the_branch_button_opens_a_card_of_the_folder_the_editor_the_branch_its_pull_request_and_the_changes() {
        let calls = git(json!({ "code": 0, "stdout": "", "stderr": "" }));
        ready(false);
        crate::open_in::set_editors(&[("vscode", "VS Code")]);
        let pr = crate::pull::Pr {
            number: 412,
            reference: "#412".into(),
            title: "Round the discount in cents".into(),
            url: "https://github.com/acme/shop/pull/412".into(),
            state: crate::pull::State::Open,
            draft: false,
            review: String::new(),
            checks: (3, 0, 0, 0),
            pending: Vec::new(),
            mergeable: true,
            github: true,
            auto: false,
        };
        crate::pull::with(|p| (p.branch, p.load) = (Some("main".into()), crate::pull::Load::Found(pr)));
        let result = json!({ "filePath": "/work/shop/src/cart.ts", "oldString": "a", "newString": "b\nc", "originalFile": "a\n",
            "structuredPatch": [{ "oldStart": 1, "oldLines": 1, "newStart": 1, "newLines": 2, "lines": ["-a", "+b", "+c"] }], "userModified": false, "replaceAll": false });
        let edit = json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "tool_use_id": "e1", "content": "updated" }] }, "tool_use_result": result });
        chat::with(|c| {
            c.folder = "shop".into();
            c.session.edits.heard(&edit, 1);
        });
        toggle();
        let card = chat::with(|c| page(c));
        for said in ["\"shop\"", "/work/shop", "Open in VS Code", "\"main\"", "Switch", "#412 Round the discount in cents", "Merge", "1 changed file", "+2"] {
            assert!(card.contains(said), "{said}: {card}");
        }
        assert!(!card.contains("Find a branch") && calls.borrow().is_empty(), "the list waits for the branch row: {card}");
        // While Claude works the card still opens, with its branch row off.
        chat::with(|c| c.session.working = true);
        let working = chat::with(|c| wings_plugin::ui::tree_json(panel(c).expect("the card")));
        let branch = titled(&working, "Claude is working on a turn: switch branch when it is done").expect("the branch row");
        assert_eq!(branch["props"]["disabled"], true, "{working}");
        assert!(working.to_string().contains("#412") && working.to_string().contains("1 changed file"), "{working}");
        // The branch row opens the list in its place.
        chat::with(|c| c.session.working = false);
        list_branches();
        task::block_on(async {});
        assert!(chat::with(|c| page(c)).contains("Find a branch"));
        crate::pull::with(|p| p.load = crate::pull::Load::Idle);
        crate::open_in::set_editors(&[]);
        chat::with(|c| c.session.edits = Default::default());
    }

    #[test]
    fn while_claude_works_there_is_no_switch_row_and_a_pick_does_nothing() {
        let calls = git(json!({ "code": 0, "stdout": "", "stderr": "" }));
        ready(true);
        assert!(chat::with(|c| menu_item(c)).is_none(), "no row while a turn runs");
        list_branches();
        pick("feature/pay");
        task::block_on(async {});
        assert!(calls.borrow().is_empty());
        assert!(chat::with(|c| panel(c)).is_none());
        // Idle, the row is there, names the branch in its tooltip and opens the list.
        ready(false);
        let row = wings_plugin::ui::tree_json(chat::with(|c| menu_item(c)).unwrap()).to_string();
        assert!(row.contains("Switch branch") && row.contains("Branch main. Switch branch"), "{row}");
        // Not on a branch (no repo, or a detached head): no row.
        chat::with(|c| c.branch = None);
        assert!(chat::with(|c| menu_item(c)).is_none());
    }
}

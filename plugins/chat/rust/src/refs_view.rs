//! The side panel's list of the pull requests and issues the conversation names (`refs.rs`), newest first, each with a
//! card of what it is while the pointer is on it. An issue is read from the Issues plugin, and listed only once it knows
//! the key; a pull request, merge request, issue or work item from `gh`, `glab` or `az`, and listed either way, with the card
//! of `link_card.rs`. Its row opens it in the Wings plugin that handles it (the PR tracker's tab for a pull request) or in
//! the browser where none does, and an issue's key opens it in Issues, as any issue key in the chat does. The same card
//! shows under a link to one in a message (`link_card`).

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
};

use serde_json::{Value, json};
use wings_plugin::{
    host, task,
    ui::{Node, badge, hover_card, list_button, muted, row, stack, text},
};

use crate::{
    chat::{self, Chat},
    link_card,
    refs::{self, Detail, Issue, Ref},
};

/// How many are looked up at once.
const AT_ONCE: usize = 4;

/// Reads what the conversation named since it was last read, and looks up what is new.
pub fn scan(c: &mut Chat) {
    let new = c.refs.scan(&c.session);
    if new.is_empty() {
        return;
    }
    for found in &new {
        c.refs.details.entry(found.key().to_owned()).or_insert(Detail::Loading);
    }
    let new: Vec<Ref> = new.into_iter().filter(|found| c.refs.details.get(found.key()) == Some(&Detail::Loading)).collect();
    task::spawn(async move {
        task::map_limit(new, AT_ONCE, |found| async move {
            let detail = look_up(&found).await;
            chat::with(|c| c.refs.details.insert(found.key().to_owned(), detail));
        })
        .await;
    });
}

/// How often the issues listed are read again while you look at the chat: an issue changes in Issues, or from another
/// session, and the Issues plugin tells only its own frames.
pub const ISSUES_EVERY_MS: u32 = 15_000;

/// Reads the issues listed again, keeping what each showed until its answer comes.
pub fn refresh_issues() {
    let keys: Vec<String> = chat::with(|c| c.refs.details.iter().filter(|(_, detail)| matches!(detail, Detail::Issue(_))).map(|(key, _)| key.clone()).collect());
    if keys.is_empty() {
        return;
    }
    task::spawn(async move {
        task::map_limit(keys, AT_ONCE, |key| async move {
            let detail = look_up(&Ref::Issue(key.clone())).await;
            // A lookup that fails now leaves the row as it was.
            if matches!(detail, Detail::Issue(_)) {
                chat::with(|c| c.refs.details.insert(key, detail));
            }
        })
        .await;
    });
}

async fn look_up(found: &Ref) -> Detail {
    let read = |out: Result<Value, String>, detail: fn(&Value) -> Option<Detail>| match printed(out) {
        Ok(json) => detail(&json).unwrap_or(Detail::Missing),
        Err(why) => why,
    };
    match found {
        Ref::Issue(key) => {
            let answer = host::call_tool("tasks__get", &json!({ "key": key })).await;
            answer.ok().filter(|answer| answer["isError"] != true).and_then(|answer| refs::issue_of(answer["text"].as_str()?)).map_or(Detail::Missing, Detail::Issue)
        }
        Ref::GitHub { url, .. } => read(host::exec("gh", &["pr", "view", url, "--json", refs::GH_FIELDS]).await, |pr| refs::github_pr(pr).map(Detail::Pr)),
        Ref::GitHubIssue { url, .. } => read(host::exec("gh", &["issue", "view", url, "--json", refs::GH_ISSUE_FIELDS]).await, |issue| refs::github_issue(issue).map(Detail::Thread)),
        Ref::Azure { org, number, .. } => {
            let (number, organization) = (number.to_string(), format!("https://dev.azure.com/{org}"));
            read(host::exec("az", &["repos", "pr", "show", "--id", &number, "--organization", &organization, "--output", "json"]).await, |pr| refs::azure_pr(pr).map(Detail::Pr))
        }
        Ref::WorkItem { organization, number, .. } => {
            let number = number.to_string();
            read(host::exec("az", &["boards", "work-item", "show", "--id", &number, "--organization", organization, "--output", "json"]).await, |item| refs::work_item(item).map(Detail::WorkItem))
        }
        // A host glab isn't set up for runs nothing: the card says it couldn't be read, and the link still opens.
        Ref::GitLab { host: server, .. } | Ref::GitLabIssue { host: server, .. } if !glab_may_ask(server).await => Detail::Missing,
        Ref::GitLab { host: server, path, number, .. } => {
            let mr = format!("projects/{}/merge_requests/{number}", encoded(path));
            let shown = match printed(glab(server, &mr).await) {
                Ok(shown) => shown,
                Err(why) => return why,
            };
            // The approvals and the head pipeline's jobs decorate the card: when either can't be read the card goes without.
            let pipeline = (shown["head_pipeline"]["project_id"].as_u64().zip(shown["head_pipeline"]["id"].as_u64()))
                .map(|(project, id)| format!("projects/{project}/pipelines/{id}/jobs?per_page=100"));
            let approvals = async { printed(glab(server, &format!("{mr}/approvals")).await).unwrap_or(Value::Null) };
            let jobs = async {
                match &pipeline {
                    Some(endpoint) => printed(glab(server, endpoint).await).unwrap_or(Value::Null),
                    None => Value::Null,
                }
            };
            let (approvals, jobs) = task::join(approvals, jobs).await;
            refs::gitlab_mr(&shown, &approvals, &jobs).map_or(Detail::Missing, Detail::Pr)
        }
        Ref::GitLabIssue { host: server, path, number, .. } => {
            let endpoint = format!("projects/{}/issues/{number}", encoded(path));
            read(glab(server, &endpoint).await, |issue| refs::gitlab_issue(issue).map(Detail::Thread))
        }
    }
}

/// The GitLab hosts `glab` is set up for, read once: the hosts of `glab auth status --all`. An address names any host, and
/// `glab api --hostname` sends the sign-in it holds to whichever it is given, so only gitlab.com and these are looked up.
async fn glab_hosts() -> Vec<String> {
    if let Some(hosts) = GLAB_HOSTS.with(|hosts| hosts.borrow().clone()) {
        return hosts;
    }
    let shown = host::exec("glab", &["auth", "status", "--all", "--output", "json"]).await;
    let Ok(listed) = printed(shown) else { return Vec::new() };
    let hosts: Vec<String> = listed["hosts"].as_array().map_or_else(Vec::new, |hosts| hosts.iter().filter_map(|one| one["host"].as_str()).map(str::to_lowercase).collect());
    GLAB_HOSTS.with(|kept| *kept.borrow_mut() = Some(hosts.clone()));
    hosts
}

/// Whether `server` is a host `glab api` may be asked about.
async fn glab_may_ask(server: &str) -> bool {
    let server = server.to_lowercase();
    server == "gitlab.com" || glab_hosts().await.contains(&server)
}

/// `glab api` for `endpoint` on `server`, which prints JSON.
async fn glab(server: &str, endpoint: &str) -> Result<Value, String> {
    host::exec("glab", &["api", "--hostname", server, endpoint]).await
}

/// `text` as one path segment of an API address: everything but letters, digits and `-_.~` escaped, a `/` included.
fn encoded(text: &str) -> String {
    text.bytes().map(|byte| if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) { (byte as char).to_string() } else { format!("%{byte:02X}") }).collect()
}

/// The JSON a command printed, or why it didn't: a program that isn't signed in, or any other failure.
fn printed(out: Result<Value, String>) -> Result<Value, Detail> {
    let out = out.map_err(|_| Detail::Missing)?;
    if out["code"] != 0 {
        return Err(if signed_out(out["stderr"].as_str().unwrap_or_default()) { Detail::SignedOut } else { Detail::Missing });
    }
    let json = out["stdout"].as_str().and_then(|stdout| serde_json::from_str(stdout).ok());
    json.ok_or(Detail::Missing)
}

/// Whether what a program said on stderr is that it isn't signed in: `gh auth login`, `glab auth login` and `az login` are
/// what each asks for, and a 401 is a forge refusing the sign-in it has.
fn signed_out(stderr: &str) -> bool {
    let said = stderr.to_lowercase();
    ["gh auth login", "glab auth login", "az login", "not logged in"].iter().any(|ask| said.contains(ask)) || said.split(|c: char| !c.is_alphanumeric()).any(|word| word == "401")
}

/// The panel's section, with nothing named yet none.
pub fn section(c: &Chat) -> Option<Node> {
    let shown = c.refs.shown();
    if shown.is_empty() {
        return None;
    }
    let title = format!("Mentioned · {}", shown.len());
    // Newest first, as many as `LISTED_NODES` holds: each row is a hover card, and a chat that named a hundred issues sent
    // a page over the 5,000 nodes Wings draws.
    let mut rows = Vec::new();
    let mut spent = 0;
    for (found, detail) in &shown {
        let row = row_of(found, *detail);
        spent += row.count();
        if spent > LISTED_NODES && !rows.is_empty() {
            break;
        }
        rows.push(row);
    }
    let hidden = shown.len() - rows.len();
    let earlier = (hidden > 0).then(|| muted(format!("{hidden} earlier, not listed")).prop("size", "small").key("earlier"));
    Some(crate::view::fold_list(c, "refs", title, rows.into_iter().chain(earlier)))
}

/// The most nodes the Mentioned list sends.
const LISTED_NODES: usize = 1_000;

fn small(said: impl Into<String>) -> Node {
    text(said).prop("size", "small")
}

/// One row, in a `HoverCard` with what is known of it.
fn row_of(found: &Ref, detail: Option<&Detail>) -> Node {
    let now = host::now();
    let (title, state, card) = match detail {
        Some(Detail::Issue(issue)) => (issue.title.clone(), Some(status(&issue.status)), Some(issue_card(found, issue))),
        Some(read @ (Detail::Pr(_) | Detail::Thread(_) | Detail::WorkItem(_))) => {
            (link_card::title_of(read).unwrap_or_default().to_owned(), link_card::badge_of(read), link_card::card(found, read, now))
        }
        Some(failed @ (Detail::Missing | Detail::SignedOut)) => (found.noun().to_owned(), None, link_card::card(found, failed, now)),
        Some(Detail::Loading) | None => ("…".to_owned(), None, link_card::card(found, &Detail::Loading, now)),
    };
    // The title over what it is a title of: beside a long repo's name it had room for a word or two.
    // `grow`: a list button lays out its content as it is wide, so a row that doesn't grow ends right after its pill.
    let line = |label: Node| {
        row()
            .prop("grow", true)
            .prop("gap", "s")
            .prop("align", "center")
            .child(stack().prop("gap", "none").prop("grow", true).child(small(title.as_str()).prop("truncate", true).prop("title", title.as_str())).child(label))
            .maybe(state.as_ref().map(|(said, tone)| badge(said.as_str(), *tone)))
    };
    let trigger = match found {
        // The key is a link Wings opens in Issues.
        Ref::Issue(key) => crate::view::inset(line(small(key.as_str()).prop("tone", "muted").prop("links", true))),
        _ => {
            let url = found.url().unwrap_or_default().to_owned();
            let (mut name, number) = found.parts();
            // A work item is named by its type once it is read: `Bug 1234`.
            if let Some(Detail::WorkItem(item)) = detail {
                name = item.kind.clone();
            }
            let label = format!("{name}{number}");
            // Only the repo is cut short in a narrow row: the number at the end stays, to tell two pull requests apart.
            let both = row()
                .prop("gap", "none")
                .prop("align", "center")
                .child(muted(name).prop("size", "small").prop("truncate", true).prop("title", label))
                .child(muted(number).prop("size", "small"));
            list_button([line(both)], move || chat::open_in_plugin_or_browser(&url))
        }
    };
    match card {
        Some(card) => hover_card(trigger, card, 300),
        None => Node::new("HoverCard").prop("width", 300).child(trigger),
    }
    .key(found.key())
}

fn issue_card(found: &Ref, issue: &Issue) -> Node {
    let (said, tone) = status(&issue.status);
    let kind = match &issue.priority {
        Some(priority) => format!("{} · {} · {priority}", found.label(), issue.kind),
        None => format!("{} · {}", found.label(), issue.kind),
    };
    stack()
        .prop("gap", "xs")
        .child(row().prop("gap", "s").prop("align", "center").child(muted(kind).prop("size", "small").prop("grow", true)).child(badge(said, tone)))
        .child(text(issue.title.as_str()).prop("weight", "medium"))
        .maybe(issue.parent.as_ref().map(|parent| muted(format!("Part of {parent}")).prop("size", "small").prop("clamp", true)))
}

/// An issue's status as Issues names it, and its tone.
fn status(status: &str) -> (String, Option<&'static str>) {
    let tone = match status {
        "done" => Some("success"),
        "in_review" => Some("info"),
        "in_progress" => Some("warn"),
        _ => None,
    };
    let mut said = status.replace('_', " ");
    if let Some(first) = said.get(..1) {
        said = first.to_uppercase() + &said[1..];
    }
    (said, tone)
}

// What the chat has read of each address it named, outside the `Chat` cell: a link in a message is drawn while the page is
// built inside `chat::with`, which can't be entered again (`publish`, `link_card`).
thread_local! {
    static KNOWN: RefCell<HashMap<String, Detail>> = RefCell::new(HashMap::new());
    static SPENT: Cell<usize> = const { Cell::new(0) };
    static GLAB_HOSTS: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
}

/// The most nodes the cards under a page's links add: a long chat that names hundreds of pull requests sent a page over the
/// 5,000 nodes Wings draws. Past it a link is a plain link, until the page is built again.
const CARD_NODES: usize = 1_200;

/// Keeps what is read of every address for the links of the page about to be built, and starts its card budget over.
pub fn publish(c: &Chat) {
    KNOWN.with(|known| *known.borrow_mut() = c.refs.details.iter().filter(|(key, _)| key.starts_with("https://")).map(|(key, detail)| (key.clone(), detail.clone())).collect());
    SPENT.with(|spent| spent.set(0));
}

/// The card of the link `href`, when it names a pull request, merge request, issue or work item the chat has a read of, in
/// any state, and the page's budget has room. Never enters the `Chat` cell.
pub fn link_card(href: &str) -> Option<Node> {
    let found = refs::forge_ref(href)?;
    let card = KNOWN.with(|known| link_card::card(&found, known.borrow().get(found.key())?, host::now()))?;
    let spent = SPENT.with(Cell::get) + card.count();
    if spent > CARD_NODES {
        return None;
    }
    SPENT.with(|total| total.set(spent));
    Some(card)
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use super::*;
    use crate::refs::Pr;

    /// Before, the section listed the newest ten and ended in an "N earlier" line.
    #[test]
    fn the_section_lists_every_pull_request_named_in_a_column_that_scrolls() {
        chat::with(|c| {
            c.refs.list = (1..=25)
                .map(|number| Ref::GitHub { url: format!("https://github.com/acme/shop/pull/{number}"), repo: "acme/shop".into(), number })
                .collect();
            c.refs.details.clear();
        });
        let tree = chat::with(|c| wings_plugin::ui::tree_json(section(c).expect("the section")));
        let text = tree.to_string();
        assert_eq!(text.matches("HoverCard").count(), 25);
        assert!(!text.contains("earlier"));
        assert!(text.contains(&format!("\"maxHeight\":{}", crate::view::LIST_HEIGHT)), "{text}");
    }

    /// A chat that names hundreds of issues lists the newest that fit and counts the rest, so the page stays under the
    /// 5,000 nodes Wings draws.
    #[test]
    fn a_chat_that_names_hundreds_of_issues_lists_the_newest_and_counts_the_rest() {
        chat::with(|c| {
            c.refs.list = (1..=200).map(|n| Ref::Issue(format!("WIN-{n}"))).collect();
            c.refs.details = (1..=200)
                .map(|n| {
                    let issue = Issue { title: format!("Issue number {n} with a title"), status: "in_progress".into(), kind: "bug, high".into(), priority: Some("high".into()), parent: Some("WIN-1 The epic".into()) };
                    (format!("WIN-{n}"), Detail::Issue(issue))
                })
                .collect();
        });
        let section = chat::with(|c| section(c).expect("the section"));
        let nodes = section.count();
        let text = wings_plugin::ui::tree_json(section).to_string();
        chat::with(|c| (c.refs.list.clear(), c.refs.details.clear()));
        assert!(nodes <= LISTED_NODES + 50, "the list sent {nodes} nodes");
        assert!(text.contains("WIN-200") && text.contains("earlier, not listed"), "{text}");
        assert!(!text.contains("\"WIN-1\""), "the oldest isn't listed: {text}");
    }

    #[test]
    fn a_long_pull_request_label_cuts_the_repo_and_keeps_its_number_before_the_state_badge() {
        let reference = Ref::Azure {
            url: "https://dev.azure.com/acme/_git/Acmecorp.Payments.Ledger/pullrequest/4821".into(),
            org: "acme".into(),
            project: "Acme".into(),
            repo: "Acmecorp.Payments.Ledger".into(),
            number: 4821,
        };
        let label = reference.label();
        let (name, number) = reference.parts();
        assert_eq!((name.as_str(), number.as_str()), ("Acmecorp.Payments.Ledger", " !4821"));
        chat::with(|c| {
            c.refs.list = vec![reference.clone()];
            c.refs.details.insert(
                reference.key().into(),
                Detail::Pr(Pr {
                    title: "Use the new service".into(),
                    state: "Merged",
                    author: "alice".into(),
                    branch: "feature/service".into(),
                    checks: None,
                    lines: None,
                    files: None,
                    review: None,
                    updated: None,
                }),
            );
        });

        let tree = chat::with(|c| wings_plugin::ui::tree_json(section(c).expect("the section")));
        fn text_node<'a>(node: &'a Value, text: &str) -> Option<&'a Value> {
            if node["type"] == "Text" && node["children"].as_array().is_some_and(|children| children.iter().any(|child| child["text"] == text)) {
                return Some(node);
            }
            node["children"].as_array()?.iter().find_map(|child| text_node(child, text))
        }
        let name_node = text_node(&tree, &name).expect("the repo's name");
        assert_eq!(name_node["props"]["truncate"], true, "{tree}");
        assert_eq!(name_node["props"]["title"], label, "{tree}");
        let number_node = text_node(&tree, &number).expect("the PR's number, apart from the name");
        // The title has a line of its own, over the repo's name, which left it a word or two.
        let title_node = text_node(&tree, "Use the new service").expect("the title");
        assert_eq!((title_node["props"]["truncate"].clone(), title_node["props"]["title"].clone()), (json!(true), json!("Use the new service")), "{tree}");
        let words = tree.to_string();
        assert!(words.contains("\"gap\":\"none\",\"grow\":true},\"type\":\"Stack\""), "the two lines are a stack that takes the room: {words}");
        assert!(number_node["props"]["truncate"].is_null(), "the number is never cut: {tree}");
        assert!(tree.to_string().contains("\"type\":\"Badge\""), "{tree}");
        assert!(tree.to_string().contains("Merged"), "{tree}");
    }

    #[test]
    fn a_listed_issue_shows_its_new_status_once_it_is_read_again_and_a_failed_read_keeps_the_old_one() {
        let status = Rc::new(RefCell::new("todo"));
        let now = status.clone();
        host::testing::answer(move |method, params| {
            if method != "callTool" || params["name"] != "tasks__get" {
                return Ok(Value::Null);
            }
            let said: &str = *now.borrow();
            Ok(match said {
                "gone" => json!({ "isError": true, "text": "No such issue" }),
                said => json!({ "text": format!("WIN-246 [{said}] (feature) A real diff\nPriority: No priority") }),
            })
        });
        let shown = || chat::with(|c| match c.refs.details.get("WIN-246") {
            Some(Detail::Issue(issue)) => issue.status.clone(),
            other => format!("{other:?}"),
        });
        chat::with(|c| c.refs.details.clear());
        let detail = task::block_on(async { look_up(&Ref::Issue("WIN-246".into())).await });
        chat::with(|c| c.refs.details.insert("WIN-246".into(), detail));
        assert_eq!(shown(), "todo");
        *status.borrow_mut() = "done";
        refresh_issues();
        task::block_on(async {});
        assert_eq!(shown(), "done");
        *status.borrow_mut() = "gone";
        refresh_issues();
        task::block_on(async {});
        assert_eq!(shown(), "done");
    }

    /// Answers the `exec` calls of a look-up from `fixtures` (program, a word of the command, what it prints), keeping each
    /// call made.
    fn answer_cli(fixtures: Vec<(&'static str, &'static str, Value)>) -> Rc<RefCell<Vec<String>>> {
        let calls = Rc::new(RefCell::new(Vec::new()));
        let kept = calls.clone();
        host::testing::answer(move |method, params| {
            if method != "exec" {
                return Ok(Value::Null);
            }
            let args: Vec<&str> = params["args"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
            let command = format!("{} {}", params["program"].as_str().unwrap(), args.join(" "));
            kept.borrow_mut().push(command.clone());
            let printed = fixtures.iter().find(|(program, word, _)| command.starts_with(program) && command.contains(word)).map(|(_, _, out)| out.clone());
            Ok(match printed {
                Some(out) => json!({ "code": 0, "stdout": out.to_string(), "stderr": "" }),
                None => json!({ "code": 1, "stdout": "", "stderr": "not found" }),
            })
        });
        calls
    }

    fn read(found: &str) -> Detail {
        let found = refs::forge_ref(found).expect("an address");
        task::block_on(async move { look_up(&found).await })
    }

    #[test]
    fn each_kind_is_read_with_its_own_command_and_a_failure_says_why() {
        GLAB_HOSTS.with(|hosts| *hosts.borrow_mut() = None);
        let calls = answer_cli(vec![
            ("glab auth status", "", json!({ "hosts": [{ "host": "gitlab.example.com", "state": "ok" }] })),
            ("gh pr view", "--json", json!({ "title": "A PR", "state": "OPEN", "isDraft": false })),
            ("gh issue view", "--json", json!({ "title": "An issue", "state": "OPEN" })),
            ("glab api --hostname gitlab.example.com projects/grp%2Fp/merge_requests/5/approvals", "", json!({ "approved_by": [{ "user": { "username": "bob" } }] })),
            ("glab api --hostname gitlab.example.com projects/3/pipelines/31/jobs", "", json!([{ "status": "success" }])),
            ("glab api --hostname gitlab.example.com projects/grp%2Fp/merge_requests/5", "", json!({ "title": "An MR", "state": "opened", "head_pipeline": { "id": 31, "project_id": 3 } })),
            ("glab api --hostname gitlab.example.com projects/grp%2Fp/issues/34", "", json!({ "title": "A GitLab issue", "state": "opened" })),
            ("az boards work-item show", "", json!({ "fields": { "System.WorkItemType": "Bug", "System.Title": "An item" } })),
        ]);
        let title = |detail: Detail| link_card::title_of(&detail).map(str::to_owned);
        assert_eq!(title(read("https://github.com/o/r/pull/12")).as_deref(), Some("A PR"));
        assert_eq!(title(read("https://github.com/o/r/issues/34")).as_deref(), Some("An issue"));
        let Detail::Pr(mr) = read("https://gitlab.example.com/grp/p/-/merge_requests/5") else { panic!("an MR") };
        assert_eq!((mr.title.as_str(), mr.checks, mr.review.as_deref()), ("An MR", Some((1, 0, 0)), Some("1 approved")));
        assert_eq!(title(read("https://gitlab.example.com/grp/p/-/issues/34")).as_deref(), Some("A GitLab issue"));
        assert_eq!(title(read("https://dev.azure.com/org/My%20Project/_workitems/edit/1234")).as_deref(), Some("An item"));
        assert_eq!(
            *calls.borrow(),
            [
                "gh pr view https://github.com/o/r/pull/12 --json title,state,isDraft,author,headRefName,baseRefName,additions,deletions,changedFiles,statusCheckRollup,updatedAt,mergedBy,latestReviews,reviewRequests",
                "gh issue view https://github.com/o/r/issues/34 --json title,state,stateReason,author,assignees,labels,comments,updatedAt",
                "glab auth status --all --output json",
                "glab api --hostname gitlab.example.com projects/grp%2Fp/merge_requests/5",
                "glab api --hostname gitlab.example.com projects/grp%2Fp/merge_requests/5/approvals",
                "glab api --hostname gitlab.example.com projects/3/pipelines/31/jobs?per_page=100",
                "glab api --hostname gitlab.example.com projects/grp%2Fp/issues/34",
                "az boards work-item show --id 1234 --organization https://dev.azure.com/org --output json",
            ]
        );
        // Nothing printed is a card that can't be read; a program that isn't signed in says so.
        answer_cli(vec![]);
        assert_eq!(read("https://github.com/o/r/pull/12"), Detail::Missing);
        host::testing::answer(|_, _| Ok(json!({ "code": 1, "stdout": "", "stderr": "To get started with GitHub CLI, please run:  gh auth login" })));
        assert_eq!(read("https://github.com/o/r/issues/12"), Detail::SignedOut);
        host::testing::answer(|_, _| Ok(json!({ "code": 1, "stdout": "", "stderr": "ERROR: Please run 'az login' to setup account." })));
        assert_eq!(read("https://dev.azure.com/org/p/_workitems/edit/1"), Detail::SignedOut);
        host::testing::answer(|_, _| Ok(json!({ "code": 1, "stdout": "", "stderr": "glab: 401 Unauthorized" })));
        assert_eq!(read("https://gitlab.example.com/g/p/-/issues/1"), Detail::SignedOut);
    }

    fn known_pr(title: &str) -> Detail {
        Detail::Pr(Pr { title: title.into(), state: "Open", author: "alice".into(), branch: "fix → main".into(), checks: Some((1, 0, 0)), lines: Some((4, 1)), files: Some(2), review: None, updated: Some(0.0) })
    }

    #[test]
    fn a_link_to_something_read_shows_its_card_inside_the_page_build_and_any_other_link_stays_plain() {
        wings_plugin::markdown::set_link_card(link_card);
        chat::with(|c| {
            c.refs.details.clear();
            c.refs.details.insert("https://github.com/o/r/pull/12".into(), known_pr("Fix the total"));
            c.refs.details.insert("https://gitlab.example.com/g/p/-/issues/34".into(), Detail::Loading);
            c.refs.details.insert("ABC-1".into(), Detail::Issue(refs::issue_of("ABC-1 [todo] (bug) Fix").unwrap()));
            publish(c);
        });
        // The page is built inside `chat::with`: the hook can't enter it again.
        let tree = chat::with(|_| {
            wings_plugin::ui::tree_json(wings_plugin::markdown::markdown(
                "see https://github.com/o/r/pull/12/files, https://gitlab.example.com/g/p/-/issues/34 and https://github.com/o/r/pull/99 or https://example.com/docs",
            ))
        });
        let text = tree.to_string();
        assert_eq!(text.matches("\"HoverCard\"").count(), 2, "{text}");
        assert!(text.contains("Fix the total") && text.contains("Reading it"), "{text}");
        assert!(link_card("https://github.com/o/r/pull/99").is_none() && link_card("https://example.com/docs").is_none() && link_card("ABC-1").is_none());
        chat::with(|c| c.refs.details.clear());
    }

    #[test]
    fn links_past_the_cards_node_budget_are_plain_links_until_the_page_is_built_again() {
        chat::with(|c| {
            c.refs.details = (1..=100).map(|n| (format!("https://github.com/o/r/pull/{n}"), known_pr("A pull request with a title"))).collect();
            publish(c);
        });
        let shown = (1..=100).filter_map(|n| link_card(&format!("https://github.com/o/r/pull/{n}"))).map(|card| card.count()).collect::<Vec<_>>();
        assert!(!shown.is_empty() && shown.len() < 100, "{} cards", shown.len());
        assert!(shown.iter().sum::<usize>() <= CARD_NODES, "{shown:?}");
        chat::with(|c| publish(c));
        assert!(link_card("https://github.com/o/r/pull/1").is_some());
        chat::with(|c| c.refs.details.clear());
    }

    #[test]
    fn the_mentioned_list_names_a_merge_request_and_a_work_item_with_their_cards() {
        let gitlab = Ref::GitLab { url: "https://gitlab.example.com/g/p/-/merge_requests/5".into(), host: "gitlab.example.com".into(), path: "g/p".into(), number: 5 };
        let item = Ref::WorkItem { url: "https://dev.azure.com/org/My%20Project/_workitems/edit/1234".into(), organization: "https://dev.azure.com/org".into(), project: "My Project".into(), number: 1234 };
        chat::with(|c| {
            c.refs.list = vec![gitlab.clone(), item.clone()];
            c.refs.details.clear();
            c.refs.details.insert(gitlab.key().into(), known_pr("Return the coupon"));
            c.refs.details.insert(item.key().into(), Detail::WorkItem(refs::work_item(&json!({ "fields": { "System.WorkItemType": "Bug", "System.Title": "Old total", "System.State": "Active" } })).unwrap()));
        });
        let text = chat::with(|c| wings_plugin::ui::tree_json(section(c).expect("the section"))).to_string();
        chat::with(|c| (c.refs.list.clear(), c.refs.details.clear()));
        assert_eq!(text.matches("\"HoverCard\"").count(), 2, "{text}");
        for said in ["g/p", "!5", "Return the coupon", "Bug", " 1234", "Old total", "Active", "Merge request"] {
            assert!(text.contains(&format!("\"{said}\"")) || said == "Merge request", "{said}: {text}");
        }
    }

    /// Before, a plain link went to the browser at once, and a pull request's address only from its own row.
    #[test]
    fn a_click_on_a_link_opens_it_in_the_plugin_that_handles_it_and_in_the_browser_when_none_does() {
        let calls = Rc::new(RefCell::new(Vec::new()));
        let handled = Rc::new(std::cell::Cell::new(true));
        let (kept, plugin) = (calls.clone(), handled.clone());
        host::testing::answer(move |method, params| {
            kept.borrow_mut().push((method.to_owned(), params.clone()));
            if method == "openLink" && !plugin.get() { Err("no plugin opens it".to_owned()) } else { Ok(Value::Null) }
        });
        let url = "https://github.com/o/r/issues/34";
        assert!(chat::hook_link(url));
        task::block_on(async {});
        assert_eq!(*calls.borrow(), [("openLink".to_owned(), json!({ "text": url }))]);
        calls.borrow_mut().clear();
        handled.set(false);
        assert!(chat::hook_link(url));
        task::block_on(async {});
        assert_eq!(*calls.borrow(), [("openLink".to_owned(), json!({ "text": url })), ("openUrl".to_owned(), json!({ "url": url }))]);
        // Only an https link is taken: anything else is left to Wings' own default.
        calls.borrow_mut().clear();
        assert!(!chat::hook_link("mailto:a@example.com"));
        assert!(calls.borrow().is_empty());
    }

    #[test]
    fn a_gitlab_host_glab_isnt_set_up_for_runs_no_api_call_and_the_others_do() {
        let calls = answer_cli(vec![
            ("glab auth status --all --output json", "", json!({ "hosts": [{ "host": "Gitlab.Example.com", "state": "ok" }] })),
            ("glab api", "", json!({ "title": "An issue", "state": "opened" })),
        ]);
        GLAB_HOSTS.with(|hosts| *hosts.borrow_mut() = None);
        for evil in ["https://evil.example/a/b/-/merge_requests/1", "https://github.com.evil.example/a/b/-/issues/1", "https://gitlab.example.com.evil.example/a/b/-/issues/1"] {
            assert_eq!(read(evil), Detail::Missing, "{evil}");
        }
        assert!(!calls.borrow().iter().any(|call| call.starts_with("glab api")), "{:?}", calls.borrow());
        // gitlab.com and a configured host (in any case) are read; the list of hosts is read once.
        assert!(matches!(read("https://gitlab.com/a/b/-/issues/1"), Detail::Thread(_)));
        assert!(matches!(read("https://gitlab.example.com/a/b/-/issues/1"), Detail::Thread(_)));
        assert_eq!(calls.borrow().iter().filter(|call| call.starts_with("glab auth status")).count(), 1);
        assert_eq!(calls.borrow().iter().filter(|call| call.starts_with("glab api --hostname")).count(), 2);
    }

    #[test]
    fn gh_and_az_only_ever_run_for_their_own_hosts() {
        let calls = answer_cli(vec![]);
        GLAB_HOSTS.with(|hosts| *hosts.borrow_mut() = Some(Vec::new()));
        for lookalike in [
            "https://github.com.evil.example/o/r/pull/1",
            "https://github.com@evil.example/o/r/issues/1",
            "https://github.com:8443/o/r/pull/1",
            "https://dev.azure.com.evil.example/o/p/_workitems/edit/1",
            "https://evil.example/o/p/_workitems/edit/1",
            "https://a.b.visualstudio.com/p/_workitems/edit/1",
            "https://acme.visualstudio.com.evil.example/p/_workitems/edit/1",
        ] {
            assert_eq!(refs::forge_ref(lookalike), None, "{lookalike}");
        }
        assert!(calls.borrow().is_empty());
    }
}

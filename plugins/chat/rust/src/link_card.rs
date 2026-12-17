//! The card of a pull request, merge request, issue or work item that a link names: a head line with the state's icon in its
//! tone, where it is from, its state and its age, the title, then a row for each fact the forge gave (the branches, the
//! checks, the people, the size). It shows under a link in a message and in the side panel's Mentioned list. A card of
//! something still being read, or that couldn't be, keeps the head and says so.

use wings_plugin::{
    format::plural,
    ui::{Node, avatar, badge, dot, icon, muted, row, stack, text},
};

use crate::{
    forge_card::{CIRCLE_CHECK, CIRCLE_X, ISSUE, MERGE, PULL},
    refs::{Detail, Pr, Ref, Thread, WorkItem},
    view::lead,
};

/// Lucide's `git-pull-request-draft`, `git-pull-request-closed`, `git-branch`, `circle-dot-dashed`, `message-square`,
/// `calendar` and `square`, in 24-point boxes.
const PULL_DRAFT: [&str; 5] = ["M18 15a3 3 0 1 0 0 6a3 3 0 1 0 0-6z", "M6 3a3 3 0 1 0 0 6a3 3 0 1 0 0-6z", "M18 6V5", "M18 11v-1", "M6 9v12"];
const PULL_CLOSED: [&str; 6] = ["m15.5 3.5 5 5", "m15.5 8.5 5-5", "M18 11.62V15", "M6 9v12", "M18 15a3 3 0 1 0 0 6a3 3 0 1 0 0-6z", "M6 3a3 3 0 1 0 0 6a3 3 0 1 0 0-6z"];
const BRANCH: [&str; 3] = ["M15 6a9 9 0 0 0-9 9V3", "M18 3a3 3 0 1 0 0 6a3 3 0 1 0 0-6z", "M6 15a3 3 0 1 0 0 6a3 3 0 1 0 0-6z"];
const RUNNING: [&str; 9] = [
    "M10.1 2.18a9.93 9.93 0 0 1 3.8 0",
    "M17.6 3.71a9.95 9.95 0 0 1 2.69 2.7",
    "M21.82 10.1a9.93 9.93 0 0 1 0 3.8",
    "M20.29 17.6a9.95 9.95 0 0 1-2.7 2.69",
    "M13.9 21.82a9.94 9.94 0 0 1-3.8 0",
    "M6.4 20.29a9.95 9.95 0 0 1-2.69-2.7",
    "M2.18 13.9a9.93 9.93 0 0 1 0-3.8",
    "M3.71 6.4a9.95 9.95 0 0 1 2.7-2.69",
    "M12 11a1 1 0 1 0 0 2a1 1 0 0 0 0-2z",
];
const COMMENT: [&str; 1] = ["M22 17a2 2 0 0 1-2 2H6.828a2 2 0 0 0-1.414.586l-2.202 2.202A.71.71 0 0 1 2 21.286V5a2 2 0 0 1 2-2h16a2 2 0 0 1 2 2z"];
const CALENDAR: [&str; 4] = ["M8 2v3", "M16 2v3", "M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z", "M3 9h18"];
const SQUARE: [&str; 1] = ["M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z"];

/// How many labels an issue's card lists.
const LABELS: usize = 6;

type Mark = &'static [&'static str];

fn small(said: impl Into<String>) -> Node {
    text(said).prop("size", "small")
}

fn small_muted(said: impl Into<String>) -> Node {
    muted(said).prop("size", "small")
}

/// How long ago `ms` was at `now`, in the fewest characters: `now`, `5m`, `2h`, `3d`, `2mo`, `1y`.
pub fn age(ms: f64, now: f64) -> String {
    let minutes = ((now - ms) / 60_000.0).round().max(0.0) as u64;
    match minutes {
        0 => "now".to_owned(),
        1..=59 => format!("{minutes}m"),
        60..=1439 => format!("{}h", minutes / 60),
        1440..=43_199 => format!("{}d", minutes / 1440),
        43_200..=525_599 => format!("{}mo", minutes / 43_200),
        _ => format!("{}y", minutes / 525_600),
    }
}

/// The icon of a pull request or merge request in `state`, and its tone.
fn pr_mark(state: &str) -> (Mark, &'static str) {
    match state {
        "Draft" => (&PULL_DRAFT, "muted"),
        "Merged" => (&MERGE, "success"),
        "Closed" => (&PULL_CLOSED, "danger"),
        _ => (&PULL, "info"),
    }
}

/// The icon of an issue in `state`, and its tone: closed as completed is done, closed as not planned is only closed.
fn thread_mark(state: &str) -> (Mark, &'static str) {
    match state {
        "Closed" => (&CIRCLE_CHECK, "success"),
        "Not planned" => (&CIRCLE_CHECK, "muted"),
        _ => (&ISSUE, "info"),
    }
}

/// A work item's state in a tone: new is muted, active info, resolved warn and closed success; any other state muted.
pub fn work_state_tone(state: &str) -> &'static str {
    match state.to_lowercase().as_str() {
        "active" => "info",
        "resolved" => "warn",
        "closed" => "success",
        _ => "muted",
    }
}

/// A work item's type in a tone.
fn work_kind_tone(kind: &str) -> &'static str {
    match kind.to_lowercase().as_str() {
        "bug" => "danger",
        "task" | "epic" => "warn",
        "feature" => "merged",
        "user story" | "product backlog item" | "issue" | "requirement" => "info",
        _ => "muted",
    }
}

/// The state and its tone as a badge has them, for a row of the Mentioned list: `Draft` and `New` have none.
pub fn badge_of(detail: &Detail) -> Option<(String, Option<&'static str>)> {
    let tone = |tone: &'static str| Some(tone).filter(|tone| *tone != "muted");
    match detail {
        Detail::Pr(pr) => Some((pr.state.to_owned(), tone(pr_mark(pr.state).1))),
        Detail::Thread(thread) => Some((thread.state.to_owned(), tone(thread_mark(thread.state).1))),
        Detail::WorkItem(item) => Some((item.state.clone(), tone(work_state_tone(&item.state)))),
        _ => None,
    }
}

/// The title of what was read.
pub fn title_of(detail: &Detail) -> Option<&str> {
    match detail {
        Detail::Pr(pr) => Some(&pr.title),
        Detail::Thread(thread) => Some(&thread.title),
        Detail::WorkItem(item) => Some(&item.title),
        _ => None,
    }
}

/// The head line: the mark, then where it is from (the name may be cut short, the number never) and what follows it, then its
/// age.
fn head(mark: Mark, tone: &str, name: String, number: String, tail: String, age: Option<String>) -> Node {
    row()
        .prop("gap", "s")
        .prop("align", "center")
        .child(icon(24, 2.0, mark).prop("size", 14).prop("tone", tone))
        .child(
            row()
                .prop("gap", "none")
                .prop("align", "center")
                .prop("grow", true)
                .child(small_muted(name).prop("truncate", true))
                .child(small_muted(number).prop("mono", true))
                .maybe((!tail.is_empty()).then(|| small_muted(tail))),
        )
        .maybe(age.map(small_muted))
}

/// A fact: its mark in a 16-point box, then what it says, which takes the room left and is cut short.
fn fact(mark: Node, said: Node) -> Node {
    row().prop("gap", "s").prop("align", "center").child(lead(mark)).child(stack().prop("grow", true).child(said.prop("truncate", true)))
}

fn mark(paths: Mark, tone: &str) -> Node {
    icon(24, 2.0, paths).prop("size", 14).prop("tone", tone)
}

/// The head line, the title, and under them the facts with a larger gap between.
fn frame(head: Node, title: &str, facts: Vec<Node>) -> Node {
    let top = stack().prop("gap", "xs").child(head).child(text(title).prop("weight", "medium").prop("clamp", true));
    let card = stack().prop("gap", "s").child(top);
    if facts.is_empty() { card } else { card.child(stack().prop("gap", "xs").children(facts)) }
}

/// What a pull request or merge request's name is in its head: Azure's has its project.
fn name_of(found: &Ref) -> (String, String) {
    let (name, number) = found.parts();
    match found {
        Ref::Azure { project, repo, .. } => (format!("{project} / {repo}"), number),
        _ => (name, number),
    }
}

fn checks_fact((passed, failed, running): (usize, usize, usize)) -> Node {
    let (paths, tone, said) = if failed > 0 {
        (&CIRCLE_X[..], "danger", format!("{failed} of {} failed", plural(passed + failed + running, "check")))
    } else if running > 0 {
        (&RUNNING[..], "warn", format!("{running} {} running, {passed} passed", if running == 1 { "check" } else { "checks" }))
    } else {
        (&CIRCLE_CHECK[..], "success", format!("{} passed", plural(passed, "check")))
    };
    fact(mark(paths, tone), small(said))
}

fn size_fact(lines: Option<(u64, u64)>, files: Option<u64>) -> Option<Node> {
    if lines.is_none() && files.is_none() {
        return None;
    }
    let files = files.map(|files| small_muted(format!("{}{}", if lines.is_some() { "· " } else { "" }, plural(files as usize, "file"))));
    Some(
        row()
            .prop("gap", "s")
            .prop("align", "center")
            .child(lead(stack()))
            .maybe(lines.map(|(added, removed)| {
                row().prop("gap", "s").child(small(format!("+{added}")).prop("mono", true).prop("tone", "success")).child(small(format!("−{removed}")).prop("mono", true).prop("tone", "danger"))
            }))
            .maybe(files),
    )
}

fn people_fact(who: &str, said: String) -> Node {
    fact(avatar(who, false), small(said))
}

fn pr_card(found: &Ref, pr: &Pr, now: f64) -> Node {
    let (paths, tone) = pr_mark(pr.state);
    let (name, number) = name_of(found);
    let mut facts = Vec::new();
    if !pr.branch.trim_matches([' ', '→']).is_empty() {
        facts.push(fact(mark(&BRANCH, "muted"), small_muted(pr.branch.as_str()).prop("mono", true)));
    }
    facts.extend(pr.checks.filter(|(passed, failed, running)| passed + failed + running > 0).map(checks_fact));
    if !pr.author.is_empty() {
        let said = match &pr.review {
            Some(review) => format!("{} · {review}", pr.author),
            None => pr.author.clone(),
        };
        facts.push(people_fact(&pr.author, said));
    }
    facts.extend(size_fact(pr.lines, pr.files));
    frame(head(paths, tone, name, number, format!(" · {}", pr.state), pr.updated.map(|ms| age(ms, now))), &pr.title, facts)
}

fn thread_card(found: &Ref, issue: &Thread, now: f64) -> Node {
    let (paths, tone) = thread_mark(issue.state);
    let (name, number) = name_of(found);
    let mut facts = Vec::new();
    // Whoever it is with, else who opened it.
    let owner = issue.assignee.as_deref().unwrap_or(&issue.author);
    if !owner.is_empty() {
        let said = match (issue.assignee.as_deref(), issue.author.as_str()) {
            (Some(assignee), author) if !author.is_empty() && assignee != author => format!("{assignee} · opened by {author}"),
            _ => format!("{owner} · opened it"),
        };
        facts.push(people_fact(owner, said));
    }
    if issue.comments > 0 {
        facts.push(fact(mark(&COMMENT, "muted"), small(plural(issue.comments, "comment"))));
    }
    if !issue.labels.is_empty() {
        facts.push(row().prop("gap", "s").prop("align", "center").prop("wrap", true).child(lead(stack())).children(issue.labels.iter().take(LABELS).map(|label| badge(label.as_str(), None))));
    }
    frame(head(paths, tone, name, number, format!(" · {}", issue.state), issue.updated.map(|ms| age(ms, now))), &issue.title, facts)
}

fn work_item_card(found: &Ref, item: &WorkItem, now: f64) -> Node {
    let number = found.parts().1;
    let project = if item.project.is_empty() { project_of(found) } else { item.project.as_str() };
    let mut facts = vec![fact(dot().prop("tone", work_state_tone(&item.state)), small(item.state.as_str()))];
    facts.push(match &item.assignee {
        Some(who) => people_fact(who, who.clone()),
        None => fact(stack(), small_muted("Unassigned")),
    });
    let place: Vec<&str> = item.iteration.iter().chain(item.area.iter()).map(String::as_str).collect();
    if !place.is_empty() {
        facts.push(fact(mark(&CALENDAR, "muted"), small_muted(place.join(" · "))));
    }
    frame(head(&SQUARE, work_kind_tone(&item.kind), item.kind.clone(), number, format!(" · {project}"), item.updated.map(|ms| age(ms, now))), &item.title, facts)
}

fn project_of(found: &Ref) -> &str {
    match found {
        Ref::WorkItem { project, .. } | Ref::Azure { project, .. } => project,
        _ => "",
    }
}

/// The head of a card that has no facts: the kind's own mark, muted, and the name and number.
fn plain_head(found: &Ref) -> Node {
    let paths = match found {
        Ref::GitHubIssue { .. } | Ref::GitLabIssue { .. } | Ref::Issue(_) => &ISSUE[..],
        Ref::WorkItem { .. } => &SQUARE[..],
        _ => &PULL[..],
    };
    let (name, number) = name_of(found);
    head(paths, "muted", name, number, String::new(), None)
}

/// The card of `found` as far as it is known, as of `now`. None for one of Wings' own issue keys, which has its own card.
pub fn card(found: &Ref, detail: &Detail, now: f64) -> Option<Node> {
    Some(match detail {
        Detail::Pr(pr) => pr_card(found, pr, now),
        Detail::Thread(issue) => thread_card(found, issue, now),
        Detail::WorkItem(item) => work_item_card(found, item, now),
        Detail::Loading => stack().prop("gap", "s").child(plain_head(found)).child(small_muted("Reading it…").prop("shimmer", true)),
        Detail::Missing => stack()
            .prop("gap", "xs")
            .child(plain_head(found))
            .child(small(format!("{} couldn't read it.", found.cli())))
            .child(small_muted("Click the link to open it anyway.")),
        Detail::SignedOut => stack()
            .prop("gap", "xs")
            .child(plain_head(found))
            .child(small(format!("{} isn't signed in on this computer.", found.cli())))
            .child(small_muted("Click the link to open it anyway.")),
        Detail::Issue(_) => return None,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::Value;
    use wings_plugin::ui::tree_json;

    use super::*;

    const NOW: f64 = 1_800_000_000_000.0;
    const HOUR: f64 = 3_600_000.0;

    fn github() -> Ref {
        Ref::GitHub { url: "https://github.com/o/r/pull/12".into(), repo: "o/r".into(), number: 12 }
    }

    fn pr(state: &'static str) -> Pr {
        Pr {
            title: "Fix the cart total".into(),
            state,
            author: "alice".into(),
            branch: "fix/cart-total → main".into(),
            checks: Some((12, 1, 0)),
            lines: Some((48, 12)),
            files: Some(6),
            review: Some("1 approved, 1 asked for changes".into()),
            updated: Some(NOW - 2.0 * HOUR),
        }
    }

    fn tree(found: &Ref, detail: &Detail) -> Value {
        tree_json(card(found, detail, NOW).expect("a card"))
    }

    /// Every text in the tree, in order.
    fn texts(node: &Value, out: &mut Vec<String>) {
        if let Some(said) = node["text"].as_str() {
            out.push(said.to_owned());
        }
        for child in node["children"].as_array().into_iter().flatten() {
            texts(child, out);
        }
    }

    fn said(tree: &Value) -> Vec<String> {
        let mut out = Vec::new();
        texts(tree, &mut out);
        out
    }

    /// The first node whose own text is `said`.
    fn node_of<'a>(node: &'a Value, said: &str) -> Option<&'a Value> {
        if node["children"].as_array().is_some_and(|children| children.iter().any(|child| child["text"] == said)) {
            return Some(node);
        }
        node["children"].as_array()?.iter().find_map(|child| node_of(child, said))
    }

    /// The tone and first path of every drawn icon, in order.
    fn icons(node: &Value, out: &mut Vec<(String, String)>) {
        if node["type"] == "Svg" {
            out.push((node["props"]["tone"].as_str().unwrap_or_default().to_owned(), node["props"]["shapes"][0][1]["d"].as_str().unwrap_or_default().to_owned()));
        }
        for child in node["children"].as_array().into_iter().flatten() {
            icons(child, out);
        }
    }

    fn marks(tree: &Value) -> Vec<(String, String)> {
        let mut out = Vec::new();
        icons(tree, &mut out);
        out
    }

    fn tone(tree: &Value, said: &str) -> String {
        node_of(tree, said).unwrap_or_else(|| panic!("no {said:?} in {tree}"))["props"]["tone"].as_str().unwrap_or_default().to_owned()
    }

    #[test]
    fn a_pull_request_card_has_a_head_the_title_and_a_row_for_each_fact() {
        let tree = tree(&github(), &Detail::Pr(pr("Open")));
        assert_eq!(
            said(&tree),
            ["o/r", "#12", " · Open", "2h", "Fix the cart total", "fix/cart-total → main", "1 of 13 checks failed", "alice · 1 approved, 1 asked for changes", "+48", "−12", "· 6 files"]
        );
        let title = node_of(&tree, "Fix the cart total").unwrap();
        assert_eq!((title["props"]["weight"].as_str(), title["props"]["clamp"].as_bool()), (Some("medium"), Some(true)));
        assert_eq!(node_of(&tree, "fix/cart-total → main").unwrap()["props"]["mono"], true);
        assert_eq!((tone(&tree, "+48"), tone(&tree, "−12"), tone(&tree, "1 of 13 checks failed")), ("success".into(), "danger".into(), String::new()));
        // The marks: the head's state, the branch, the failed check, in 14-point boxes.
        let marks = marks(&tree);
        assert_eq!((marks[0].0.as_str(), marks[1].0.as_str(), marks[2].0.as_str()), ("info", "muted", "danger"));
        assert_eq!(marks[2].1, CIRCLE_X[0]);
    }

    #[test]
    fn a_pull_request_card_leaves_out_a_row_the_forge_didnt_give() {
        let bare = Pr { checks: None, lines: None, files: None, review: None, author: String::new(), ..pr("Open") };
        assert_eq!(said(&tree(&github(), &Detail::Pr(bare))), ["o/r", "#12", " · Open", "2h", "Fix the cart total", "fix/cart-total → main"]);
        let files_only = Pr { lines: None, ..pr("Open") };
        assert!(said(&tree(&github(), &Detail::Pr(files_only))).contains(&"6 files".to_owned()));
    }

    #[test]
    fn each_pull_request_state_has_its_icon_and_tone() {
        let mark = |state| marks(&tree(&github(), &Detail::Pr(pr(state))))[0].clone();
        assert_eq!(mark("Open"), ("info".into(), PULL[0].into()));
        assert_eq!(mark("Draft"), ("muted".into(), PULL_DRAFT[0].into()));
        assert_eq!(mark("Merged"), ("success".into(), MERGE[0].into()));
        assert_eq!(mark("Closed"), ("danger".into(), PULL_CLOSED[0].into()));
    }

    #[test]
    fn the_checks_row_says_failed_running_or_passed() {
        let said = |checks| {
            let tree = tree(&github(), &Detail::Pr(Pr { checks: Some(checks), ..pr("Open") }));
            let marks = marks(&tree);
            (self::said(&tree).into_iter().find(|said| said.contains("check")).unwrap(), marks[2].0.clone(), marks[2].1.clone())
        };
        assert_eq!(said((12, 1, 0)), ("1 of 13 checks failed".into(), "danger".into(), CIRCLE_X[0].into()));
        assert_eq!(said((4, 0, 1)), ("1 check running, 4 passed".into(), "warn".into(), RUNNING[0].into()));
        assert_eq!(said((8, 0, 0)), ("8 checks passed".into(), "success".into(), CIRCLE_CHECK[0].into()));
    }

    #[test]
    fn an_azure_pull_request_names_its_project_and_a_merge_request_its_group() {
        let azure = Ref::Azure { url: "https://dev.azure.com/org/p/_git/r/pullrequest/4821".into(), org: "org".into(), project: "My Project".into(), repo: "r".into(), number: 4821 };
        assert_eq!(&said(&tree(&azure, &Detail::Pr(pr("Draft"))))[..3], ["My Project / r", " !4821", " · Draft"]);
        let gitlab = Ref::GitLab { url: "https://gitlab.example.com/g/p/-/merge_requests/5".into(), host: "gitlab.example.com".into(), path: "g/p".into(), number: 5 };
        assert_eq!(&said(&tree(&gitlab, &Detail::Pr(pr("Merged"))))[..3], ["g/p", "!5", " · Merged"]);
    }

    fn thread() -> Thread {
        Thread { title: "Total is wrong".into(), state: "Open", author: "dave".into(), assignee: Some("erin".into()), comments: 3, labels: vec!["bug".into(), "cart".into()], updated: Some(NOW - 48.0 * HOUR) }
    }

    fn issue_ref() -> Ref {
        Ref::GitHubIssue { url: "https://github.com/o/r/issues/34".into(), repo: "o/r".into(), number: 34 }
    }

    #[test]
    fn an_issue_card_says_who_has_it_the_comments_and_the_labels() {
        let tree = tree(&issue_ref(), &Detail::Thread(thread()));
        assert_eq!(said(&tree), ["o/r", "#34", " · Open", "2d", "Total is wrong", "erin · opened by dave", "3 comments", "bug", "cart"]);
        assert_eq!(marks(&tree)[0], ("info".to_owned(), ISSUE[0].to_owned()));
        assert_eq!(node_of(&tree, "bug").unwrap()["type"], "Badge");
        // Nobody has it, nothing was said, and it has no labels: only who opened it.
        let alone = Thread { assignee: None, comments: 0, labels: vec![], ..thread() };
        assert_eq!(&said(&self::tree(&issue_ref(), &Detail::Thread(alone)))[5..], ["dave · opened it"]);
    }

    #[test]
    fn a_closed_issue_is_done_unless_it_was_not_planned() {
        let mark = |state| marks(&tree(&issue_ref(), &Detail::Thread(Thread { state, ..thread() })))[0].clone();
        assert_eq!(mark("Closed"), ("success".into(), CIRCLE_CHECK[0].into()));
        assert_eq!(mark("Not planned"), ("muted".into(), CIRCLE_CHECK[0].into()));
    }

    fn item() -> WorkItem {
        WorkItem {
            kind: "Bug".into(),
            title: "Old total".into(),
            state: "Active".into(),
            assignee: Some("frank".into()),
            project: "My Project".into(),
            iteration: Some("Sprint 14".into()),
            area: Some("My Project\\Cart".into()),
            updated: Some(NOW - 24.0 * HOUR),
        }
    }

    fn work_ref() -> Ref {
        Ref::WorkItem { url: "https://dev.azure.com/org/My%20Project/_workitems/edit/1234".into(), organization: "https://dev.azure.com/org".into(), project: "My Project".into(), number: 1234 }
    }

    #[test]
    fn a_work_item_card_has_its_type_state_assignee_and_sprint() {
        let tree = tree(&work_ref(), &Detail::WorkItem(item()));
        assert_eq!(said(&tree), ["Bug", " 1234", " · My Project", "1d", "Old total", "Active", "frank", "Sprint 14 · My Project\\Cart"]);
        assert_eq!(marks(&tree)[0], ("danger".to_owned(), SQUARE[0].to_owned()));
        let dot = |tree: &Value| {
            fn find(node: &Value) -> Option<String> {
                if node["type"] == "Dot" {
                    return node["props"]["tone"].as_str().map(str::to_owned);
                }
                node["children"].as_array()?.iter().find_map(find)
            }
            find(tree)
        };
        assert_eq!(dot(&tree).as_deref(), Some("info"));
        for (state, tone) in [("New", "muted"), ("Resolved", "warn"), ("Closed", "success"), ("Something else", "muted")] {
            assert_eq!(dot(&self::tree(&work_ref(), &Detail::WorkItem(WorkItem { state: state.into(), ..item() }))).as_deref(), Some(tone), "{state}");
        }
        let nobody = WorkItem { assignee: None, iteration: None, area: None, ..item() };
        let tree = self::tree(&work_ref(), &Detail::WorkItem(nobody));
        assert_eq!(&said(&tree)[5..], ["Active", "Unassigned"]);
        assert_eq!(tone(&tree, "Unassigned"), "muted");
    }

    #[test]
    fn a_card_still_being_read_shimmers_and_one_that_cant_be_read_says_so() {
        let loading = tree(&github(), &Detail::Loading);
        assert_eq!(said(&loading), ["o/r", "#12", "Reading it…"]);
        assert_eq!(node_of(&loading, "Reading it…").unwrap()["props"]["shimmer"], true);
        assert_eq!(marks(&loading)[0].0, "muted");
        let missing = tree(&Ref::GitLab { url: "https://gitlab.example.com/g/p/-/merge_requests/5".into(), host: "gitlab.example.com".into(), path: "g/p".into(), number: 5 }, &Detail::Missing);
        assert_eq!(&said(&missing)[2..], ["glab couldn't read it.", "Click the link to open it anyway."]);
        assert_eq!(&said(&tree(&work_ref(), &Detail::SignedOut))[2..], ["az isn't signed in on this computer.", "Click the link to open it anyway."]);
        assert!(card(&Ref::Issue("ABC-1".into()), &Detail::Missing, NOW).is_some() && card(&github(), &Detail::Issue(crate::refs::issue_of("ABC-1 [todo] (bug) Fix").unwrap()), NOW).is_none());
    }

    #[test]
    fn an_age_is_the_fewest_characters() {
        let ago = |minutes: f64| age(NOW - minutes * 60_000.0, NOW);
        assert_eq!([ago(0.2), ago(5.0), ago(120.0), ago(60.0 * 72.0), ago(60.0 * 24.0 * 70.0), ago(60.0 * 24.0 * 800.0)], ["now", "5m", "2h", "3d", "2mo", "2y"]);
    }
}

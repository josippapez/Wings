//! The pull requests and issues a conversation names, for the chat's side panel: Wings issue keys (`ABC-12`) and the
//! addresses of GitHub and Azure DevOps pull requests in what you and Claude wrote. What a command printed isn't read: a
//! look at another project's pull request isn't one the chat is about. Each comes once, in the order the conversation
//! first named it. What the Issues plugin, `gh` and `az` say of each is read once and kept (`Detail`).

use std::collections::{HashMap, HashSet};

use serde_json::Value;
use wings_plugin::format::{parse_time, plural};

use crate::session::{Row, Session};

#[derive(Clone, Debug, PartialEq)]
pub enum Ref {
    /// An issue key, which only names an issue once the Issues plugin knows it.
    Issue(String),
    GitHub { url: String, repo: String, number: u64 },
    Azure { url: String, org: String, project: String, repo: String, number: u64 },
    /// A GitLab merge request, on any host: `path` is the project's, with its groups.
    GitLab { url: String, host: String, path: String, number: u64 },
    GitHubIssue { url: String, repo: String, number: u64 },
    GitLabIssue { url: String, host: String, path: String, number: u64 },
    /// An Azure DevOps work item. `organization` is its address (`https://dev.azure.com/<org>`), which `az` is asked with.
    WorkItem { url: String, organization: String, project: String, number: u64 },
}

impl Ref {
    /// What it is known by: the key, or the address.
    pub fn key(&self) -> &str {
        match self {
            Ref::Issue(key) => key,
            other => other.url().unwrap_or_default(),
        }
    }

    /// The address, for everything but an issue key.
    pub fn url(&self) -> Option<&str> {
        match self {
            Ref::Issue(_) => None,
            Ref::GitHub { url, .. }
            | Ref::Azure { url, .. }
            | Ref::GitLab { url, .. }
            | Ref::GitHubIssue { url, .. }
            | Ref::GitLabIssue { url, .. }
            | Ref::WorkItem { url, .. } => Some(url),
        }
    }

    /// What it is, in words.
    pub fn noun(&self) -> &'static str {
        match self {
            Ref::Issue(_) | Ref::GitHubIssue { .. } | Ref::GitLabIssue { .. } => "Issue",
            Ref::GitHub { .. } | Ref::Azure { .. } => "Pull request",
            Ref::GitLab { .. } => "Merge request",
            Ref::WorkItem { .. } => "Work item",
        }
    }

    /// The program that reads it.
    pub fn cli(&self) -> &'static str {
        match self {
            Ref::GitHub { .. } | Ref::GitHubIssue { .. } => "gh",
            Ref::GitLab { .. } | Ref::GitLabIssue { .. } => "glab",
            Ref::Azure { .. } | Ref::WorkItem { .. } => "az",
            Ref::Issue(_) => "",
        }
    }

    /// How a row names it: `ABC-12`, `cli/cli#123`, `shop !45`, `g/p!5`.
    pub fn label(&self) -> String {
        let (name, number) = self.parts();
        format!("{name}{number}")
    }

    /// The label in two: the name, which a narrow row may cut short, and the number after it (`#123`, ` !45`), which it keeps,
    /// as the number is what tells two pull requests of one long repo apart. An issue's key is all name.
    pub fn parts(&self) -> (String, String) {
        match self {
            Ref::Issue(key) => (key.clone(), String::new()),
            Ref::GitHub { repo, number, .. } | Ref::GitHubIssue { repo, number, .. } => (repo.clone(), format!("#{number}")),
            Ref::Azure { repo, number, .. } => (repo.clone(), format!(" !{number}")),
            Ref::GitLab { path, number, .. } => (path.clone(), format!("!{number}")),
            Ref::GitLabIssue { path, number, .. } => (path.clone(), format!("#{number}")),
            Ref::WorkItem { number, .. } => ("Work item".to_owned(), format!(" {number}")),
        }
    }
}

/// An issue as the Issues plugin's `get` describes it.
#[derive(Clone, Debug, PartialEq)]
pub struct Issue {
    pub title: String,
    /// As the plugin writes it: `todo`, `in_progress`, `in_review`, `done`...
    pub status: String,
    /// Its type, with its priority when it has one: `bug`, `feature, high`.
    pub kind: String,
    pub priority: Option<String>,
    /// The parent's key and title.
    pub parent: Option<String>,
}

/// A pull request or merge request as `gh`, `glab` or `az` describes it.
#[derive(Clone, Debug, PartialEq)]
pub struct Pr {
    pub title: String,
    /// Open, Draft, Merged or Closed.
    pub state: &'static str,
    pub author: String,
    /// `head → base`.
    pub branch: String,
    /// Checks passed, failed and still running, where the forge says.
    pub checks: Option<(usize, usize, usize)>,
    /// Lines added and removed, where the forge says.
    pub lines: Option<(u64, u64)>,
    /// How many files it changes, where the forge says.
    pub files: Option<u64>,
    /// What the reviewers did, after the author's name: `1 approved, 1 asked for changes`, `waiting on 2 reviewers`,
    /// `merged by erin`.
    pub review: Option<String>,
    /// When it last changed, in ms since the epoch.
    pub updated: Option<f64>,
}

/// A GitHub or GitLab issue.
#[derive(Clone, Debug, PartialEq)]
pub struct Thread {
    pub title: String,
    /// Open, Closed, or Not planned for one GitHub closed as such.
    pub state: &'static str,
    pub author: String,
    pub assignee: Option<String>,
    pub comments: usize,
    pub labels: Vec<String>,
    pub updated: Option<f64>,
}

/// An Azure DevOps work item.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkItem {
    /// Its type: `Bug`, `Task`, `User Story`.
    pub kind: String,
    pub title: String,
    /// As the project names it: `New`, `Active`, `Resolved`, `Closed`.
    pub state: String,
    pub assignee: Option<String>,
    pub project: String,
    /// The last part of its iteration path (`Sprint 14`) and its area path (`My Project\Cart`).
    pub iteration: Option<String>,
    pub area: Option<String>,
    pub updated: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Detail {
    Loading,
    /// Read and found nothing: an issue key the Issues plugin doesn't know, which isn't listed, or an address its program
    /// couldn't read, which is listed without a card of facts.
    Missing,
    /// The program that reads it isn't signed in.
    SignedOut,
    Issue(Issue),
    Pr(Pr),
    Thread(Thread),
    WorkItem(WorkItem),
}

/// What a conversation named, as far as it was read, and what is known of each.
#[derive(Default)]
pub struct Refs {
    pub list: Vec<Ref>,
    pub details: HashMap<String, Detail>,
    seen: HashSet<String>,
    /// The first entry of the conversation not read yet.
    read: usize,
    /// How many entries there were, so a conversation that got shorter, rewound or cleared, is read again.
    len: usize,
}

impl Refs {
    /// Reads the entries of the session's conversation not read yet and says what they name that wasn't named before, to be
    /// looked up.
    pub fn scan(&mut self, session: &Session) -> Vec<Ref> {
        let entries = &session.conversation.entries;
        if entries.len() < self.len {
            *self = Refs { details: std::mem::take(&mut self.details), ..Refs::default() };
        }
        self.len = entries.len();
        let mut new = Vec::new();
        // An Issues call that hasn't answered yet is read again next time, for the key its answer names.
        let mut waiting = None;
        for (at, entry) in entries.iter().enumerate().skip(self.read.min(entries.len())) {
            let named = match session.row_of_entry(entry) {
                Some(Row::Message { said, .. } | Row::Reply(said)) => found_in(said),
                Some(Row::Call(tool)) if works_on_an_issue(&tool.name) => match &tool.output {
                    Some((answer, false)) => found_in(answer).into_iter().filter(|found| matches!(found, Ref::Issue(_))).take(1).collect(),
                    Some(_) => Vec::new(),
                    None => {
                        waiting.get_or_insert(at);
                        Vec::new()
                    }
                },
                _ => continue,
            };
            for found in named {
                if self.seen.insert(found.key().to_owned()) {
                    self.list.push(found.clone());
                    new.push(found);
                }
            }
        }
        self.read = waiting.unwrap_or(entries.len());
        new
    }

    /// What the panel lists, newest first: pull requests, and the issues the Issues plugin knows.
    pub fn shown(&self) -> Vec<(&Ref, Option<&Detail>)> {
        self.list
            .iter()
            .rev()
            .map(|found| (found, self.details.get(found.key())))
            .filter(|(found, detail)| !matches!(found, Ref::Issue(_)) || matches!(detail, Some(Detail::Issue(_))))
            .collect()
    }
}

/// Whether the tool `name` creates, changes or reads one issue in Issues, whose answer names it first: the issues the
/// chat works on are listed with the ones it names, though their keys may never be said.
fn works_on_an_issue(name: &str) -> bool {
    ["tasks__create", "tasks__update", "tasks__log", "tasks__get"].iter().any(|tool| name.ends_with(tool))
}

/// The pull requests, merge requests, issues, work items and issue keys `text` names, in order.
pub fn found_in(text: &str) -> Vec<Ref> {
    let mut found = Vec::new();
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        if text[at..].starts_with("https://") {
            let address = address_at(&text[at..]);
            found.extend(forge_ref(address));
            at += address.len();
            continue;
        }
        if bytes[at].is_ascii_uppercase() && (at == 0 || !bytes[at - 1].is_ascii_alphanumeric()) {
            let letters = bytes[at..].iter().take_while(|b| b.is_ascii_uppercase()).count();
            let digits = bytes.get(at + letters + 1..).map_or(0, |rest| rest.iter().take_while(|b| b.is_ascii_digit()).count());
            let end = at + letters + 1 + digits;
            let ends_word = bytes.get(end).is_none_or(|b| !b.is_ascii_alphanumeric());
            if (1..=3).contains(&letters) && bytes.get(at + letters) == Some(&b'-') && (1..=9).contains(&digits) && ends_word {
                found.push(Ref::Issue(text[at..end].to_owned()));
                at = end;
                continue;
            }
            at += letters;
            continue;
        }
        at += text[at..].chars().next().map_or(1, char::len_utf8);
    }
    found
}

/// The address `text` starts with: up to a space, a bracket, a quote or a comma, less a mark that ends a sentence. What
/// `found_in` reads, and what a link in your message covers.
pub fn address_at(text: &str) -> &str {
    let end = text.find(|c: char| c.is_whitespace() || "<>\"'`()[]{},".contains(c)).unwrap_or(text.len());
    text[..end].trim_end_matches(['.', ':', ';', '!', '?'])
}

/// What an address names, with nothing after its number but a fragment, a query or a further page of it (`/files`):
/// - GitHub: `https://github.com/<owner>/<repo>/pull/<n>` and `.../issues/<n>`;
/// - GitLab, any host: `https://<host>/<group>[/<subgroup>...]/<project>/-/merge_requests/<n>` and `.../-/issues/<n>`;
/// - Azure DevOps: `https://dev.azure.com/<org>/<project>/_git/<repo>/pullrequest/<n>`, and a work item,
///   `https://dev.azure.com/<org>/<project>/_workitems/edit/<n>` or `https://<org>.visualstudio.com/<project>/_workitems/edit/<n>`.
///
/// Its key is the address without the query or fragment, so a link in a message and what was scanned agree.
pub fn forge_ref(url: &str) -> Option<Ref> {
    let url = url.split(['#', '?']).next()?;
    let rest = url.strip_prefix("https://")?;
    let (host, path) = rest.split_once('/')?;
    let parts: Vec<&str> = path.split('/').collect();
    let number = |text: &str| text.parse::<u64>().ok().filter(|n| *n > 0);
    let named = |parts: &[&str]| parts.iter().all(|part| !part.is_empty());
    match host {
        "github.com" => {
            if let [owner, repo, kind @ ("pull" | "issues"), n, ..] = parts[..]
                && named(&[owner, repo])
                && let Some(number) = number(n)
            {
                let repo = format!("{owner}/{repo}");
                return Some(if kind == "pull" {
                    Ref::GitHub { url: format!("https://github.com/{repo}/pull/{number}"), repo, number }
                } else {
                    Ref::GitHubIssue { url: format!("https://github.com/{repo}/issues/{number}"), repo, number }
                });
            }
            None
        }
        "dev.azure.com" => {
            if let [org, project, "_git", repo, "pullrequest", n, ..] = parts[..]
                && named(&[org, project, repo])
                && let Some(number) = number(n)
            {
                let url = format!("https://dev.azure.com/{org}/{project}/_git/{repo}/pullrequest/{number}");
                return Some(Ref::Azure { url, org: org.to_owned(), project: decoded(project), repo: repo.to_owned(), number });
            }
            if let [org, project, "_workitems", "edit", n, ..] = parts[..]
                && named(&[org, project])
                && let Some(number) = number(n)
            {
                let url = format!("https://dev.azure.com/{org}/{project}/_workitems/edit/{number}");
                return Some(Ref::WorkItem { url, organization: format!("https://dev.azure.com/{org}"), project: decoded(project), number });
            }
            None
        }
        _ => {
            if host.strip_suffix(".visualstudio.com").is_some_and(|org| !org.is_empty() && !org.contains('.'))
                && let [project, "_workitems", "edit", n, ..] = parts[..]
                && named(&[project])
                && let Some(number) = number(n)
            {
                let url = format!("https://{host}/{project}/_workitems/edit/{number}");
                return Some(Ref::WorkItem { url, organization: format!("https://{host}"), project: decoded(project), number });
            }
            gitlab_ref(host, path)
        }
    }
}

/// The merge request or issue of a GitLab project at `host`, whose path to it has the `/-/` GitLab puts before them.
fn gitlab_ref(host: &str, path: &str) -> Option<Ref> {
    let (project, tail) = path.split_once("/-/")?;
    let segments: Vec<&str> = project.split('/').collect();
    if host.is_empty() || segments.len() < 2 || segments.iter().any(|segment| segment.is_empty()) {
        return None;
    }
    let tail: Vec<&str> = tail.split('/').collect();
    let [kind @ ("merge_requests" | "issues"), n, ..] = tail[..] else { return None };
    let number = n.parse::<u64>().ok().filter(|n| *n > 0)?;
    let (host, path) = (host.to_owned(), project.to_owned());
    Some(if kind == "merge_requests" {
        Ref::GitLab { url: format!("https://{host}/{path}/-/merge_requests/{number}"), host, path, number }
    } else {
        Ref::GitLabIssue { url: format!("https://{host}/{path}/-/issues/{number}"), host, path, number }
    })
}

/// `text` with its `%XX` escapes read, as a project named in an address has them (`My%20Project`).
fn decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let (mut out, mut at) = (Vec::new(), 0);
    while at < bytes.len() {
        let hex = bytes.get(at + 1..at + 3).and_then(|pair| std::str::from_utf8(pair).ok()).and_then(|pair| u8::from_str_radix(pair, 16).ok());
        match (bytes[at], hex) {
            (b'%', Some(byte)) => (out.push(byte), at += 3).1,
            (byte, _) => (out.push(byte), at += 1).1,
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The issue in what the Issues plugin's `get` answers: `ABC-12 [in_progress] (bug) Fix the build`, then lines such as
/// `Priority: High` and `Parent: ABC-3 [todo] (epic) Checkout`.
pub fn issue_of(text: &str) -> Option<Issue> {
    let mut lines = text.lines();
    let first = lines.next()?;
    let (_, rest) = first.split_once(" [")?;
    let (status, rest) = rest.split_once("] (")?;
    let (kind, title) = rest.split_once(") ")?;
    let mut issue = Issue { title: title.trim().to_owned(), status: status.to_owned(), kind: kind.to_owned(), priority: None, parent: None };
    for line in lines {
        if let Some(priority) = line.strip_prefix("Priority: ").filter(|priority| *priority != "No priority") {
            issue.priority = Some(priority.to_owned());
        }
        if let Some(parent) = line.strip_prefix("Parent: ") {
            let key = parent.split(' ').next().unwrap_or_default();
            let title = parent.split_once(") ").map_or("", |(_, title)| title);
            issue.parent = Some(format!("{key} {title}").trim().to_owned());
        }
    }
    Some(issue)
}

/// What the reviewers did, after the author's name. A merged one says who merged it.
fn review_phrase(merged_by: Option<&str>, approved: usize, changes: usize, waiting: usize) -> Option<String> {
    if let Some(by) = merged_by.filter(|by| !by.is_empty()) {
        return Some(format!("merged by {by}"));
    }
    let mut said = Vec::new();
    if approved > 0 {
        said.push(format!("{approved} approved"));
    }
    if changes > 0 {
        said.push(format!("{changes} asked for changes"));
    }
    if said.is_empty() && waiting > 0 {
        said.push(format!("waiting on {}", plural(waiting, "reviewer")));
    }
    (!said.is_empty()).then(|| said.join(", "))
}

/// When `iso` was, in ms since the epoch.
fn at(iso: &Value) -> Option<f64> {
    parse_time(iso.as_str()?)
}

/// The pull request `gh pr view --json` describes, with the fields `GH_FIELDS` asks for.
pub fn github_pr(pr: &Value) -> Option<Pr> {
    let title = pr["title"].as_str()?.to_owned();
    let state = match (pr["state"].as_str()?, pr["isDraft"] == true) {
        ("MERGED", _) => "Merged",
        ("CLOSED", _) => "Closed",
        (_, true) => "Draft",
        _ => "Open",
    };
    let checks = pr["statusCheckRollup"].as_array().filter(|checks| !checks.is_empty()).map(|checks| {
        let mut counts = (0, 0, 0);
        for check in checks {
            // A check run has a status and, once completed, a conclusion; a commit status has a state.
            let outcome = check["conclusion"].as_str().filter(|_| check["status"] == "COMPLETED").or(check["state"].as_str()).unwrap_or("PENDING");
            match outcome {
                "SUCCESS" | "NEUTRAL" | "SKIPPED" => counts.0 += 1,
                "FAILURE" | "ERROR" | "TIMED_OUT" | "CANCELLED" | "ACTION_REQUIRED" | "STARTUP_FAILURE" => counts.1 += 1,
                _ => counts.2 += 1,
            }
        }
        counts
    });
    let reviews = pr["latestReviews"].as_array().map_or(&[][..], Vec::as_slice);
    let decided = |verdict: &str| reviews.iter().filter(|review| review["state"] == verdict).count();
    let merged_by = (state == "Merged").then(|| pr["mergedBy"]["login"].as_str()).flatten();
    let waiting = pr["reviewRequests"].as_array().map_or(0, Vec::len);
    Some(Pr {
        title,
        state,
        author: pr["author"]["login"].as_str().unwrap_or_default().to_owned(),
        branch: format!("{} → {}", pr["headRefName"].as_str().unwrap_or_default(), pr["baseRefName"].as_str().unwrap_or_default()),
        checks,
        lines: pr["additions"].as_u64().zip(pr["deletions"].as_u64()),
        files: pr["changedFiles"].as_u64(),
        review: review_phrase(merged_by, decided("APPROVED"), decided("CHANGES_REQUESTED"), waiting),
        updated: at(&pr["updatedAt"]),
    })
}

/// What `gh pr view` is asked for.
pub const GH_FIELDS: &str = "title,state,isDraft,author,headRefName,baseRefName,additions,deletions,changedFiles,statusCheckRollup,updatedAt,mergedBy,latestReviews,reviewRequests";

/// What `gh issue view` is asked for.
pub const GH_ISSUE_FIELDS: &str = "title,state,stateReason,author,assignees,labels,comments,updatedAt";

/// The issue `gh issue view --json` describes, with the fields `GH_ISSUE_FIELDS` asks for.
pub fn github_issue(issue: &Value) -> Option<Thread> {
    let title = issue["title"].as_str()?.to_owned();
    let state = match (issue["state"].as_str()?, issue["stateReason"].as_str()) {
        ("CLOSED", Some("NOT_PLANNED")) => "Not planned",
        ("CLOSED", _) => "Closed",
        _ => "Open",
    };
    let names = |list: &Value, name: &str| -> Vec<String> { list.as_array().map_or_else(Vec::new, |list| list.iter().filter_map(|one| one[name].as_str()).map(str::to_owned).collect()) };
    Some(Thread {
        title,
        state,
        author: issue["author"]["login"].as_str().unwrap_or_default().to_owned(),
        assignee: names(&issue["assignees"], "login").into_iter().next(),
        comments: issue["comments"].as_array().map_or(0, Vec::len),
        labels: names(&issue["labels"], "name"),
        updated: at(&issue["updatedAt"]),
    })
}

/// The merge request GitLab's API describes (`projects/<path>/merge_requests/<n>`), with its approvals
/// (`.../approvals`) and the jobs of its head pipeline (`projects/<id>/pipelines/<id>/jobs`), which a failed read leaves null.
pub fn gitlab_mr(mr: &Value, approvals: &Value, jobs: &Value) -> Option<Pr> {
    let title = mr["title"].as_str()?.to_owned();
    let state = match (mr["state"].as_str()?, mr["draft"] == true || mr["work_in_progress"] == true) {
        ("merged", _) => "Merged",
        ("closed" | "locked", _) => "Closed",
        (_, true) => "Draft",
        _ => "Open",
    };
    let checks = jobs.as_array().map(|jobs| {
        let mut counts = (0, 0, 0);
        for job in jobs {
            // A manual job hasn't run and blocks nothing, and one allowed to fail passes.
            match (job["status"].as_str().unwrap_or_default(), job["allow_failure"] == true) {
                ("manual", _) => {}
                ("success" | "skipped", _) | ("failed", true) => counts.0 += 1,
                ("failed" | "canceled", false) => counts.1 += 1,
                _ => counts.2 += 1,
            }
        }
        counts
    });
    let user = |who: &Value| who["username"].as_str().or(who["name"].as_str()).map(str::to_owned);
    let approvers: Vec<String> = approvals["approved_by"].as_array().map_or_else(Vec::new, |list| list.iter().filter_map(|one| user(&one["user"])).collect());
    let waiting = mr["reviewers"].as_array().map_or(0, |list| list.iter().filter_map(user).filter(|who| !approvers.contains(who)).count());
    let merged_by = (state == "Merged").then(|| user(&mr["merged_by"])).flatten();
    Some(Pr {
        title,
        state,
        author: user(&mr["author"]).unwrap_or_default(),
        branch: format!("{} → {}", mr["source_branch"].as_str().unwrap_or_default(), mr["target_branch"].as_str().unwrap_or_default()),
        checks: checks.filter(|(passed, failed, running)| passed + failed + running > 0),
        lines: None,
        // A count of "1000+" when there are more.
        files: mr["changes_count"].as_str().and_then(|count| count.trim_end_matches('+').parse().ok()),
        review: review_phrase(merged_by.as_deref(), approvers.len(), 0, waiting),
        updated: at(&mr["updated_at"]),
    })
}

/// The issue GitLab's API describes (`projects/<path>/issues/<n>`).
pub fn gitlab_issue(issue: &Value) -> Option<Thread> {
    let title = issue["title"].as_str()?.to_owned();
    let user = |who: &Value| who["username"].as_str().or(who["name"].as_str()).map(str::to_owned);
    Some(Thread {
        title,
        state: if issue["state"] == "closed" { "Closed" } else { "Open" },
        author: user(&issue["author"]).unwrap_or_default(),
        assignee: issue["assignees"].as_array().and_then(|list| list.iter().find_map(user)),
        comments: issue["user_notes_count"].as_u64().unwrap_or(0) as usize,
        labels: issue["labels"].as_array().map_or_else(Vec::new, |list| list.iter().filter_map(|label| label.as_str()).map(str::to_owned).collect()),
        updated: at(&issue["updated_at"]),
    })
}

/// The pull request `az repos pr show` describes. Reviewer votes: 10 approved, 5 approved with suggestions, 0 none yet,
/// -5 waiting for the author, -10 rejected. A reviewer that is a group isn't counted.
pub fn azure_pr(pr: &Value) -> Option<Pr> {
    let title = pr["title"].as_str()?.to_owned();
    let status = pr["status"].as_str()?;
    let state = match (status, pr["isDraft"] == true) {
        ("completed", _) => "Merged",
        ("abandoned", _) => "Closed",
        (_, true) => "Draft",
        _ => "Open",
    };
    let short = |name: &str| pr[name].as_str().unwrap_or_default().trim_start_matches("refs/heads/").to_owned();
    let votes: Vec<i64> = pr["reviewers"].as_array().map_or_else(Vec::new, |reviewers| reviewers.iter().filter(|r| r["isContainer"] != true).filter_map(|r| r["vote"].as_i64()).collect());
    let count = |keep: &dyn Fn(i64) -> bool| votes.iter().filter(|vote| keep(**vote)).count();
    let merged_by = (state == "Merged").then(|| pr["closedBy"]["displayName"].as_str()).flatten();
    Some(Pr {
        title,
        state,
        author: pr["createdBy"]["displayName"].as_str().unwrap_or_default().to_owned(),
        branch: format!("{} → {}", short("sourceRefName"), short("targetRefName")),
        checks: None,
        lines: None,
        files: None,
        review: review_phrase(merged_by, count(&|vote| vote > 0), count(&|vote| vote < 0), count(&|vote| vote == 0)),
        updated: at(&pr["closedDate"]).filter(|_| status != "active").or_else(|| at(&pr["creationDate"])),
    })
}

/// The work item `az boards work-item show` describes: its fields are `System.*`.
pub fn work_item(item: &Value) -> Option<WorkItem> {
    let fields = &item["fields"];
    let text = |name: &str| fields[name].as_str().filter(|text| !text.is_empty()).map(str::to_owned);
    // A person is an object with a display name, or in an older API a string.
    let person = |name: &str| fields[name]["displayName"].as_str().or(fields[name].as_str()).filter(|who| !who.is_empty()).map(str::to_owned);
    Some(WorkItem {
        kind: text("System.WorkItemType")?,
        title: text("System.Title")?,
        state: text("System.State").unwrap_or_default(),
        assignee: person("System.AssignedTo"),
        project: text("System.TeamProject").unwrap_or_default(),
        iteration: text("System.IterationPath").and_then(|path| path.rsplit('\\').next().map(str::to_owned)),
        area: text("System.AreaPath"),
        updated: at(&fields["System.ChangedDate"]),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use crate::session::Item;

    #[test]
    fn issue_keys_and_pull_request_addresses_are_found_in_order_and_nothing_else_is() {
        let said = "Fixed ABC-12 and (ABC-7). See https://github.com/cli/cli/pull/15094/files, and \
            https://dev.azure.com/Org/Shop/_git/web/pullrequest/6762. Not UTF8, ABCD-1, A-1234567890, ABC-12a or xABC-3.";
        let found = found_in(said);
        assert_eq!(found.iter().map(Ref::label).collect::<Vec<_>>(), ["ABC-12", "ABC-7", "cli/cli#15094", "web !6762"]);
        assert_eq!(found[2].key(), "https://github.com/cli/cli/pull/15094");
        assert!(found_in("https://github.com/o/r/issues/x https://github.com/o/r/pull/x").is_empty());
    }

    #[test]
    fn each_forge_address_is_a_ref_with_its_address_without_the_query_as_its_key() {
        let said = "MR (https://gitlab.example.com/grp/sub/p/-/merge_requests/5/diffs?tab=1), issue https://gitlab.example.com/g/p/-/issues/34. \
            GitHub issue https://github.com/o/r/issues/12#issuecomment-1, item https://dev.azure.com/org/My%20Project/_workitems/edit/1234, \
            and https://acme.visualstudio.com/My%20Project/_workitems/edit/77?fullScreen=true.";
        let found = found_in(said);
        assert_eq!(
            found.iter().map(|found| found.key().to_owned()).collect::<Vec<_>>(),
            [
                "https://gitlab.example.com/grp/sub/p/-/merge_requests/5",
                "https://gitlab.example.com/g/p/-/issues/34",
                "https://github.com/o/r/issues/12",
                "https://dev.azure.com/org/My%20Project/_workitems/edit/1234",
                "https://acme.visualstudio.com/My%20Project/_workitems/edit/77",
            ]
        );
        assert_eq!(found.iter().map(Ref::label).collect::<Vec<_>>(), ["grp/sub/p!5", "g/p#34", "o/r#12", "Work item 1234", "Work item 77"]);
        let Ref::WorkItem { organization, project, .. } = &found[4] else { panic!("{:?}", found[4]) };
        assert_eq!((organization.as_str(), project.as_str()), ("https://acme.visualstudio.com", "My Project"));
        // The `/-/` marks GitLab: without it, or without a group, it isn't one.
        assert!(found_in("https://example.com/g/p/merge_requests/5 https://example.com/p/-/issues/3 https://example.com/g/p/-/pipelines/3").is_empty());
    }

    #[test]
    fn each_is_named_once_newest_first_and_an_unknown_issue_key_isnt_listed() {
        let tool = |output: Option<&str>| {
            Item::Tool(crate::session::Tool {
                id: "t".into(),
                name: "Bash".into(),
                summary: String::new(),
                output: output.map(|output| (output.to_owned(), false)),
                detail: crate::session::Detail::Plain,
                input: Default::default(),
                images: Vec::new(),
            })
        };
        let mut session = Session::default();
        session.set_rows(vec![Item::User("Look at ABC-1 and UTF-8".into()), tool(Some("https://github.com/cli/cli/pull/15094"))]);
        let mut refs = Refs::default();
        // What a command printed, like a look at another project's pull request, isn't what the chat is about.
        assert_eq!(refs.scan(&session).iter().map(Ref::label).collect::<Vec<_>>(), ["ABC-1", "UTF-8"]);
        session.push_row(Item::Text("Opened https://github.com/o/r/pull/3 for ABC-1".into()));
        assert_eq!(refs.scan(&session).iter().map(Ref::label).collect::<Vec<_>>(), ["o/r#3"]);
        refs.details.insert("ABC-1".into(), Detail::Issue(issue_of("ABC-1 [todo] (bug) Fix it").unwrap()));
        refs.details.insert("UTF-8".into(), Detail::Missing);
        assert_eq!(refs.shown().iter().map(|(found, _)| found.label()).collect::<Vec<_>>(), ["o/r#3", "ABC-1"]);
        // A conversation that got shorter is read again.
        session.cut(1);
        assert_eq!(refs.scan(&session).iter().map(Ref::label).collect::<Vec<_>>(), ["ABC-1", "UTF-8"]);
    }

    #[test]
    fn an_issue_the_chat_creates_or_changes_through_issues_is_listed_once_it_answers() {
        let call = |name: &str, answer: Option<(&str, bool)>| {
            Item::Tool(crate::session::Tool {
                id: name.into(),
                name: name.into(),
                summary: String::new(),
                output: answer.map(|(said, failed)| (said.to_owned(), failed)),
                detail: crate::session::Detail::Plain,
                input: Default::default(),
                images: Vec::new(),
            })
        };
        let mut session = Session::default();
        session.set_rows(vec![call("mcp__wings__tasks__create", None), call("mcp__wings__tasks__list", Some(("ABC-1 [todo] (task) One\nABC-2 [done] (task) Two", false)))]);
        let mut refs = Refs::default();
        // A list names every issue, and a create that hasn't answered names none yet.
        assert!(refs.scan(&session).is_empty());
        session.replace_row(0, call("mcp__wings__tasks__create", Some(("Created ABC-9 in shop. Log progress with log.", false))));
        session.items.push(call("mcp__wings__tasks__update", Some(("Updated ABC-4: Fix it, see ABC-5 [done].", false))));
        session.push_row(call("mcp__wings__tasks__log", Some(("No issue ABC-6 in shop.", true))));
        assert_eq!(refs.scan(&session).iter().map(Ref::label).collect::<Vec<_>>(), ["ABC-9", "ABC-4"]);
    }

    #[test]
    fn an_issue_reads_from_what_the_issues_plugin_says_of_it() {
        let said = "ABC-31 [in_review] (bug) Load a long session\nPriority: High\ncreated 2026-11-19T11:01Z\n\nParent: ABC-20 [in_progress] (epic) Chat view\nRelated:";
        let issue = issue_of(said).unwrap();
        assert_eq!((issue.title.as_str(), issue.status.as_str(), issue.kind.as_str()), ("Load a long session", "in_review", "bug"));
        assert_eq!((issue.priority.as_deref(), issue.parent.as_deref()), (Some("High"), Some("ABC-20 Chat view")));
        assert_eq!(issue_of("No issue ABC-9 in wings. Use list to see the keys."), None);
    }

    #[test]
    fn a_pull_request_reads_from_what_gh_and_az_print() {
        let gh = json!({ "title": "docs: note", "state": "OPEN", "isDraft": false, "author": { "login": "alice" }, "headRefName": "fix", "baseRefName": "trunk",
            "additions": 4, "deletions": 1, "changedFiles": 2, "updatedAt": "2026-12-01T10:00:00Z",
            "latestReviews": [{ "author": { "login": "bob" }, "state": "APPROVED" }, { "author": { "login": "carol" }, "state": "CHANGES_REQUESTED" }, { "author": { "login": "dan" }, "state": "COMMENTED" }],
            "reviewRequests": [{ "login": "erin" }],
            "statusCheckRollup": [
                { "__typename": "CheckRun", "status": "COMPLETED", "conclusion": "SUCCESS" },
                { "__typename": "CheckRun", "status": "COMPLETED", "conclusion": "FAILURE" },
                { "__typename": "CheckRun", "status": "IN_PROGRESS", "conclusion": "" },
                { "__typename": "StatusContext", "state": "SUCCESS" }] });
        let pr = github_pr(&gh).unwrap();
        assert_eq!((pr.state, pr.branch.as_str(), pr.checks, pr.lines, pr.files), ("Open", "fix → trunk", Some((2, 1, 1)), Some((4, 1)), Some(2)));
        assert_eq!((pr.review.as_deref(), pr.updated), (Some("1 approved, 1 asked for changes"), parse_time("2026-12-01T10:00:00Z")));
        let merged = github_pr(&json!({ "title": "x", "state": "MERGED", "mergedBy": { "login": "erin" }, "latestReviews": [{ "state": "APPROVED" }] })).unwrap();
        assert_eq!((merged.state, merged.review.as_deref()), ("Merged", Some("merged by erin")));
        let waiting = github_pr(&json!({ "title": "x", "state": "OPEN", "reviewRequests": [{ "login": "a" }, { "name": "team" }] })).unwrap();
        assert_eq!(waiting.review.as_deref(), Some("waiting on 2 reviewers"));

        let az = json!({ "title": "Checkout", "status": "active", "isDraft": true, "createdBy": { "displayName": "Ana" }, "creationDate": "2026-12-01T08:00:00.0000000Z",
            "sourceRefName": "refs/heads/feature/pay", "targetRefName": "refs/heads/main",
            "reviewers": [{ "vote": -5 }, { "vote": 10 }, { "vote": 0 }, { "vote": 0, "isContainer": true }] });
        let pr = azure_pr(&az).unwrap();
        assert_eq!((pr.state, pr.author.as_str(), pr.branch.as_str()), ("Draft", "Ana", "feature/pay → main"));
        assert_eq!(pr.review.as_deref(), Some("1 approved, 1 asked for changes"));
        assert_eq!(azure_pr(&json!({ "title": "x", "status": "completed", "closedBy": { "displayName": "Bo" } })).unwrap().review.as_deref(), Some("merged by Bo"));
        assert_eq!(azure_pr(&json!({ "title": "x", "status": "abandoned" })).unwrap().state, "Closed");
    }

    #[test]
    fn a_merge_request_reads_from_gitlabs_api_with_its_approvals_and_jobs() {
        let mr = json!({ "title": "Add y", "state": "opened", "draft": false, "author": { "username": "alice" }, "source_branch": "api/y", "target_branch": "main",
            "updated_at": "2026-12-01T10:00:00Z", "changes_count": "7", "reviewers": [{ "username": "bob" }, { "username": "carol" }] });
        let approvals = json!({ "approved_by": [{ "user": { "username": "bob" } }] });
        let jobs = json!([{ "status": "success" }, { "status": "failed" }, { "status": "failed", "allow_failure": true }, { "status": "manual" }, { "status": "running" }, { "status": "pending" }]);
        let pr = gitlab_mr(&mr, &approvals, &jobs).unwrap();
        assert_eq!((pr.state, pr.author.as_str(), pr.branch.as_str(), pr.checks, pr.files, pr.lines), ("Open", "alice", "api/y → main", Some((2, 1, 2)), Some(7), None));
        assert_eq!(pr.review.as_deref(), Some("1 approved"));
        let merged = gitlab_mr(&json!({ "title": "x", "state": "merged", "merged_by": { "username": "erin" } }), &Value::Null, &Value::Null).unwrap();
        assert_eq!((merged.state, merged.review.as_deref(), merged.checks), ("Merged", Some("merged by erin"), None));
        assert_eq!(gitlab_mr(&json!({ "title": "x", "state": "opened", "draft": true, "reviewers": [{ "username": "bob" }] }), &Value::Null, &json!([])).unwrap().review.as_deref(), Some("waiting on 1 reviewer"));
        assert_eq!(gitlab_mr(&json!({ "title": "x", "state": "closed" }), &Value::Null, &Value::Null).unwrap().state, "Closed");
    }

    #[test]
    fn an_issue_reads_from_what_gh_and_gitlab_print() {
        let gh = json!({ "title": "Total is wrong", "state": "CLOSED", "stateReason": "NOT_PLANNED", "author": { "login": "dave" }, "assignees": [{ "login": "erin" }],
            "labels": [{ "name": "bug" }, { "name": "cart" }], "comments": [{ "body": "a" }, { "body": "b" }, { "body": "c" }], "updatedAt": "2026-12-01T10:00:00Z" });
        let issue = github_issue(&gh).unwrap();
        assert_eq!((issue.state, issue.author.as_str(), issue.assignee.as_deref(), issue.comments, issue.labels.as_slice()), ("Not planned", "dave", Some("erin"), 3, &["bug".to_owned(), "cart".to_owned()][..]));
        assert_eq!(github_issue(&json!({ "title": "x", "state": "CLOSED", "stateReason": "COMPLETED" })).unwrap().state, "Closed");
        assert_eq!(github_issue(&json!({ "title": "x", "state": "OPEN", "stateReason": "" })).unwrap().state, "Open");
        let gl = json!({ "title": "Total", "state": "opened", "author": { "username": "dave" }, "assignees": [], "labels": ["bug"], "user_notes_count": 2, "updated_at": "2026-12-01T10:00:00Z" });
        let issue = gitlab_issue(&gl).unwrap();
        assert_eq!((issue.state, issue.assignee, issue.comments, issue.labels), ("Open", None, 2, vec!["bug".to_owned()]));
        assert_eq!(gitlab_issue(&json!({ "title": "x", "state": "closed" })).unwrap().state, "Closed");
    }

    #[test]
    fn a_work_item_reads_from_what_az_boards_prints() {
        let item = json!({ "id": 1234, "fields": { "System.WorkItemType": "Bug", "System.Title": "Old total", "System.State": "Active", "System.TeamProject": "My Project",
            "System.AssignedTo": { "displayName": "frank", "uniqueName": "f@example.com" }, "System.IterationPath": "My Project\\Sprint 14", "System.AreaPath": "My Project\\Cart",
            "System.ChangedDate": "2026-12-01T10:00:00Z" } });
        let item = work_item(&item).unwrap();
        assert_eq!((item.kind.as_str(), item.state.as_str(), item.assignee.as_deref(), item.iteration.as_deref(), item.area.as_deref()), ("Bug", "Active", Some("frank"), Some("Sprint 14"), Some("My Project\\Cart")));
        assert_eq!(work_item(&json!({ "fields": { "System.Title": "x" } })), None);
    }
}

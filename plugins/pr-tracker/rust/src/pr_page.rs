//! The PR tab: one pull request with its status, description and review threads. The tab loads them itself, through the
//! forges, and asks main for what only main can do: the diff viewer that takes replies, Send to agent, one commit's
//! changes, marking the PR read and the host's sign-in. Its status is told to main, so a pane's badge on the PR stays
//! fresh without a second load.

use crate::{
    args::read_args,
    forge::ForgeError,
    forges::{self, Can},
    ipc, pictures, problem,
    problem::Problem,
    remote::remote_of_args,
    types::{Comment, Failing, FailureDetail, Link, Overview, PrArgs, Push, Run, RunRef, RunStep, SnippetLine, Status},
    ui::{pr_view, pulls_list, run_view},
};
use serde_json::{Value, json};
use std::{cell::RefCell, collections::HashMap, rc::Rc};
use wings_plugin::{
    host, messages, poll,
    task::{SingleFlight, join, spawn},
};

/// A tab refreshes what it shows this often while Wings is in front.
const REFETCH_MS: u32 = 120_000;

/// How many PRs' last loads are kept, which a tab shows at once when it opens one of them again while it reads it afresh.
const SAVED: usize = 20;

/// The keys of the kept loads, the newest first.
const SAVED_ORDER: &str = "pr-order";

/// What the tab holds of a code thread's lines: being read, or read (none where they can't be had).
#[derive(Clone, PartialEq, Debug)]
pub enum Snip {
    Loading,
    Done(Option<Vec<SnippetLine>>),
}

pub struct Page {
    pub args: Option<PrArgs>,
    link: Option<Link>,
    pub overview: Option<Overview>,
    pub comments: Option<Vec<Comment>>,
    pub pushes: Vec<Push>,
    pub can: Can,
    /// What the overview, the conversation and the pushes each failed with, in that order.
    errors: [Option<String>; 3],
    pub problem: Option<Problem>,
    pub problem_busy: bool,
    pub notice: Option<String>,
    /// Which toolbar button waits on main: `diff` or `agent`.
    pub busy: Option<&'static str>,
    /// A code thread's lines, by the thread's first comment and whether they are the latest code.
    pub snippets: HashMap<(i64, bool), Snip>,
    /// Goes back to the project's list, when the PR was picked from it in this tab.
    pub back: Option<Rc<dyn Fn()>>,
    /// Whether the tab is the project picker, which a tab opened with no PR starts as.
    pub picking: bool,
    /// Whether the overview, the conversation and the pushes have each answered once. A code thread's lines are read
    /// at its push's commits, so none is read before: read too soon, a thread's code never came.
    pub loaded: bool,
    /// When the last load started, in ms since the epoch.
    read_at: f64,
    /// Whether a load runs now, which the toolbar shows in Refresh's place.
    pub reading: bool,
}

/// A PR's last load, as it is kept.
#[derive(serde::Deserialize)]
struct Saved {
    overview: Overview,
    comments: Vec<Comment>,
    pushes: Vec<Push>,
}

thread_local! {
    static PAGE: RefCell<Page> = RefCell::new(empty());
    static LOAD: SingleFlight = SingleFlight::new(load_all);
}

pub fn with<T>(change: impl FnOnce(&mut Page) -> T) -> T {
    PAGE.with(|page| change(&mut page.borrow_mut()))
}

pub fn read<T>(read: impl FnOnce(&Page) -> T) -> T {
    PAGE.with(|page| read(&page.borrow()))
}

impl Page {
    /// The first thing that failed, which shows over the PR or in place of it.
    pub fn error(&self) -> Option<&str> {
        self.errors.iter().flatten().next().map(String::as_str)
    }
}

// ---------- loading ----------

async fn link() -> Result<Link, ForgeError> {
    if let Some(link) = read(|p| p.link.clone()) {
        return Ok(link);
    }
    let args = read(|p| p.args.clone()).ok_or_else(|| ForgeError::from("No pull request".to_owned()))?;
    let link = forges::tab_link(&args).await?;
    with(|p| p.link = Some(link.clone()));
    Ok(link)
}

/// What a failed load shows: a host that needs signing in, a token or a CLI gets a short message and its button.
async fn explain(error: &ForgeError) -> Option<Problem> {
    let args = read(|p| p.args.clone())?;
    let remote = remote_of_args(&args).await?;
    problem::shown(&remote, error)
}

async fn load_overview() {
    let result = match link().await {
        Ok(link) => forges::overview(&link).await,
        Err(error) => Err(error),
    };
    match result {
        Ok(overview) => {
            let (url, cwd) = read(|p| p.args.as_ref().map(|a| (a.url.clone(), a.cwd.clone()))).unwrap_or_default();
            let mut told = overview.status.clone();
            told.items = None;
            messages::send(ipc::PR_STATUS, &json!({ "url": url, "cwd": cwd, "status": told }));
            with(|p| {
                p.errors[0] = None;
                p.problem = None;
                p.overview = Some(overview);
            });
            if let Some(status) = status() {
                run_view::status_loaded(&status);
            }
            ensure_snippets();
            ensure_pictures();
        }
        Err(error) => {
            let shown = explain(&error).await;
            with(|p| {
                p.problem = shown;
                p.errors[0] = Some(error.to_string());
            });
        }
    }
}

async fn load_comments() {
    let result = match link().await {
        Ok(link) => forges::comments(&link).await,
        Err(error) => Err(error),
    };
    match result {
        Ok(comments) => {
            with(|p| {
                p.errors[1] = None;
                p.comments = Some(comments);
            });
            ensure_snippets();
            ensure_pictures();
        }
        Err(error) => {
            let hidden = explain(&error).await.is_some();
            with(|p| {
                p.errors[1] = (!hidden).then(|| error.to_string());
                if hidden {
                    p.comments = Some(Vec::new());
                }
            });
        }
    }
}

async fn load_pushes() {
    let result = match link().await {
        Ok(link) => forges::pushes(&link).await,
        Err(error) => Err(error),
    };
    match result {
        Ok(pushes) => with(|p| {
            p.errors[2] = None;
            p.pushes = pushes;
        }),
        Err(error) => {
            let hidden = explain(&error).await.is_some();
            with(|p| p.errors[2] = (!hidden).then(|| error.to_string()));
        }
    }
}

/// The overview, the conversation and the pushes, at once.
async fn load_all() {
    with(|p| {
        p.read_at = host::now();
        p.reading = true;
    });
    join(load_overview(), join(load_comments(), load_pushes())).await;
    with(|p| {
        p.loaded = true;
        p.reading = false;
    });
    keep_load();
    ensure_snippets();
    ensure_pictures();
}

/// What the tab's timer does: reads again, unless a read started in the last half of its period. A tab opened before
/// it shows gets focus a moment later, and that first focus ticks: it read its PR twice.
fn on_timer() {
    if read(|p| p.args.is_some() && !p.picking && host::now() - p.read_at >= f64::from(REFETCH_MS / 2)) {
        refresh();
    }
}

// ---------- the PRs' last loads ----------

/// Where a PR's last load is kept: by its repository and number, which every way of opening it gives, hashed to fit a key.
fn saved_key(args: &PrArgs) -> String {
    let repo = args.remote.as_ref().map(forges::repo_key).filter(|key| !key.is_empty()).unwrap_or_else(|| args.repo.clone());
    // FNV-1a, which gives the same key on every build.
    let hash = format!("{repo}#{}", args.number).bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3));
    format!("pr:{hash:016x}")
}

/// The PR's last load, which a whole load that nothing failed in keeps.
fn kept_of(p: &Page) -> Option<(String, Value)> {
    let (args, overview, comments) = (p.args.as_ref()?, p.overview.as_ref()?, p.comments.as_ref()?);
    if p.error().is_some() || p.problem.is_some() {
        return None;
    }
    Some((saved_key(args), json!({ "overview": overview, "comments": comments, "pushes": p.pushes })))
}

/// The newest first, and the keys that fell off the end.
fn order_with(mut order: Vec<String>, key: &str) -> (Vec<String>, Vec<String>) {
    order.retain(|kept| kept != key);
    order.insert(0, key.to_owned());
    let gone = order.split_off(order.len().min(SAVED));
    (order, gone)
}

/// Keeps the PR's load, and forgets the oldest past `SAVED`.
// debt: two tabs keeping at once can each write the order without the other's key; that load stays until its PR is kept again.
fn keep_load() {
    let Some((key, saved)) = read(kept_of) else { return };
    // A load over the 1 MB a value may be is kept nowhere.
    if host::storage::set(&key, &saved).is_err() {
        return;
    }
    let order: Vec<String> = serde_json::from_value(host::storage::get(SAVED_ORDER).unwrap_or_default()).unwrap_or_default();
    let (order, gone) = order_with(order, &key);
    for key in gone {
        drop(host::storage::delete(&key));
    }
    drop(host::storage::set(SAVED_ORDER, &json!(order)));
}

/// What the tab shows while it reads the PR afresh: its last load, when one is kept.
fn restore(p: &mut Page, saved: Value) {
    if let Ok(saved) = serde_json::from_value::<Saved>(saved) {
        p.overview = Some(saved.overview);
        p.comments = Some(saved.comments);
        p.pushes = saved.pushes;
    }
}

/// Loads again, once at a time: a call while one runs makes it go once more when it is done.
pub fn refresh() {
    spawn(LOAD.with(SingleFlight::call));
}

// ---------- what a thread's code needs ----------

/// Reads the lines of each code thread that shows, which the comment doesn't carry: one read per thread and view.
/// Called when the conversation, the pushes or what a card shows changes, never from drawing.
pub fn ensure_snippets() {
    let wanted: Vec<(Comment, bool)> = read(|p| {
        if !p.can.snippet || !p.loaded {
            return Vec::new();
        }
        pr_view::wanted_snippets(p).into_iter().filter(|(c, now)| !p.snippets.contains_key(&(c.id, *now))).collect()
    });
    for (root, now) in wanted {
        with(|p| p.snippets.insert((root.id, now), Snip::Loading));
        spawn(async move {
            let (head, pushes) = read(|p| (p.overview.as_ref().and_then(|o| o.status.head_commit.clone()), p.pushes.clone()));
            let lines = match link().await {
                Ok(link) => forges::snippet(&link, &root, &pushes, head.as_deref(), now).await.unwrap_or(None),
                Err(_) => None,
            };
            with(|p| p.snippets.insert((root.id, now), Snip::Done(lines)));
        });
    }
}

/// Starts fetching the pictures in the description and the comments, which show in place of their alt text when kept.
fn ensure_pictures() {
    let texts: Vec<String> = read(|p| p.overview.iter().map(|o| o.body.clone()).chain(p.comments.iter().flatten().map(|c| c.body.clone())).collect());
    pictures::ensure_for(texts.iter().map(String::as_str));
}

/// Reads a thread's lines again after a read that found none.
pub fn retry_snippet(id: i64, now: bool) {
    with(|p| p.snippets.remove(&(id, now)));
    ensure_snippets();
}

// ---------- what only main can do ----------

fn ask_main(op: &str, extra: Value) -> impl std::future::Future<Output = Result<Value, String>> {
    let args = read(|p| p.args.clone());
    let mut payload = json!({ "op": op, "args": args });
    if let (Some(payload), Some(extra)) = (payload.as_object_mut(), extra.as_object()) {
        payload.extend(extra.clone());
    }
    messages::ask(ipc::PR, payload)
}

/// Opens the diff viewer, or sends the PR's diff to the agent on its branch (`agent`), at a thread's lines when given.
pub fn run(op: &'static str, focus: Option<Value>) {
    with(|p| {
        p.busy = Some(op);
        p.notice = None;
    });
    spawn(async move {
        let result = ask_main(op, json!({ "focus": focus })).await;
        with(|p| {
            p.busy = None;
            p.notice = result.err();
        });
    });
}

/// Opens one commit's changes in the diff viewer.
pub fn open_commit(sha: String, message: String) {
    with(|p| p.notice = None);
    spawn(async move {
        let result = ask_main("commit", json!({ "commit": { "sha": sha, "message": message } })).await;
        with(|p| p.notice = result.err());
    });
}

/// The problem's button: what the pane badge's Sign in, Add token or Install does for this project's host. A sign-in
/// waits for the browser for up to 5 minutes.
pub fn fix_problem() {
    let Some(path) = read(|p| p.args.as_ref().map(|a| a.cwd.clone())) else { return };
    with(|p| {
        p.problem_busy = true;
        p.notice = None;
    });
    spawn(async move {
        let result = messages::ask(ipc::PULLS_ACTION, json!({ "path": path })).await;
        with(|p| {
            p.problem_busy = false;
            p.notice = result.err();
        });
    });
}

// ---------- what the tab does itself ----------

/// Posts a reply to a thread, which then shows in the conversation.
pub async fn reply(root: Comment, body: String) -> Result<(), String> {
    let link = link().await.map_err(|e| e.to_string())?;
    let reply = forges::reply(&link, &root, &body).await.map_err(|e| e.to_string())?;
    with(|p| p.comments.get_or_insert_with(Vec::new).push(reply));
    Ok(())
}

/// Approves as you at the head commit the tab showed, or votes (Azure DevOps), then reads the PR again.
pub async fn approve(sha: String) -> Result<(), String> {
    let link = link().await.map_err(|e| e.to_string())?;
    forges::approve(&link, &sha).await.map_err(|e| e.to_string())?;
    load_overview().await;
    Ok(())
}

pub async fn vote(vote: String) -> Result<(), String> {
    let link = link().await.map_err(|e| e.to_string())?;
    forges::vote(&link, &vote).await.map_err(|e| e.to_string())?;
    load_overview().await;
    Ok(())
}

/// Why one failed check failed.
pub async fn load_failure(failing: Failing) -> Result<Vec<FailureDetail>, String> {
    let link = link().await.map_err(|e| e.to_string())?;
    forges::failure(&link, &failing).await.map_err(|e| e.to_string())
}

/// A check's run: its jobs and steps.
pub async fn load_run(run: RunRef) -> Result<Run, String> {
    let link = link().await.map_err(|e| e.to_string())?;
    forges::run(&link, &run).await.map_err(|e| e.to_string())
}

/// One step's log, as the CI wrote it.
pub async fn load_run_log(run: RunRef, step: RunStep) -> Result<Vec<String>, String> {
    let link = link().await.map_err(|e| e.to_string())?;
    forges::run_log(&link, &run, &step).await.map_err(|e| e.to_string())
}

/// The status the tab shows, which the checks view and the run view read.
pub fn status() -> Option<Status> {
    read(|p| p.overview.as_ref().map(|o| o.status.clone()))
}

// ---------- the page ----------

fn open_pr(args: PrArgs, back: Option<Rc<dyn Fn()>>) {
    let saved = host::storage::get(&saved_key(&args)).unwrap_or_default();
    with(|p| {
        *p = Page { can: forges::can(args.provider), args: Some(args), back, ..empty() };
        restore(p, saved);
    });
    pr_view::reset();
    run_view::reset();
    // Opening the tab marks the PR read, and tells main which project it came from.
    let seen = ask_main("seen", Value::Null);
    spawn(async move {
        drop(seen.await);
    });
    refresh();
}

pub(crate) fn empty() -> Page {
    Page {
        args: None, link: None, overview: None, comments: None, pushes: Vec::new(), can: Can { approve: false, vote: false, snippet: false, run: false },
        errors: [None, None, None], problem: None, problem_busy: false, notice: None, busy: None, snippets: HashMap::new(), back: None, picking: false,
        loaded: false, read_at: f64::NEG_INFINITY, reading: false,
    }
}

/// Goes back to the project's list.
fn show_picker() {
    with(|p| *p = Page { picking: true, ..empty() });
}

fn view() -> Vec<wings_plugin::ui::Node> {
    if read(|p| p.picking) {
        return pulls_list::picker_view();
    }
    read(pr_view::build)
}

#[cfg_attr(not(test), unsafe(no_mangle))]
pub fn start() {
    wings_plugin::run_filled(view);
    wings_plugin::markdown::set_image_hook(pictures::hook);
    messages::hear(ipc::REFRESH, |_| {
        with(|p| p.link = None);
        if read(|p| p.args.is_some()) {
            refresh();
        }
    });
    poll::while_focused(REFETCH_MS, false, on_timer);
    match host::view_args().as_ref().and_then(read_args) {
        Some(args) => open_pr(args, None),
        // A tab opened with no pull request lists the project's open ones; picking one opens it here, so the tab stays one tab.
        None => {
            show_picker();
            pulls_list::start_picker(|picked| {
                let back: Rc<dyn Fn()> = Rc::new(|| {
                    show_picker();
                    pr_view::reset();
                });
                open_pr(picked, Some(back));
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc};
    use wings_plugin::task::block_on;

    fn args() -> PrArgs {
        serde_json::from_value(json!({ "provider": "github", "url": "https://github.com/acme/widgets/pull/12", "number": 12, "repo": "acme/widgets", "title": "Add retry", "cwd": "/work/widgets" })).unwrap()
    }

    fn gh_answer(body: &str) -> Rc<RefCell<Vec<String>>> {
        let asked: Rc<RefCell<Vec<String>>> = Rc::default();
        let seen = asked.clone();
        let body = body.to_owned();
        host::testing::answer(move |method, params| {
            seen.borrow_mut().push(format!("{method} {}", params["args"]));
            match method {
                "exec" if params["args"][0] == "pr" && params["args"][1] == "view" && params["args"][4].as_str().is_some_and(|f| f.contains("body")) => Ok(json!({ "code": 0, "stdout": body, "stderr": "" })),
                "exec" if params["args"][0] == "api" => Ok(json!({ "code": 0, "stdout": "[[]]", "stderr": "" })),
                "exec" => Ok(json!({ "code": 0, "stdout": "{\"comments\":[],\"reviews\":[]}", "stderr": "" })),
                _ => Ok(Value::Null),
            }
        });
        asked
    }

    #[test]
    fn opening_a_pull_request_loads_its_overview_conversation_and_pushes_and_tells_main_the_status() {
        let pr = json!({
            "number": 12, "url": "https://github.com/acme/widgets/pull/12", "title": "Add retry", "body": "Retries.", "author": { "login": "ada" }, "createdAt": "2026-11-01T09:00:00Z",
            "state": "OPEN", "isDraft": false, "reviewDecision": "APPROVED", "mergeable": "MERGEABLE", "statusCheckRollup": [], "additions": 3, "deletions": 1, "changedFiles": 2,
            "headRefName": "retry", "baseRefName": "main", "updatedAt": "2026-11-02T09:00:00Z", "latestReviews": []
        });
        gh_answer(&pr.to_string());
        open_pr(args(), None);
        block_on(load_all());
        read(|p| {
            assert_eq!(p.overview.as_ref().map(|o| o.author.as_str()), Some("ada"));
            assert_eq!(p.comments.as_ref().map(Vec::len), Some(0));
            assert!(p.error().is_none() && p.problem.is_none());
            assert!(p.can.approve);
        });
    }

    /// The conversation can answer before the pushes do: a thread's code waits for them, or it is read at no commit,
    /// finds nothing and never comes.
    #[test]
    fn a_threads_code_is_read_only_once_the_pushes_have_loaded() {
        let root = Comment {
            id: 30001, reply_to: None, path: Some("src/a.cs".into()), line: Some(6), side: "additions".into(), author: "Ann".into(), body: "why?".into(), created_at: "t1".into(), url: "u".into(),
            can_reply: Some(true), by: None, discussion: None, thread: None, range: Some(crate::types::LineRange { start: 6, end: 6, iteration: Some(1) }), snippet: None, refs: None, system: false,
        };
        with(|p| *p = Page { can: Can { approve: false, vote: false, snippet: true, run: false }, comments: Some(vec![root.clone()]), ..empty() });
        ensure_snippets();
        assert!(read(|p| p.snippets.is_empty()), "nothing is read before the pushes");
        with(|p| p.loaded = true);
        ensure_snippets();
        assert!(read(|p| matches!(p.snippets.get(&(root.id, false)), Some(Snip::Loading))));
    }

    fn azure_args() -> PrArgs {
        let remote = wings_plugin::azure::AzureRemote { org: "https://dev.azure.com/acme".into(), project: "Web".into(), repo: "shop".into() };
        PrArgs {
            provider: crate::types::Provider::Azure, url: "https://dev.azure.com/acme/Web/_git/shop/pullrequest/42".into(), number: 42, repo: "Web/shop".into(), title: String::new(),
            cwd: "/work/shop".into(), remote: Some(wings_plugin::remote::Remote::Azure(remote)),
        }
    }

    /// Answers `az` as Azure DevOps would for PR 42, and gives the `az` commands asked, each as its words.
    fn az_answer() -> Rc<RefCell<Vec<String>>> {
        let asked: Rc<RefCell<Vec<String>>> = Rc::default();
        let seen = asked.clone();
        host::testing::answer(move |method, params| {
            let words = params["args"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" ")).unwrap_or_default();
            seen.borrow_mut().push(words.clone());
            let out = match () {
                _ if method != "exec" => return Ok(Value::Null),
                _ if words.starts_with("repos pr show") => json!({ "pullRequestId": 42, "title": "Add cart", "status": "active", "reviewers": [], "createdBy": { "displayName": "Ada" }, "sourceRefName": "refs/heads/cart", "targetRefName": "refs/heads/main" }),
                _ if words.starts_with("repos pr policy list") => json!([]),
                _ => json!({ "value": [] }),
            };
            Ok(json!({ "code": 0, "stdout": out.to_string(), "stderr": "" }))
        });
        asked
    }

    /// The PR was asked for once by the lookup each part did first and once more by the overview: four Python starts
    /// before the checks were even asked for.
    #[test]
    fn opening_an_azure_pull_request_asks_for_it_once_and_its_conversation_pushes_and_checks_beside_it() {
        let asked = az_answer();
        open_pr(azure_args(), None);
        host::testing::settle();
        let asked = asked.borrow();
        assert_eq!(asked.iter().filter(|a| a.starts_with("repos pr show")).count(), 1, "{asked:?}");
        for part in ["repos pr policy list", "devops invoke --area git --resource pullRequestThreads", "devops invoke --area git --resource pullRequestIterations"] {
            assert!(asked.iter().any(|a| a.starts_with(part)), "{part} in {asked:?}");
        }
        read(|p| assert_eq!(p.overview.as_ref().map(|o| o.status.title.as_str()), Some("Add cart")));
    }

    #[test]
    fn the_timer_reads_again_only_once_half_its_period_has_passed_since_the_last_read() {
        host::testing::set_now(1_000.0);
        let asked = az_answer();
        open_pr(azure_args(), None);
        host::testing::settle();
        let after_open = asked.borrow().len();
        // The first focus of a tab that opened before it showed.
        on_timer();
        host::testing::settle();
        assert_eq!(asked.borrow().len(), after_open, "the timer read the PR again right after it opened");
        host::testing::set_now(1_000.0 + f64::from(REFETCH_MS));
        on_timer();
        host::testing::settle();
        assert!(asked.borrow().len() > after_open);
    }

    #[test]
    fn a_whole_load_is_kept_and_shows_when_the_pull_request_opens_again() {
        az_answer();
        open_pr(azure_args(), None);
        host::testing::settle();
        let (key, saved) = read(kept_of).expect("a whole load is kept");
        assert_eq!(key, saved_key(&azure_args()));
        let mut again = Page { args: Some(azure_args()), ..empty() };
        restore(&mut again, saved);
        assert_eq!(again.overview, read(|p| p.overview.clone()));
        assert_eq!(again.comments, Some(Vec::new()));
        assert!(!again.loaded, "a thread's code waits for the fresh pushes");
        with(|p| p.errors[1] = Some("az failed".into()));
        assert!(read(kept_of).is_none(), "a load something failed in isn't kept");
    }

    /// What a tab shows from its kept load: one thread and the push that opened the PR.
    fn shown() -> (Comment, Push) {
        let comment = Comment {
            id: 1, reply_to: None, path: None, line: None, side: String::new(), author: "Ann".into(), body: "why?".into(), created_at: "2026-11-11T08:00:00Z".into(), url: "u".into(),
            can_reply: Some(true), by: None, discussion: None, thread: None, range: None, snippet: None, refs: None, system: false,
        };
        let push = Push { id: 1, author: "Ada".into(), at: "2026-11-11T07:00:00Z".into(), commits: Vec::new(), more: false, head: None, base: None, created: true };
        (comment, push)
    }

    const DOWN: &str = "HTTP 502: Bad Gateway";

    /// A refresh that couldn't read the conversation or the pushes keeps the ones shown and says why, instead of
    /// showing none.
    #[test]
    fn an_azure_conversation_and_pushes_that_couldnt_be_read_again_stay_as_shown() {
        host::testing::answer(|method, params| {
            let words = params["args"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" ")).unwrap_or_default();
            let out = match () {
                _ if method != "exec" => return Ok(Value::Null),
                _ if words.contains("pullRequestThreads") || words.contains("pullRequestIterations") => return Ok(json!({ "code": 1, "stdout": "", "stderr": DOWN })),
                _ if words.starts_with("repos pr show") => json!({ "pullRequestId": 42, "title": "Add cart", "status": "active", "reviewers": [], "createdBy": { "displayName": "Ada" }, "sourceRefName": "refs/heads/cart", "targetRefName": "refs/heads/main" }),
                _ if words.starts_with("repos pr policy list") => json!([]),
                _ => json!({ "value": [] }),
            };
            Ok(json!({ "code": 0, "stdout": out.to_string(), "stderr": "" }))
        });
        let (comment, push) = shown();
        with(|p| *p = Page { can: forges::can(crate::types::Provider::Azure), args: Some(azure_args()), comments: Some(vec![comment]), pushes: vec![push], ..empty() });
        block_on(load_all());
        read(|p| {
            assert_eq!((p.comments.as_ref().map(Vec::len), p.pushes.len()), (Some(1), 1));
            assert!(p.errors[1].as_deref().is_some_and(|e| e.contains("502")) && p.errors[2].is_some(), "{:?}", p.errors);
        });
    }

    #[test]
    fn a_github_conversation_that_couldnt_be_read_again_stays_as_shown() {
        host::testing::answer(|method, _| Ok(if method == "exec" { json!({ "code": 1, "stdout": "", "stderr": DOWN }) } else { Value::Null }));
        let (comment, _) = shown();
        with(|p| *p = Page { can: forges::can(crate::types::Provider::Github), args: Some(args()), comments: Some(vec![comment]), ..empty() });
        block_on(load_all());
        read(|p| {
            assert_eq!(p.comments.as_ref().map(Vec::len), Some(1));
            assert!(p.errors[1].as_deref().is_some_and(|e| e.contains("502")), "{:?}", p.errors);
        });
    }

    #[test]
    fn the_newest_load_goes_first_and_the_oldest_past_twenty_is_forgotten() {
        let order: Vec<String> = (0..SAVED).map(|n| format!("pr:{n}")).collect();
        let (kept, gone) = order_with(order.clone(), "pr:new");
        assert_eq!((kept.len(), kept[0].as_str(), gone), (SAVED, "pr:new", vec![format!("pr:{}", SAVED - 1)]));
        let (kept, gone) = order_with(order, "pr:5");
        assert_eq!((kept[0].as_str(), kept.len(), gone.len()), ("pr:5", SAVED, 0));
    }

    #[test]
    fn a_failed_overview_is_the_pages_error_and_keeps_what_was_shown() {
        host::testing::answer(|_, _| Err("gh could not run".into()));
        open_pr(args(), None);
        block_on(load_overview());
        read(|p| {
            assert!(p.overview.is_none());
            assert!(p.error().is_some_and(|e| e.contains("gh could not run")));
        });
    }
}

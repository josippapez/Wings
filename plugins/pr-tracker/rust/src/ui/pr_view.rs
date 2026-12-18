//! The PR tab's page, drawn from what the page holds (`pr_page.rs` owns the loading and the requests). What only the
//! drawing needs to remember, like the tab picked, which thread is folded and the text of a reply, is kept here.

use crate::{
    pr_page::{self, Page, Snip},
    providers::{info, ref_of},
    pushes::{Entry, day_time, timeline_of},
    snippet::{gutter_of, snippet_span},
    threads::{Kind, Thread, focus_of, is_automated, kind_of, one_line, threads_of},
    types::{Comment, Overview, PrArgs, Provider, Push, Reviewer, SnippetLine, Status},
    ui::{checks_view, parts, run_view},
    vote::{AZURE_VOTES, reviewable},
};
use serde_json::{Value, json};
use std::{cell::RefCell, collections::{HashMap, HashSet}};
use wings_plugin::{
    markdown::markdown,
    host,
    task::spawn,
    ui::{Node, card, chips, column_page, confirm, empty, error_state, icon, icon_button, icons, muted, notice, page, row, section_label, small, stack, text},
};

/// The native app draws a page of at most 5,000 nodes, so a long conversation shows in steps.
const STEP: usize = 30;
/// How many commits a push lists before "Show all".
const COMMITS_SHOWN: usize = 5;

#[derive(Clone, Copy, PartialEq, Default)]
enum Tab {
    #[default]
    Summary,
    Timeline,
    Code,
}

/// What the user picked and has yet to confirm: Approve, or one of Azure DevOps' votes.
#[derive(Clone)]
struct Pending {
    label: String,
    vote: Option<String>,
}

#[derive(Default)]
struct ReplyBox {
    open: bool,
    text: String,
    sending: bool,
    error: Option<String>,
}

#[derive(Default)]
struct Ui {
    tab: Tab,
    pending: Option<Pending>,
    approving: bool,
    verdict: Option<(bool, String)>,
    show_resolved: bool,
    shown: usize,
    /// Threads whose fold is the other way from how they start.
    toggled: HashSet<i64>,
    replies: HashMap<i64, ReplyBox>,
    all_commits: HashSet<i64>,
    more_text: HashSet<i64>,
    /// What was just copied: the branch or the checkout command, which shows a check for a moment.
    copied: Option<&'static str>,
    vote_menu: bool,
    /// Summary's sections folded or opened from how they start.
    sections: HashMap<&'static str, bool>,
    /// Summary's comments oldest first, in place of newest.
    oldest_first: bool,
    /// Threads that show the latest code instead of the code as commented.
    latest: HashSet<i64>,
}

thread_local! {
    static UI: RefCell<Ui> = RefCell::new(Ui::default());
}

fn ui<T>(change: impl FnOnce(&mut Ui) -> T) -> T {
    UI.with(|ui| change(&mut ui.borrow_mut()))
}

/// Forgets what the drawing remembered, for another pull request.
pub fn reset() {
    UI.with(|ui| *ui.borrow_mut() = Ui::default());
}

/// Whether a thread's code shows the latest push's, for the read that fetches it.
pub fn latest_code(id: i64) -> bool {
    ui(|u| u.latest.contains(&id))
}

fn shown_limit(u: &Ui) -> usize {
    if u.shown == 0 { STEP } else { u.shown }
}

/// Whether a thread starts open: a resolved one is folded unless the list says to expand them.
fn starts_open(kind: Kind, show_resolved: bool) -> bool {
    kind != Kind::Resolved || show_resolved
}

fn is_open(u: &Ui, kind: Kind, id: i64) -> bool {
    starts_open(kind, u.show_resolved) != u.toggled.contains(&id)
}

/// The code threads whose card shows now and that carry no code of their own: what `pr_page` reads lines for.
pub fn wanted_snippets(p: &Page) -> Vec<(Comment, bool)> {
    ui(|u| {
        shown_entries(p, u)
            .0
            .into_iter()
            .filter_map(|e| match e {
                Entry::Thread { thread, .. } if is_open(u, kind_of(&thread), thread.root.id) => Some(thread.root),
                _ => None,
            })
            .filter(|c| c.path.is_some() && c.range.is_some() && c.snippet.is_none())
            .map(|c| {
                let now = u.latest.contains(&c.id);
                (c, now)
            })
            .collect()
    })
}

// ---------- small pieces ----------

fn col(gap: &str) -> Node {
    stack().prop("gap", gap)
}

fn line(gap: &str) -> Node {
    row().prop("gap", gap)
}

fn button(label: impl Into<String>, variant: &str, on_click: impl Fn() + 'static) -> Node {
    busy_button(label, variant, false, on_click)
}

fn busy_button(label: impl Into<String>, variant: &str, busy: bool, on_click: impl Fn() + 'static) -> Node {
    wings_plugin::ui::button(label, variant, busy, on_click).size("sm")
}

fn avatar(name: &str, small: bool) -> Node {
    let node = Node::new("Avatar").prop("name", name);
    if small { node.prop("size", "small") } else { node }
}

fn skeleton(width: Value, height: u32) -> Node {
    Node::new("Skeleton").prop("width", width).prop("height", height)
}

/// "opened 3 days ago".
fn when(prefix: &str, iso: &str) -> Option<String> {
    parts::time_text(iso).map(|ago| format!("{prefix}{ago}"))
}

fn comment_head(author: &str, iso: Option<&str>, suffix: &str, is_author: bool, bot: bool, end: Vec<Node>) -> Node {
    let when = iso.and_then(|iso| when(suffix, iso)).or_else(|| (!suffix.is_empty()).then(|| suffix.trim_end().to_owned()));
    line("s")
        .prop("wrap", true)
        .child(avatar(author, false))
        .child(text(author).prop("weight", "strong"))
        .maybe(is_author.then(|| parts::tag("Author", false)))
        .maybe(bot.then(|| parts::tag("Bot", false)))
        .maybe(when.map(|when| small(when).prop("tone", "muted")))
        .maybe((!end.is_empty()).then(|| line("s").prop("grow", true).prop("justify", "end").children(end)))
}

// ---------- the page ----------

pub fn build(p: &Page) -> Vec<Node> {
    let Some(args) = &p.args else { return Vec::new() };
    let st = p.overview.as_ref().map(|o| &o.status);
    let reference = format!("{} {}", args.repo, ref_of(args.provider, args.number));
    let (tab, pending, approving, verdict, vote_menu) = ui(|u| (u.tab, u.pending.clone(), u.approving, u.verdict.clone(), u.vote_menu));
    let run_open = tab == Tab::Summary && p.can.run && st.is_some_and(run_view::is_open);
    let open = reviewable(st);

    // Refresh and Open in the host are ghost icon buttons with tooltips; Open diff is the one solid button. While the PR
    // is read, afresh or for the first time, a spinner stands in Refresh's place.
    let url = args.url.clone();
    let host_name = info(args.provider).name;
    let refresh = if p.reading { Node::new("Spinner").prop("label", "Reading the pull request") } else { icon_button("Refresh", &icons::REFRESH_CW, pr_page::refresh) };
    let mut actions = vec![refresh.key("refresh"), icon_button(&format!("Open in {host_name}"), &icons::EXTERNAL_LINK, move || host::open_url(&url))];
    // Without the pull request loaded there is nothing to send, approve or diff: the page's one solid button is its fix.
    if st.is_some() {
        actions.push(busy_button("Send to agent", "ghost", p.busy == Some("agent"), || pr_page::run("agent", None)));
        if p.can.approve && open {
            actions.push(busy_button("Approve", "ghost", approving, || ui(|u| u.pending = Some(Pending { label: "Approve".into(), vote: None }))));
        }
        if p.can.vote && open {
            let menu = Node::new("Button").prop("variant", "ghost").prop("size", "sm").prop("disabled", approving).on("onClick", |_| ui(|u| u.vote_menu = !u.vote_menu)).text("Vote").child(icon(24, 2.0, &icons::CHEVRON_DOWN).prop("size", 14));
            actions.push(menu);
        }
        actions.push(busy_button("Open diff", "default", p.busy == Some("diff"), || pr_page::run("diff", None)));
    }
    // The toolbar names the place: the repository strong and the number muted after it, once. The body names the thing.
    let place = line("m")
        .prop("align", "center")
        .child(text(args.repo.as_str()).prop("weight", "strong").prop("truncate", true).prop("title", args.repo.as_str()))
        .child(muted(ref_of(args.provider, args.number)).prop("size", "small"));
    let mut toolbar = Node::new("Toolbar");
    toolbar = match &p.back {
        Some(back) => {
            let back = back.clone();
            toolbar.child(Node::new("Slot").prop("name", "children").child(line("s").prop("align", "center").child(button("← All pull requests", "ghost", move || back())).child(muted("/")).child(place)))
        }
        None => toolbar.child(Node::new("Slot").prop("name", "title").child(place)),
    };
    toolbar = toolbar.child(Node::new("Slot").prop("name", "actions").child(line("s").prop("align", "center").prop("wrap", true).children(actions)));

    let mut body: Vec<Node> = Vec::new();
    if let Some(pending) = pending {
        let (label, vote) = (pending.label.clone(), pending.vote.clone());
        let sha = st.map(|s| s.key.clone()).unwrap_or_default();
        let send = busy_button(label.clone(), "default", approving, move || confirm_pending(vote.clone(), label.clone(), sha.clone()));
        let cancel = button("Cancel", "outline", || ui(|u| u.pending = None));
        body.push(confirm(format!("{} on {reference} as you?", pending.label), [text("Everyone on it sees your vote.")], [send, cancel]));
    }
    if vote_menu {
        body.push(
            line("s").prop("wrap", true).children(AZURE_VOTES.iter().map(|(id, label)| {
                let (key, id, label) = (id.to_string(), id.to_string(), label.to_string());
                button(label.clone(), "ghost", move || ui(|u| {
                    u.vote_menu = false;
                    u.pending = Some(Pending { label: label.clone(), vote: Some(id.clone()) });
                }))
                .key(key)
            })),
        );
    }
    body.push(wrap(p, st, run_open, verdict));
    // An open run's log is a wide page; the rest is the SDK's reading column.
    vec![if run_open { page(toolbar, body) } else { column_page(toolbar, body) }]
}

fn confirm_pending(vote: Option<String>, label: String, sha: String) {
    ui(|u| {
        u.approving = true;
        u.verdict = None;
    });
    spawn(async move {
        let result = match vote {
            Some(vote) => pr_page::vote(vote).await,
            None => pr_page::approve(sha).await,
        };
        ui(|u| {
            u.approving = false;
            match result {
                Ok(()) => {
                    u.verdict = Some((true, format!("{label}: done.")));
                    u.pending = None;
                }
                Err(error) => u.verdict = Some((false, error)),
            }
        });
    });
}

fn wrap(p: &Page, st: Option<&Status>, run_open: bool, verdict: Option<(bool, String)>) -> Node {
    let args = p.args.as_ref().unwrap();
    let overview = p.overview.as_ref();
    let loading = overview.is_none() && p.problem.is_none() && p.error().is_none();
    let header = match (overview, st) {
        (Some(overview), Some(st)) => header(args, overview, st),
        _ => ghost_header(args, loading),
    }
    .maybe(p.notice.as_ref().map(|n| notice("danger", n.as_str())))
    .maybe(verdict.map(|(ok, t)| notice(if ok { "success" } else { "danger" }, t)));

    let content = match (&p.problem, p.error(), overview, st) {
        (Some(problem), _, None, _) => {
            let action = problem.action.clone();
            let click = busy_button(action, "default", p.problem_busy, pr_page::fix_problem);
            vec![parts_card(vec![text("Couldn't load this pull request").prop("weight", "strong"), muted(problem.message.as_str()), row().child(click)])]
        }
        (_, Some(error), None, _) => vec![error_state("Couldn't load this pull request", error, Some(("Try again", Box::new(pr_page::refresh))))],
        (_, _, Some(overview), Some(st)) => loaded(p, overview, st, run_open),
        _ => ghost_body(),
    };
    col("l").child(header).children(content)
}

fn parts_card(content: Vec<Node>) -> Node {
    card().child(col("m").children(content))
}

/// The command that checks the PR's branch out, in the provider's own CLI.
fn checkout(provider: Provider, number: u64) -> Option<String> {
    match provider {
        Provider::Github => Some(format!("gh pr checkout {number}")),
        Provider::Gitlab => Some(format!("glab mr checkout {number}")),
        Provider::Azure => Some(format!("az repos pr checkout --id {number}")),
        Provider::Bitbucket | Provider::Gitea => None,
    }
}

/// The title, its state, who opened it and when, and the branches with the command that checks them out.
fn header(args: &PrArgs, overview: &Overview, st: &Status) -> Node {
    let times = [overview.created_at.as_deref().and_then(|iso| when("opened ", iso)), (!st.updated.is_empty()).then(|| when("updated ", &st.updated)).flatten()];
    let times: Vec<String> = times.into_iter().flatten().collect();
    let meta = line("s")
        .prop("wrap", true)
        .prop("align", "center")
        .child(parts::status_badge(st.label.as_str(), &st.tone))
        .child(avatar(&overview.author, true))
        .child(small(overview.author.as_str()).prop("weight", "strong"))
        .maybe((!times.is_empty()).then(|| small(times.join(" · ")).prop("tone", "muted")));
    let command = checkout(args.provider, args.number);
    let refs = (!st.branch.is_empty() || command.is_some()).then(|| {
        line("m")
            .prop("wrap", true)
            .prop("align", "center")
            .prop("justify", "between")
            .maybe((!st.branch.is_empty()).then(|| branch(&st.branch)))
            .maybe(command.map(|command| copyable("checkout", command, "Copy the command that checks it out")))
    });
    col("s").child(text(st.title.as_str()).prop("weight", "strong")).child(meta).maybe(refs)
}

/// What the header shows before the PR is read: the title when the tab was opened with it, and the rest's lines pulsing
/// in their places while it loads.
fn ghost_header(args: &PrArgs, loading: bool) -> Node {
    let title = if args.title.is_empty() {
        loading.then(|| skeleton(json!("60%"), 16))
    } else {
        Some(text(args.title.as_str()).prop("weight", "strong"))
    };
    col("s").maybe(title).maybe(loading.then(|| skeleton(json!("38%"), 12))).maybe(loading.then(|| skeleton(json!("46%"), 12)))
}

/// The page's shape while the PR is read: its tabs, its facts and sections, with lines pulsing where their text will be.
fn ghost_body() -> Vec<Node> {
    vec![
        tab_bar(Tab::Summary, None),
        col("s").child(fact("Reviewers", skeleton(json!("30%"), 12))).child(fact("Merge", skeleton(json!("20%"), 12))),
        col("s").child(section_label("Description")).children([skeleton(Value::Null, 12), skeleton(json!("92%"), 12), skeleton(json!("70%"), 12)]),
        col("s").child(section_label("Comments")).child(skeleton(Value::Null, 64)),
    ]
}

/// A short line of text and a button that copies it.
fn copyable(what: &'static str, value: String, tip: &str) -> Node {
    line("s").child(text(value.as_str()).prop("mono", true).prop("size", "small").prop("tone", "muted").prop("truncate", true).prop("title", value.as_str())).child(copy_button(what, value, tip))
}

fn copy_button(what: &'static str, value: String, tip: &str) -> Node {
    let copied = ui(|u| u.copied == Some(what));
    Node::new("Button")
        .prop("variant", "ghost")
        .prop("size", "icon-xs")
        .prop("label", if copied { "Copied".to_owned() } else { tip.to_owned() })
        .prop("title", if copied { "Copied" } else { tip })
        .on("onClick", move |_| {
            drop(host::copy_text(&value));
            ui(|u| u.copied = Some(what));
            spawn(async move {
                host::sleep(1500).await;
                ui(|u| {
                    if u.copied == Some(what) {
                        u.copied = None;
                    }
                });
            });
        })
        .child(icon(24, 2.0, if copied { &icons::CHECK[..] } else { &icons::COPY[..] }).prop("size", 14))
}

fn branch(branch: &str) -> Node {
    let (source, target) = match branch.split_once(" → ") {
        Some((s, t)) => (s.to_owned(), Some(t.to_owned())),
        None => (branch.to_owned(), None),
    };
    line("s")
        .child(text(source.as_str()).prop("mono", true).prop("size", "small").prop("truncate", true))
        .child(copy_button("branch", source.clone(), &format!("Copy branch name {source}")))
        .maybe(target.map(|t| line("s").child(muted("→")).child(text(t).prop("mono", true).prop("size", "small").prop("truncate", true))))
}

/// How a reviewer's vote reads beside their name.
fn vote_short(vote: &str) -> Option<&'static str> {
    match vote {
        "approved" => Some("approved"),
        "changes" => Some("changes requested"),
        "waiting" => Some("waiting for the author"),
        _ => None,
    }
}

const VOTE_WORD: [(&str, &str); 4] = [("approved", "approved"), ("changes", "requested changes"), ("waiting", "is waiting for the author"), ("none", "has not voted")];

fn vote_word(vote: &str) -> &'static str {
    VOTE_WORD.iter().find(|(v, _)| *v == vote).map_or("has not voted", |(_, w)| w)
}

/// A disc with a check, or an exclamation mark, cut out of it.
fn vote_mark(vote: &str, label: String) -> Node {
    let shape = if vote == "approved" { "M3.1 4.7 4.3 5.95 6.88 2.94 7.92 3.86 4.3 7.85 2.1 5.7Z" } else { "M4.3 2h1.4v4.2H4.3ZM4.3 7.1h1.4v1.4H4.3Z" };
    Node::new("Svg")
        .prop("viewBox", "0 0 10 10")
        .prop("size", 10)
        .prop("tone", if vote == "approved" { "success" } else { "danger" })
        .prop("label", label)
        .prop("shapes", json!([["path", { "d": format!("M5 0a5 5 0 1 1 0 10A5 5 0 0 1 5 0Z{shape}"), "fill": "currentColor", "fillRule": "evenodd" }]]))
}

/// A fact of the PR: its name muted in a column of its own, its value after it.
fn fact(name: &str, value: Node) -> Node {
    line("m").prop("align", "center").child(stack().prop("width", 88).child(small(name).prop("tone", "muted"))).child(value)
}

fn reviewers(overview: &Overview) -> Node {
    let (status, people) = (&overview.status, overview.reviewers.as_deref().unwrap_or_default());
    let mut value = line("m").prop("wrap", true).prop("align", "center").children(people.iter().map(|r: &Reviewer| {
        line("s")
            .key(r.name.clone())
            .prop("align", "center")
            .child(avatar(&r.name, true))
            .maybe((r.vote != "none").then(|| vote_mark(&r.vote, format!("{} {}", r.name, vote_word(&r.vote)))))
            .child(small(r.name.as_str()))
            .maybe(vote_short(&r.vote).map(|v| small(v).prop("tone", "muted")))
    }));
    // The forge's summary of the votes, when the marks don't already say it: who is still needed.
    let review = status.review.as_str();
    if people.is_empty() {
        value = value.child(small(if review.is_empty() { "None yet" } else { review }).prop("tone", "muted").key("review"));
    } else if review.contains("required") || review.contains("needed") {
        value = value.child(small(review).prop("tone", "muted").key("review"));
    }
    fact("Reviewers", value)
}

/// How the checks stand, at the end of the tab bar: a press shows them on Summary.
fn checks_status(st: &Status) -> Node {
    let c = st.checks;
    if c.total() == 0 {
        return small("No checks").prop("tone", "muted");
    }
    let parts: Vec<String> = [(c.failed, "failed"), (c.running, "running"), (c.queued, "queued"), (c.passed, "passed")].into_iter().filter(|(n, _)| *n > 0).map(|(n, w)| format!("{n} {w}")).collect();
    let tone = if c.failed > 0 { "danger" } else if c.pending() > 0 { "warn" } else { "success" };
    let words = if parts.len() == 1 { format!("{} {}", c.total(), if c.total() == 1 { "check" } else { "checks" }) + &parts[0][parts[0].find(' ').unwrap_or(0)..] } else { parts.join(" · ") };
    Node::new("Button").prop("variant", "ghost").prop("size", "sm").prop("title", "Show the checks").child(Node::new("Dot").prop("tone", tone)).text(words).on("onClick", |_| {
        run_view::close();
        ui(|u| {
            u.tab = Tab::Summary;
            u.sections.insert("checks", true);
        });
        pr_page::ensure_snippets();
    })
}

fn tab_bar(tab: Tab, st: Option<&Status>) -> Node {
    let value = match tab {
        Tab::Summary => "summary",
        Tab::Timeline => "timeline",
        Tab::Code => "code",
    };
    let tabs = chips("Pull request", &[("summary", "Summary"), ("timeline", "Timeline"), ("code", "Code")], value, move |picked| {
        let next = match picked {
            "timeline" => Tab::Timeline,
            "code" => Tab::Code,
            _ => Tab::Summary,
        };
        if next != tab {
            // Summary's checks come back to their list.
            run_view::close();
        }
        ui(|u| u.tab = next);
        pr_page::ensure_snippets();
    })
    .segmented();
    line("m").prop("wrap", true).prop("align", "center").prop("justify", "between").child(tabs).maybe(st.map(checks_status))
}

/// Whether a section of Summary is open: as it starts unless it was folded or opened.
fn section_open(u: &Ui, name: &'static str, starts: bool) -> bool {
    u.sections.get(name).copied().unwrap_or(starts)
}

/// A section's heading, which folds it, with its count muted after its name and `end` beside it.
fn section_head(name: &'static str, label: &str, count: Option<String>, open: bool, starts: bool, end: Vec<Node>) -> Node {
    let head = Node::new("ListButton")
        .prop("aria-expanded", open)
        .prop("grow", true)
        .on("onClick", move |_| {
            ui(|u| {
                let now = section_open(u, name, starts);
                u.sections.insert(name, !now);
            });
            pr_page::ensure_snippets();
        })
        .child(section_label(label))
        .maybe(count.map(|c| small(c).prop("tone", "muted")));
    line("s").prop("align", "center").child(head).children(end)
}

fn loaded(p: &Page, overview: &Overview, st: &Status, run_open: bool) -> Vec<Node> {
    let comments = p.comments.as_deref();
    let unresolved = comments.map(|cs| cs.iter().filter(|c| c.reply_to.is_none() && !c.system && c.thread.as_ref().is_some_and(|t| t.state == "active")).count());
    // A check's run is a wide page of its own: Summary shows only it.
    if run_open {
        return vec![checks_view::build(st, unresolved)].into_iter().chain(p.error().map(|e| notice("danger", e))).collect();
    }
    let tab = ui(|u| u.tab);
    let panel = match tab {
        Tab::Summary => summary_tab(p, overview, st, unresolved),
        Tab::Timeline => timeline_tab(p, overview),
        Tab::Code => parts_card(vec![
            text(st.changes.clone().unwrap_or_else(|| "Changed files".to_owned())).prop("weight", "strong"),
            muted("The changed files open in Wings' diff viewer, with the review comments on their lines. Open diff, at the top of the page, opens them."),
        ]),
    };
    // Over the tabs, where it shows: what is shown may be older than what failed to be read.
    p.error().map(|e| notice("danger", e)).into_iter().chain([tab_bar(tab, Some(st)), panel]).collect()
}

// ---------- Summary and Timeline ----------

/// The conversation entries a tab shows now, and how many it has in all: Summary's threads, newest first unless asked
/// otherwise and none while its Comments are folded, or Timeline's pushes and threads, oldest first. What `pr_page`
/// reads thread code for, so it reads only what shows.
fn shown_entries(p: &Page, u: &Ui) -> (Vec<Entry>, usize) {
    let Some(comments) = &p.comments else { return (Vec::new(), 0) };
    // Newest activity first.
    let mut entries = timeline_of(&threads_of(comments), &p.pushes);
    let mut entries: Vec<Entry> = match u.tab {
        Tab::Timeline => {
            entries.reverse();
            entries
        }
        Tab::Summary if section_open(u, "comments", true) => {
            let mut threads: Vec<Entry> = entries.into_iter().filter(|e| matches!(e, Entry::Thread { .. })).collect();
            if u.oldest_first {
                threads.reverse();
            }
            threads
        }
        _ => Vec::new(),
    };
    let total = entries.len();
    entries.truncate(shown_limit(u));
    (entries, total)
}

/// Expand or Collapse the resolved threads, when there are any.
fn resolved_toggle(p: &Page) -> Option<Node> {
    let show_resolved = ui(|u| u.show_resolved);
    let threads = p.comments.as_ref().map(|cs| threads_of(cs)).unwrap_or_default();
    let resolved = threads.iter().filter(|t| kind_of(t) == Kind::Resolved).count();
    (resolved > 0).then(|| {
        Node::new("Button")
            .prop("chip", true)
            .prop("pressed", show_resolved)
            .on("onClick", |_| {
                ui(|u| {
                    u.show_resolved = !u.show_resolved;
                    u.toggled.clear();
                });
                pr_page::ensure_snippets();
            })
            .text(format!("{} {resolved} resolved", if show_resolved { "Collapse" } else { "Expand" }))
    })
}

/// "Show 30 more of 52 not shown", when the tab holds more than it shows.
fn show_more(total: usize, limit: usize) -> Option<Node> {
    (total > limit).then(|| {
        let rest = total - limit;
        row().child(
            Node::new("Button").prop("variant", "outline").on("onClick", |_| {
                ui(|u| u.shown = shown_limit(u) + STEP);
                pr_page::ensure_snippets();
            }).text(format!("Show {} more of {rest} not shown", rest.min(STEP))),
        )
    })
}

fn summary_tab(p: &Page, overview: &Overview, st: &Status, unresolved: Option<usize>) -> Node {
    let (description_open, checks_starts, comments_open, oldest_first, limit) = ui(|u| {
        let checks_starts = st.checks.failed > 0 || st.checks.pending() > 0;
        (section_open(u, "description", true), checks_starts, section_open(u, "comments", true), u.oldest_first, shown_limit(u))
    });
    let checks_open = ui(|u| section_open(u, "checks", checks_starts));
    let latest = p.pushes.iter().map(|push| push.id).max();

    let merge = st.merge.as_ref().map(|m| small(m.as_str())).into_iter().chain((st.label == "Conflicts").then(|| parts::status_badge("Conflicts", "danger"))).collect::<Vec<_>>();
    let facts = col("s").child(reviewers(overview)).maybe((!merge.is_empty()).then(|| fact("Merge", line("s").prop("align", "center").children(merge))));

    let description = col("s")
        .child(section_head("description", "Description", None, description_open, true, Vec::new()))
        .maybe(description_open.then(|| if overview.body.trim().is_empty() { muted("No description provided.") } else { markdown(&overview.body) }));

    let c = st.checks;
    let counts: Vec<String> = [(c.failed, "failed"), (c.running, "running"), (c.queued, "queued"), (c.passed, "passed")].into_iter().filter(|(n, _)| *n > 0).map(|(n, w)| format!("{n} {w}")).collect();
    let checks = col("s")
        .child(section_head("checks", "Checks", (!counts.is_empty()).then(|| counts.join(" · ")), checks_open, checks_starts, Vec::new()))
        .maybe(checks_open.then(|| checks_view::build(st, unresolved)));

    let (shown, total) = ui(|u| shown_entries(p, u));
    let count = p.comments.as_ref().map(|cs| threads_of(cs).len().to_string());
    let order = Node::new("Button")
        .prop("variant", "ghost")
        .prop("size", "sm")
        .on("onClick", |_| {
            ui(|u| u.oldest_first = !u.oldest_first);
            pr_page::ensure_snippets();
        })
        .text(if oldest_first { "Oldest first" } else { "Newest first" });
    let end: Vec<Node> = if comments_open { resolved_toggle(p).into_iter().chain((total > 1).then_some(order)).collect() } else { Vec::new() };
    let list = match &p.comments {
        None if p.error().is_some() => None,
        None => Some(col("s").children([skeleton(Value::Null, 80), skeleton(Value::Null, 80)])),
        Some(_) if total == 0 => Some(muted("No comments yet.")),
        Some(_) => Some(col("m").children(shown.iter().filter_map(|e| match e {
            Entry::Thread { thread, .. } => Some(thread_card(p, thread, &overview.author, latest)),
            Entry::Push { .. } => None,
        }))),
    };
    let comments = col("s")
        .child(section_head("comments", "Comments", count, comments_open, true, end))
        .maybe(comments_open.then_some(list).flatten())
        .maybe(comments_open.then(|| show_more(total, limit)).flatten());

    col("l").child(facts).child(description).child(checks).child(comments)
}

/// Everything that happened, oldest first: the pushes with their commits and the threads.
fn timeline_tab(p: &Page, overview: &Overview) -> Node {
    let (limit, (shown, total)) = ui(|u| (shown_limit(u), shown_entries(p, u)));
    let latest = p.pushes.iter().map(|push| push.id).max();
    let list = match &p.comments {
        None if p.error().is_some() => None,
        None => Some(col("s").children([skeleton(Value::Null, 80), skeleton(Value::Null, 80)])),
        Some(_) if total == 0 => Some(empty("Nothing yet", "Pushes, review threads and comments on the pull request show up here.")),
        Some(_) => Some(col("m").children(shown.iter().map(|e| match e {
            Entry::Push { push, .. } => push_card(push),
            Entry::Thread { thread, .. } => thread_card(p, thread, &overview.author, latest),
        }))),
    };
    col("m").maybe(resolved_toggle(p).map(|toggle| row().prop("justify", "end").child(toggle))).maybe(list).maybe(show_more(total, limit))
}

fn commit_line(c: &crate::types::PushCommit) -> Vec<Node> {
    vec![
        text(if c.message.is_empty() { "No message" } else { c.message.as_str() }).prop("truncate", true).prop("grow", true).prop("size", "small"),
        line("s")
            .child(text(c.sha.chars().take(7).collect::<String>()).prop("mono", true).prop("size", "tiny"))
            .child(muted(c.author.as_str()).prop("size", "tiny"))
            .child(muted(day_time(&c.at, host::now())).prop("size", "tiny")),
    ]
}

/// A push: one quiet line, then its commits in muted text.
fn push_card(push: &Push) -> Node {
    let id = push.id;
    let all = ui(|u| u.all_commits.contains(&id));
    let count = format!("{}{}", push.commits.len(), if push.more { "+" } else { "" });
    let did = format!(
        "{} {count} {}",
        if push.created { "opened the pull request with" } else { "pushed" },
        if push.commits.len() == 1 && !push.more { "commit" } else { "commits" }
    );
    let commits = push.commits.iter().take(if all { usize::MAX } else { COMMITS_SHOWN }).map(|c| {
        let (sha, message) = (c.sha.clone(), c.message.clone());
        Node::new("ListButton")
            .key(c.sha.clone())
            .prop("title", format!("See the changes in {}: {}", c.sha.chars().take(7).collect::<String>(), if c.message.is_empty() { "No message" } else { &c.message }))
            .on("onClick", move |_| pr_page::open_commit(sha.clone(), message.clone()))
            .children(commit_line(c))
    });
    line("m")
        .prop("align", "start")
        .key(format!("push-{id}"))
        .child(Node::new("Badge").prop("variant", "outline").prop("size", "sm").child(text(id.to_string()).prop("mono", true).prop("tone", "muted")))
        .child(
            col("s")
                .prop("grow", true)
                .child(
                    line("s")
                        .prop("wrap", true)
                        .child(avatar(&push.author, true))
                        .child(small(push.author.as_str()).prop("weight", "strong"))
                        .child(small(did).prop("tone", "muted"))
                        .maybe(when("", &push.at).map(|t| small(t).prop("tone", "muted"))),
                )
                .child(col("xs").children(commits))
                .maybe((push.commits.len() > COMMITS_SHOWN).then(|| {
                    row().child(
                        Node::new("Button")
                            .prop("variant", "ghost")
                            .prop("size", "sm")
                            .prop("aria-expanded", all)
                            .on("onClick", move |_| ui(|u| {
                                if !u.all_commits.remove(&id) {
                                    u.all_commits.insert(id);
                                }
                            }))
                            .text(if all { "Show fewer commits".to_owned() } else { format!("Show all {count} commits") }),
                    )
                })),
        )
}

fn status_badge(root: &Comment) -> Option<Node> {
    root.thread.as_ref().map(|t| Node::new("Badge").prop("variant", "outline").prop("size", "sm").prop("tone", if t.state == "active" { "warn" } else { "success" }).text(t.label.as_str()))
}

fn toggle_thread(id: i64) {
    ui(|u| {
        if !u.toggled.remove(&id) {
            u.toggled.insert(id);
        }
    });
    pr_page::ensure_snippets();
}

fn thread_card(p: &Page, thread: &Thread, pr_author: &str, latest: Option<i64>) -> Node {
    let (root, replies) = (&thread.root, &thread.replies);
    let kind = kind_of(thread);
    let id = root.id;
    let open = ui(|u| is_open(u, kind, id));
    let where_ = root.path.as_ref().map(|path| match root.line {
        Some(line) if line > 0 => format!("{path}:{line}"),
        _ => path.clone(),
    });
    if !open {
        return Node::new("ListButton")
            .key(format!("thread-{id}"))
            .prop("aria-expanded", false)
            .on("onClick", move |_| toggle_thread(id))
            .child(avatar(&root.author, true))
            .child(text(root.author.as_str()).prop("weight", "strong"))
            .child(text(match one_line(&root.body, 140) {
                t if t.is_empty() => "No text".to_owned(),
                t => t,
            }).prop("truncate", true).prop("grow", true))
            .maybe(where_.as_ref().map(|w| text(w.as_str()).prop("mono", true).prop("size", "tiny").prop("truncate", true)))
            .maybe((!replies.is_empty()).then(|| muted(format!("{} {}", replies.len(), if replies.len() == 1 { "reply" } else { "replies" })).prop("size", "tiny")))
            .maybe(status_badge(root));
    }
    let file = root.path.as_ref().map(|path| {
        let name = path.rsplit('/').next().unwrap_or(path).to_owned();
        let focus = focus_of(root);
        col("m")
            .child(
                line("m")
                    .prop("justify", "between")
                    .child(
                        col("xs")
                            .prop("grow", true)
                            .child(text(name).prop("weight", "strong").prop("truncate", true))
                            .child(muted(format!("{path}{}", root.line.map_or(String::new(), |l| format!(":{l}")))).prop("mono", true).prop("size", "small").prop("truncate", true)),
                    )
                    .child(button("View in diff", "ghost", move || pr_page::run("diff", focus.clone()))),
            )
            .maybe(snippet(p, root, latest))
    });
    let mut end: Vec<Node> = status_badge(root).into_iter().collect();
    if kind == Kind::Resolved {
        end.push(Node::new("Button").prop("variant", "ghost").prop("size", "sm").prop("aria-expanded", true).on("onClick", move |_| toggle_thread(id)).text("Collapse"));
    }
    let automated = kind == Kind::Automated;
    let reply_box = (root.can_reply == Some(true) && p.overview.is_some()).then(|| reply_box(root));
    card().key(format!("thread-{id}")).child(
        col("m")
            .maybe(file)
            .child(comment_head(&root.author, Some(&root.created_at), "", root.author == pr_author, is_automated(root), end))
            .child(body(id, &root.body, automated))
            .maybe((!replies.is_empty()).then(|| {
                col("m").children(replies.iter().map(|r| {
                    col("s")
                        .key(format!("reply-{}", r.id))
                        .child(comment_head(&r.author, Some(&r.created_at), "", r.author == pr_author, is_automated(r), Vec::new()))
                        .child(body(r.id, &r.body, automated))
                }))
            }))
            .maybe(reply_box),
    )
}

/// A comment's text; a long bot comment shows its first lines until asked for the rest.
fn body(id: i64, source: &str, clamp: bool) -> Node {
    let long = clamp && (source.chars().count() > 1600 || source.lines().count() > 24);
    let more = ui(|u| u.more_text.contains(&id));
    let shown: String = if long && !more { source.lines().take(24).collect::<Vec<_>>().join("\n").chars().take(1600).collect() } else { source.to_owned() };
    col("s").child(markdown(&shown)).maybe(long.then(|| {
        row().child(
            Node::new("Button")
                .prop("variant", "ghost")
                .prop("size", "sm")
                .prop("aria-expanded", more)
                .on("onClick", move |_| ui(|u| {
                    if !u.more_text.remove(&id) {
                        u.more_text.insert(id);
                    }
                }))
                .text(if more { "Show less" } else { "Show more" }),
        )
    }))
}

// ---------- the code a thread is on ----------

/// Blank lines numbered like the snippet that will replace them, so the card doesn't jump when the code arrives.
fn placeholder_lines(start: i64, end: i64, below: bool) -> Vec<SnippetLine> {
    let span = snippet_span(start, end);
    (span.from..=(if below { span.to } else { span.last })).map(|n| SnippetLine { n, text: String::new(), hit: n >= start && n <= span.last, added: None, removed: None, old: None }).collect()
}

fn code_lines(lines: &[SnippetLine], busy: bool) -> Node {
    // Like the diff viewer's unified rows: an old and a new number, shown only when the snippet was read from a diff, and
    // a sign, so a changed line doesn't rest on its colour alone.
    let two = lines.iter().any(|l| l.removed == Some(true) || l.old.is_some());
    let signed = lines.iter().any(|l| l.removed == Some(true) || l.added == Some(true));
    // Padded with no-break spaces so a blank side keeps its column and the numbers line up.
    let number = |n: Option<i64>| muted(format!("{:\u{a0}>3}", n.map(|n| n.to_string()).unwrap_or_default())).prop("mono", true).prop("size", "tiny");
    let rows = lines.iter().map(|l| {
        let g = gutter_of(l);
        let tone = if l.added == Some(true) { Some("success") } else if l.removed == Some(true) { Some("danger") } else { None };
        let mut code = text(if l.text.is_empty() { " " } else { l.text.as_str() }).prop("mono", true).prop("size", "small").prop("grow", true);
        let mut sign = text(g.sign.to_string()).prop("mono", true).prop("size", "small");
        if let Some(tone) = tone {
            code = code.prop("tone", tone);
            sign = sign.prop("tone", tone);
        }
        if l.hit {
            code = code.prop("weight", "strong");
        }
        let key = format!("{}{}", g.sign, l.n);
        line("m")
            .prop("align", "baseline")
            .key(key)
            .maybe(two.then(|| number(g.old)))
            .child(number(g.new))
            .maybe(signed.then_some(sign))
            .child(code)
    });
    card().child(col("none").maybe(busy.then(|| Node::new("Spinner").prop("label", "Loading the code"))).children(rows))
}

fn snippet(p: &Page, root: &Comment, latest: Option<i64>) -> Option<Node> {
    let id = root.id;
    let now = ui(|u| u.latest.contains(&id));
    let held = p.snippets.get(&(id, now));
    let read = match held {
        Some(Snip::Done(lines)) => lines.clone(),
        _ => None,
    };
    let lines = root.snippet.clone().or(read);
    let gone = root.snippet.is_none() && now && matches!(held, Some(Snip::Done(None)));
    // A read of the thread's own push that found nothing: the commit or the file couldn't be read from the clone.
    let failed = root.snippet.is_none() && !now && matches!(held, Some(Snip::Done(None)));
    let iteration = root.range.as_ref().and_then(|r| r.iteration);
    let older = iteration.zip(latest).is_some_and(|(i, l)| i < l);
    let loading = lines.is_none() && p.can.snippet && root.path.is_some() && root.range.is_some() && !gone && !failed;
    let shown = lines.clone().or_else(|| loading.then(|| root.range.as_ref().map(|r| placeholder_lines(r.start, r.end, iteration.is_some()))).flatten());
    let bar = older.then(|| {
        let (it, l) = (iteration.unwrap(), latest.unwrap());
        line("s")
            .prop("justify", "between")
            .child(muted(if now { format!("Latest code, push {l}") } else { format!("As of push {it}") }).prop("size", "tiny"))
            .child(button(if now { format!("Show push {it}") } else { "Show latest".to_owned() }, "ghost", move || {
                ui(|u| {
                    if !u.latest.remove(&id) {
                        u.latest.insert(id);
                    }
                });
                pr_page::ensure_snippets();
            }))
    });
    if gone {
        return Some(col("s").maybe(bar).child(small("These lines are no longer in the latest code.").prop("tone", "muted")));
    }
    if failed {
        let retry = button("Try again", "ghost", move || pr_page::retry_snippet(id, false));
        return Some(col("s").maybe(bar).child(line("s").child(small("Couldn't read these lines from the repo.").prop("tone", "muted")).child(retry)));
    }
    let shown = shown?;
    Some(col("s").maybe(bar).child(code_lines(&shown, lines.is_none())))
}

// ---------- replying ----------

fn reply_box(root: &Comment) -> Node {
    let id = root.id;
    let (open, text_, sending, error) = ui(|u| {
        let b = u.replies.entry(id).or_default();
        (b.open, b.text.clone(), b.sending, b.error.clone())
    });
    if !open {
        return row().child(button("Reply", "outline", move || ui(|u| u.replies.entry(id).or_default().open = true)));
    }
    let root = root.clone();
    let field = Node::new("Textarea")
        .prop("label", "Reply")
        .prop("rows", 3)
        .prop("value", text_.as_str())
        .prop("autoFocus", true)
        .on("onChange", move |event| ui(|u| u.replies.entry(id).or_default().text = event["value"].as_str().unwrap_or_default().to_owned()));
    let send = busy_button("Reply", "default", sending, move || {
        let body = ui(|u| u.replies.entry(id).or_default().text.trim().to_owned());
        if body.is_empty() {
            return;
        }
        ui(|u| {
            let b = u.replies.entry(id).or_default();
            b.sending = true;
            b.error = None;
        });
        let root = root.clone();
        spawn(async move {
            let result = pr_page::reply(root, body).await;
            ui(|u| {
                let b = u.replies.entry(id).or_default();
                b.sending = false;
                match result {
                    Ok(()) => {
                        b.text.clear();
                        b.open = false;
                    }
                    Err(error) => b.error = Some(error),
                }
            });
        });
    });
    col("s").child(field).maybe(error.map(|e| notice("danger", e))).child(line("s").child(send).child(button("Cancel", "ghost", move || ui(|u| u.replies.entry(id).or_default().open = false))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_resolved_thread_starts_folded_and_the_expand_button_or_a_click_flips_it() {
        let mut u = Ui::default();
        assert!(is_open(&u, Kind::Open, 1) && is_open(&u, Kind::Automated, 1) && !is_open(&u, Kind::Resolved, 1));
        u.toggled.insert(1);
        assert!(!is_open(&u, Kind::Open, 1) && is_open(&u, Kind::Resolved, 1));
        u.show_resolved = true;
        u.toggled.clear();
        assert!(is_open(&u, Kind::Resolved, 1));
    }

    #[test]
    fn a_snippets_placeholder_has_the_lines_the_code_will() {
        let lines = placeholder_lines(10, 10, true);
        assert_eq!((lines.first().map(|l| l.n), lines.last().map(|l| l.n)), (Some(6), Some(13)));
        assert_eq!(lines.iter().filter(|l| l.hit).count(), 1);
        assert_eq!(placeholder_lines(10, 10, false).last().map(|l| l.n), Some(10));
    }

    /// A read that found no lines says so with Try again, instead of showing the loading lines for good.
    #[test]
    fn a_threads_code_that_couldnt_be_read_says_so_instead_of_loading_forever() {
        let root = Comment {
            id: 30001, reply_to: None, path: Some("src/a.cs".into()), line: Some(6), side: "additions".into(), author: "Ann".into(), body: "why?".into(), created_at: "t1".into(), url: "u".into(),
            can_reply: Some(true), by: None, discussion: None, thread: None, range: Some(crate::types::LineRange { start: 6, end: 6, iteration: Some(1) }), snippet: None, refs: None, system: false,
        };
        let mut p = pr_page::empty();
        p.can.snippet = true;
        let shown = |p: &Page| wings_plugin::ui::tree_json(snippet(p, &root, Some(1)).unwrap()).to_string();
        p.snippets.insert((root.id, false), Snip::Loading);
        assert!(shown(&p).contains("Spinner"));
        p.snippets.insert((root.id, false), Snip::Done(None));
        let failed = shown(&p);
        assert!(failed.contains("Couldn't read these lines") && failed.contains("Try again") && !failed.contains("Spinner"), "{failed}");
    }

    /// Summary's comments read newest first until asked otherwise, and Timeline reads as it happened, oldest first.
    #[test]
    fn summary_shows_the_newest_thread_first_and_timeline_the_oldest() {
        let comment = |id: i64, at: &str| Comment {
            id, reply_to: None, path: None, line: None, side: String::new(), author: "Ann".into(), body: "b".into(), created_at: at.into(), url: "u".into(),
            can_reply: Some(true), by: None, discussion: None, thread: None, range: None, snippet: None, refs: None, system: false,
        };
        let mut p = pr_page::empty();
        p.comments = Some(vec![comment(1, "2026-11-11T10:00:00Z"), comment(2, "2026-11-12T10:00:00Z")]);
        let ids = |u: &Ui| {
            shown_entries(&p, u).0.iter().map(|e| match e {
                Entry::Thread { thread, .. } => thread.root.id,
                Entry::Push { .. } => 0,
            }).collect::<Vec<_>>()
        };
        let mut u = Ui::default();
        assert_eq!(ids(&u), [2, 1]);
        u.oldest_first = true;
        assert_eq!(ids(&u), [1, 2]);
        u.oldest_first = false;
        u.tab = Tab::Timeline;
        assert_eq!(ids(&u), [1, 2]);
    }

    #[test]
    fn a_vote_is_worded_as_the_desktop_words_it() {
        assert_eq!(vote_word("changes"), "requested changes");
        assert_eq!(vote_word("nothing"), "has not voted");
    }

    /// A pull request that did not load has nothing to send, approve or diff: the page's one solid button is its fix.
    #[test]
    fn a_pull_request_that_did_not_load_offers_no_send_approve_or_diff() {
        let mut p = pr_page::empty();
        p.args = crate::args::args_of_url("https://github.com/acme/web/pull/482", "/tmp");
        let json = wings_plugin::ui::tree_json(build(&p).remove(0)).to_string();
        assert!(json.contains("Open in GitHub") && json.contains("Refresh"), "{json}");
        for gone in ["Send to agent", "Approve", "Open diff"] {
            assert!(!json.contains(gone), "{gone} needs the pull request: {json}");
        }
    }
}

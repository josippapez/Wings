//! The Threads pane of a project's coordinator (`pane.rs`): the threads its project chat started, grouped by what they need, one opened in
//! the pane with its last report, the ask it waits on, a field to steer it, and buttons to open it as a tab and mark it done.
//! The rows are what the registry held when this page last read it (`refresh`), which it does on the rings of the threads'
//! pages and never on a timer; a drawing only reads them. Moving parts are a `Spinner` and `Dot`s, which the app draws in its
//! own layers, so a thread's change draws this pane's text and nothing keeps the page drawing.

use std::cell::{Cell, RefCell};

use serde_json::json;
use wings_plugin::{
    format::{basename, plural},
    task,
    ui::{Node, button, card, chips, icon, icons, list, list_button, list_row, muted, row, spinner, stack, tab_view, text},
};

use crate::{
    chat::{self, Chat},
    pane::{self, Pane},
    thread_mail,
    threads::{self, kv},
    view::{lead, message_text},
};

/// Lucide's `layers`, the Projects view's mark in Wings, on the header's chip: a branch mark read as the repo's branch beside it.
const LAYERS: [&str; 3] = [
    "M12.83 2.18a2 2 0 0 0-1.66 0L2.6 6.08a1 1 0 0 0 0 1.83l8.58 3.91a2 2 0 0 0 1.66 0l8.58-3.9a1 1 0 0 0 0-1.83z",
    "M2 12a1 1 0 0 0 .58.91l8.6 3.91a2 2 0 0 0 1.65 0l8.58-3.9A1 1 0 0 0 22 12",
    "M2 17a1 1 0 0 0 .58.91l8.6 3.91a2 2 0 0 0 1.65 0l8.58-3.9A1 1 0 0 0 22 17",
];
/// Where the report's text keys start, past the conversation's rows.
const REPORT_AT: usize = 5_000_000;

/// One thread of the home, as its registry entry says.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub id: String,
    pub title: String,
    pub repo: String,
    pub branch: String,
    pub state: String,
    pub done: bool,
    pub report: Option<String>,
    /// The thread's Claude Code session, once its chat has started: what ties it to its live tab.
    pub session: Option<String>,
    /// The model its chat runs on, with its effort: "Opus 5.5 · Medium".
    pub model: Option<String>,
}

/// What a thread waits for, which the pane groups by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Needs,
    Working,
    Review,
    Done,
}

impl Group {
    const ALL: [Group; 4] = [Group::Needs, Group::Working, Group::Review, Group::Done];

    fn title(self) -> &'static str {
        match self {
            Group::Needs => "Needs you",
            Group::Working => "Working",
            Group::Review => "Ready for review",
            Group::Done => "Done",
        }
    }
}

thread_local! {
    /// The home's threads, oldest first, as of the last `refresh`.
    static ROWS: RefCell<Vec<Row>> = const { RefCell::new(Vec::new()) };
    /// The thread opened in the pane.
    static OPEN: RefCell<Option<String>> = const { RefCell::new(None) };
    /// What is typed in the steer field, and how the last send went.
    static STEER: RefCell<String> = const { RefCell::new(String::new()) };
    static NOTE: RefCell<Option<(&'static str, String)>> = const { RefCell::new(None) };
    /// The Done group is unfolded.
    static DONE_OPEN: Cell<bool> = const { Cell::new(false) };
}

/// The group of `row`: a thread marked done is done; one that waits on you (a permission, a question) needs you; one that runs, or
/// has yet to say, works; the rest ended its turn and wait for you to look.
pub fn group_of(row: &Row) -> Group {
    if row.done {
        Group::Done
    } else if row.state == "blocked" || thread_mail::asking(&row.id) {
        Group::Needs
    } else if matches!(row.state.as_str(), "working" | "starting") {
        Group::Working
    } else {
        Group::Review
    }
}

fn rows() -> Vec<Row> {
    ROWS.with(|rows| rows.borrow().clone())
}

/// Reads the registry again: when a thread's page rang that its entry changed, or a report or a question came. Only this
/// project chat's threads: another of the home's lists its own.
pub fn refresh() {
    let Some((home, chat)) = chat::with(|c| Some((c.home.clone()?, c.project_chat.clone()))) else { return };
    let read: Vec<Row> = threads::threads_of_chat(&home, &chat)
        .into_iter()
        .map(|(id, entry)| {
            let field = |name: &str| entry[name].as_str().unwrap_or_default().to_owned();
            Row {
                title: Some(field("title")).filter(|title| !title.is_empty()).unwrap_or_else(|| "Thread".to_owned()),
                repo: basename(&field("repo")).to_owned(),
                branch: field("branch"),
                state: field("state"),
                done: entry["done"] == true,
                report: entry["report"]["text"].as_str().map(str::to_owned),
                session: entry["session"].as_str().filter(|session| !session.is_empty()).map(str::to_owned),
                model: entry["model"].as_str().map(|model| match entry["effort"].as_str() {
                    Some(effort) => format!("{model} · {}", crate::view::effort_name(effort)),
                    None => model.to_owned(),
                }),
                id,
            }
        })
        .collect();
    OPEN.with(|open| {
        let mut open = open.borrow_mut();
        if open.as_ref().is_some_and(|id| !read.iter().any(|row| &row.id == id)) {
            *open = None;
        }
    });
    ROWS.with(|rows| *rows.borrow_mut() = read);
}

/// How many threads are open (not done) and how many need you.
fn counts() -> (usize, usize) {
    let rows = rows();
    let open = rows.iter().filter(|row| !row.done).count();
    (open, rows.iter().filter(|row| group_of(row) == Group::Needs).count())
}

/// How many open threads each repo (its folder's name) has, for the Context pane.
pub fn the_threads_by_repo() -> Vec<(String, usize)> {
    let mut counts: Vec<(String, usize)> = Vec::new();
    for row in rows().into_iter().filter(|row| !row.done) {
        match counts.iter_mut().find(|(name, _)| *name == row.repo) {
            Some((_, count)) => *count += 1,
            None => counts.push((row.repo, 1)),
        }
    }
    counts
}

/// The chip's words, "Threads 3 · 1 needs you", only as long as it needs. `tight` keeps to one count beside the chip's dot, as
/// the header's other buttons do: how many need you while any does (the dot is the warning's), else how many are open. Two bare
/// counts, "3 · 1", said nothing of which was which.
pub fn chip_text(open: usize, needs: usize, tight: bool) -> String {
    match (open, needs, tight) {
        (0, _, true) => String::new(),
        (open, 0, true) => open.to_string(),
        (_, needs, true) => needs.to_string(),
        (0, _, false) => "Threads".to_owned(),
        (open, 0, false) => format!("Threads {open}"),
        (open, needs, false) => format!("Threads {open} · {needs} needs you"),
    }
}

/// The header's button for this coordinator's threads: its text changes when a thread's state does and not otherwise. None for a
/// chat that is no coordinator and for a project with no threads yet.
pub fn chip(c: &Chat, tight: bool) -> Option<Node> {
    if c.home.is_none() || rows().is_empty() {
        return None;
    }
    let (open, needs) = counts();
    let working = rows().iter().any(|row| group_of(row) == Group::Working);
    let mut face = vec![icon(24, 2.0, &LAYERS).prop("size", 14)];
    if needs > 0 {
        face.push(Node::new("Dot").prop("tone", "warn"));
    } else if working {
        face.push(Node::new("Dot").prop("state", "working"));
    }
    let said = chip_text(open, needs, tight);
    if !said.is_empty() {
        face.push(text(said).prop("size", "small").prop("weight", "medium"));
    }
    let title = match needs {
        0 => format!("{} open", plural(open, "thread")),
        needs => format!("{} open, {needs} need you", plural(open, "thread")),
    };
    Some(pane::pane_button(c, Pane::Threads, "pane-threads", "Threads", &title, face))
}

/// The two panes of a coordinator, as a switch in the pane's head.
pub fn switch(c: &Chat) -> Node {
    let value = if c.pane == Some(Pane::Context) { "context" } else { "threads" };
    chips("Pane", &[("threads", "Threads"), ("context", "Context")], value, |picked| pane::show(if picked == "context" { Pane::Context } else { Pane::Threads })).segmented().key("pane-switch")
}

/// A click on a thread under the project in the sidebar shows this tab (Wings), which then hears the row's `select`.
pub fn listen() {
    wings_plugin::host::on_section_select(|select| {
        if let Some(thread) = select["thread"].as_str() {
            select_thread(thread);
        }
    });
}

/// Opens the pane on the thread `thread`, as a click on its row in the sidebar's Threads does.
fn select_thread(thread: &str) {
    let thread = thread.to_owned();
    refresh();
    OPEN.with(|open| *open.borrow_mut() = Some(thread));
    NOTE.with(|note| *note.borrow_mut() = None);
    pane::show(Pane::Threads);
}

fn open_thread(id: &str) {
    OPEN.with(|open| *open.borrow_mut() = Some(id.to_owned()));
    NOTE.with(|note| *note.borrow_mut() = None);
    chat::with(|_| ());
}

fn back() {
    OPEN.with(|open| *open.borrow_mut() = None);
    chat::with(|_| ());
}

/// The pane's subtitle and body: the list, or the thread opened.
pub fn body(c: &Chat) -> (String, Vec<Node>) {
    let opened = OPEN.with(|open| open.borrow().clone());
    match opened.and_then(|id| rows().into_iter().find(|row| row.id == id)) {
        Some(thread) => (thread.repo.clone(), detail(c, &thread)),
        None => {
            let (open, needs) = counts();
            let said = if open == 0 { String::new() } else { chip_text(open, needs, true) };
            (said, list_body())
        }
    }
}

fn list_body() -> Vec<Node> {
    let all = rows();
    if all.is_empty() {
        return vec![
            stack()
                .prop("gap", "xs")
                .key("threads-empty")
                .child(text("No threads yet").prop("weight", "strong"))
                .child(muted("When work needs a repo, this chat starts a thread in it, in its own worktree, and the thread shows here.").prop("size", "small")),
        ];
    }
    let mut groups = Vec::new();
    for group in Group::ALL {
        let mut in_group: Vec<&Row> = all.iter().filter(|row| group_of(row) == group).collect();
        if in_group.is_empty() {
            continue;
        }
        in_group.reverse();
        let count = in_group.len();
        let folded = group == Group::Done && !DONE_OPEN.get();
        let head = if group == Group::Done {
            let chevron = if folded { &icons::CHEVRON_RIGHT } else { &icons::CHEVRON_DOWN };
            let face = row().prop("gap", "xs").prop("align", "center").child(muted(format!("{} · {count}", group.title())).prop("size", "small").prop("weight", "medium")).child(icon(24, 2.0, chevron).prop("size", 12));
            list_button([face], || {
                DONE_OPEN.set(!DONE_OPEN.get());
                chat::with(|_| ());
            })
            .prop("label", if folded { "Show the done threads" } else { "Fold the done threads" })
            .key("threads-done-head")
        } else {
            muted(format!("{} · {count}", group.title())).prop("size", "small").prop("weight", "medium").key(format!("threads-head-{}", group.title()))
        };
        let items = (!folded).then(|| list().children(in_group.into_iter().map(|row| thread_row(row, group))));
        groups.push(stack().prop("gap", "xs").key(format!("threads-group-{}", group.title())).child(head).maybe(items));
    }
    vec![stack().prop("gap", "m").key("threads-list").children(groups)]
}

/// The mark of a thread: a spinner while it works, a dot in the tone of what it waits for otherwise.
fn mark(group: Group) -> Node {
    match group {
        Group::Working => spinner(),
        Group::Needs => Node::new("Dot").prop("tone", "warn"),
        Group::Review => Node::new("Dot").prop("tone", "info"),
        Group::Done => Node::new("Dot").prop("tone", "success"),
    }
}

/// Where a thread works and what runs it: its repo, its model and effort, then its branch, which is cut first.
fn place(thread: &Row) -> String {
    [thread.repo.as_str(), thread.model.as_deref().unwrap_or_default(), thread.branch.as_str()].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ")
}

fn thread_row(thread: &Row, group: Group) -> Node {
    let id = thread.id.clone();
    let face = [
        lead(mark(group)),
        stack().prop("gap", "none").prop("grow", true).child(text(thread.title.as_str()).prop("truncate", true).prop("title", thread.title.as_str())).child(muted(place(thread)).prop("size", "small").prop("truncate", true)),
    ];
    list_row(format!("thread-{}", thread.id), list_button(face, move || open_thread(&id)).prop("label", format!("{}, {}", thread.title, group.title())))
}

/// The tab of the thread open in the pane, while its chat is open in Wings: the live chat the pane draws in place of the report.
pub fn live_tab(c: &Chat) -> Option<u32> {
    let id = OPEN.with(|open| open.borrow().clone())?;
    let session = rows().into_iter().find(|row| row.id == id)?.session?;
    c.linked.iter().find(|tab| tab.session == session).map(|tab| tab.id)
}

fn detail(c: &Chat, thread: &Row) -> Vec<Node> {
    let group = group_of(thread);
    let (id_open, id_done) = (thread.id.clone(), thread.id.clone());
    let done = thread.done;
    let top = row()
        .prop("gap", "s")
        .prop("align", "center")
        .child(
            button("", "ghost", false, back)
                .prop("size", "sm")
                .prop("label", "Back to the threads")
                .child(row().prop("gap", "xs").prop("align", "center").child(icon(24, 2.0, &icons::CHEVRON_LEFT).prop("size", 14)).child(text("Threads").prop("size", "small")))
                .key("thread-back"),
        )
        .child(stack().prop("grow", true))
        .child(button("Open as tab", "outline", false, move || thread_mail::open(&id_open)).prop("size", "sm").prop("title", "Bring the thread's own chat forward").key("thread-open"))
        .child(button(if done { "Reopen" } else { "Mark done" }, "outline", false, move || set_done(&id_done, !done)).prop("size", "sm").key("thread-done"));
    let head = stack()
        .prop("gap", "none")
        .child(row().prop("gap", "s").prop("align", "center").child(lead(mark(group))).child(text(thread.title.as_str()).prop("weight", "strong").prop("truncate", true).prop("grow", true)))
        .child(muted(format!("{} · {}", place(thread), group.title())).prop("size", "small").prop("truncate", true));
    if let Some(tab) = live_tab(c) {
        // The thread's own page has the transcript, its ask cards and its composer, so the pane keeps only the head.
        return vec![stack().prop("gap", "m").prop("fill", true).key("thread-detail").child(top).child(head).child(tab_view(&tab.to_string()).prop("fill", true))];
    }
    let report = match &thread.report {
        Some(said) => stack().prop("gap", "xs").child(muted("Last report").prop("size", "small")).child(message_text(REPORT_AT, said, c)),
        None => muted("No report yet. It reports to this chat when its turn ends.").prop("size", "small"),
    };
    let ask = thread_mail::ask_of(&thread.id);
    vec![stack().prop("gap", "m").key("thread-detail").child(top).child(head).maybe(ask).child(report).child(steer_field())]
}

fn typed(text: String) {
    STEER.with(|steer| *steer.borrow_mut() = text);
    NOTE.with(|note| *note.borrow_mut() = None);
}

fn steer_field() -> Node {
    let value = STEER.with(|steer| steer.borrow().clone());
    let field = Node::new("Textarea")
        .prop("label", "Steer this thread")
        .prop("placeholder", "Steer this thread…")
        .prop("variant", "bare")
        .prop("rows", 2)
        .prop("submitOnEnter", true)
        .prop("value", value.as_str())
        .on("onChange", |event| typed(event["value"].as_str().unwrap_or_default().to_owned()))
        .on("onKeyDown", |event| {
            if event["key"] == "Enter" {
                send_steer();
            }
        });
    let send = button("Send", "default", false, send_steer).prop("size", "sm").prop("disabled", value.trim().is_empty()).key("thread-steer-send");
    let note = NOTE.with(|note| note.borrow().clone()).map(|(tone, said)| text(said).prop("size", "small").prop("tone", tone));
    card().prop("variant", "well").key("thread-steer").child(stack().prop("gap", "s").child(field).child(row().prop("gap", "s").prop("align", "center").child(stack().prop("grow", true).maybe(note)).child(send)))
}

/// A send of the steer field: the thread's page is told when it runs, and the message waits for it when it doesn't.
pub fn send_steer() {
    let Some((home, thread)) = chat::with(|c| c.home.clone()).zip(OPEN.with(|open| open.borrow().clone())) else { return };
    let said = STEER.with(|steer| std::mem::take(&mut *steer.borrow_mut()));
    let said = said.trim().to_owned();
    if said.is_empty() {
        return;
    }
    task::spawn(async move {
        let note = match threads::steer_thread(&home, &thread, &said, true).await {
            Ok(true) => ("muted", "Sent.".to_owned()),
            Ok(false) => ("muted", "Its chat isn't running: it gets this when it starts.".to_owned()),
            Err(why) => ("danger", why),
        };
        NOTE.with(|slot| *slot.borrow_mut() = Some(note));
        chat::with(|_| ());
    });
}

/// "Mark done" and "Reopen": the person's call, written on the thread's entry.
pub fn set_done(thread: &str, done: bool) {
    let Some(home) = chat::with(|c| c.home.clone()) else { return };
    let key = threads::thread_key(&home, thread);
    let mut entry = kv::get(&key);
    if entry.is_null() {
        return;
    }
    entry["done"] = json!(done);
    kv::set(&key, &entry);
    refresh();
    threads::changed();
}

/// Clears what a test left in this module.
#[cfg(test)]
pub fn reset() {
    ROWS.with(|rows| rows.borrow_mut().clear());
    OPEN.with(|open| *open.borrow_mut() = None);
    STEER.with(|steer| steer.borrow_mut().clear());
    NOTE.with(|note| *note.borrow_mut() = None);
    DONE_OPEN.set(false);
}

#[cfg(test)]
pub fn open_id() -> Option<String> {
    OPEN.with(|open| open.borrow().clone())
}

#[cfg(test)]
pub fn unfold_done() {
    DONE_OPEN.set(true);
}

#[cfg(test)]
pub fn type_steer(text: &str) {
    typed(text.to_owned());
}

#[cfg(test)]
pub fn the_rows() -> Vec<Row> {
    rows()
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use serde_json::{Value, json};
    use wings_plugin::{host, task::block_on, ui::tree_json};

    use super::*;
    use crate::session::Session;

    const HOME: &str = "/home/u/Wings Projects/Shop";

    type Calls = Rc<RefCell<Vec<(String, Value)>>>;

    fn entry(title: &str, repo: &str, state: &str, session: Option<&str>, created: u64) -> Value {
        json!({ "title": title, "repo": format!("/work/{repo}"), "branch": format!("claude/{repo}"), "state": state, "session": session, "created": created, "done": false })
    }

    /// A coordinator chat of the home with five threads: one of each group and one still starting.
    fn project() -> Calls {
        let calls: Calls = Rc::new(RefCell::new(Vec::new()));
        let kept = calls.clone();
        host::testing::answer(move |method, params| {
            kept.borrow_mut().push((method.to_owned(), params.clone()));
            match method {
                "tellPage" if params["name"] == "chat:s-web" => Ok(Value::Null),
                "tellPage" => Err("no page".into()),
                _ => Ok(crate::link::testing::answer(method, params).unwrap_or(Value::Null)),
            }
        });
        chat::with(|c| {
            (c.thread, c.opener) = (None, None);
            c.home = Some(HOME.into());
            c.project_chat = threads::FIRST.into();
            c.pane = None;
            c.session = Session::default();
            c.session.id = Some("coord-1".into());
        });
        reset();
        crate::thread_mail::set_asks(Vec::new());
        for (id, value) in [
            ("t1", entry("Web: Last order column", "shop-web", "working", Some("s-web"), 1)),
            ("t2", entry("Web: empty state", "shop-web", "blocked", Some("s-web2"), 2)),
            ("t3", {
                let mut api = entry("API: return last order", "shop-api", "idle", Some("s-api"), 3);
                api["report"] = json!({ "text": "GET /customers now returns lastOrderAt.", "at": 3 });
                api
            }),
            ("t4", {
                let mut done = entry("API: tests", "shop-api", "done", Some("s-api2"), 4);
                done["done"] = json!(true);
                done
            }),
            ("t5", entry("API: docs", "shop-api", "starting", None, 5)),
        ] {
            threads::kv::set(&threads::thread_key(HOME, id), &value);
        }
        refresh();
        calls
    }

    fn shown(node: Node) -> String {
        tree_json(node).to_string()
    }

    fn groups() -> Vec<(String, Group)> {
        the_rows().iter().map(|row| (row.id.clone(), group_of(row))).collect()
    }

    #[test]
    fn threads_are_grouped_by_what_they_need_and_an_ask_waiting_moves_one_to_needs_you() {
        project();
        assert_eq!(
            groups(),
            [("t1", Group::Working), ("t2", Group::Needs), ("t3", Group::Review), ("t4", Group::Done), ("t5", Group::Working)].map(|(id, group)| (id.to_owned(), group))
        );
        // A permission its page rang about puts a working thread under Needs you.
        crate::thread_mail::heard_ask(&json!({ "thread": "t1", "card": { "request": "r1", "tool": "Bash", "summary": "pnpm test" } }));
        assert_eq!(groups()[0].1, Group::Needs);
        let tree = shown(Node::new("Stack").children(list_body()));
        for words in ["Needs you · 2", "Working · 1", "Ready for review · 1", "Done · 1", "Spinner"] {
            assert!(tree.contains(words), "{words}: {tree}");
        }
        // The done ones are folded until asked for.
        assert!(!tree.contains("API: tests"), "{tree}");
        unfold_done();
        assert!(shown(Node::new("Stack").children(list_body())).contains("API: tests"));
    }

    #[test]
    fn each_project_chat_of_the_home_lists_only_the_threads_it_started() {
        project();
        let mut second = entry("Orders: history page", "shop-web", "working", Some("s-orders"), 6);
        second["chat"] = json!("c2");
        threads::kv::set(&threads::thread_key(HOME, "t6"), &second);
        refresh();
        let ids = || the_rows().into_iter().map(|row| row.id).collect::<Vec<_>>();
        // The threads from before, whose entries name no project chat, are the first's.
        assert_eq!(ids(), ["t1", "t2", "t3", "t4", "t5"]);
        chat::with(|c| c.project_chat = "c2".into());
        refresh();
        assert_eq!(ids(), ["t6"]);
        let face = chat::with(|c| shown(chip(c, false).expect("the chip")));
        assert!(face.contains("Threads 1") && !face.contains("needs you"), "{face}");
    }

    #[test]
    fn the_chip_counts_the_open_threads_and_says_who_needs_you_only_on_events() {
        assert_eq!([chip_text(3, 1, false), chip_text(3, 0, false), chip_text(0, 0, false)], ["Threads 3 · 1 needs you", "Threads 3", "Threads"]);
        // Tight, one count: the ones that need you while any does, beside the warning's dot.
        assert_eq!([chip_text(3, 1, true), chip_text(3, 0, true), chip_text(0, 0, true)], ["1", "3", ""]);
        project();
        let face = chat::with(|c| shown(chip(c, false).expect("the chip")));
        assert!(face.contains("Threads 4 · 1 needs you"), "the done one isn't open: {face}");
        threads::kv::set(&threads::thread_key(HOME, "t2"), &entry("Web: empty state", "shop-web", "working", Some("s-web2"), 2));
        // Nothing changes in the chip until the registry is read, which the rings do.
        assert!(chat::with(|c| shown(chip(c, false).unwrap())).contains("Threads 4 · 1 needs you"));
        refresh();
        let face = chat::with(|c| shown(chip(c, false).unwrap()));
        assert!(face.contains("Threads 4") && !face.contains("needs you"), "{face}");
        reset();
        assert!(chat::with(|c| chip(c, false)).is_none(), "no threads, no chip");
        project();
        chat::with(|c| c.home = None);
        assert!(chat::with(|c| chip(c, false)).is_none(), "a chat that is no coordinator has none");
    }

    #[test]
    fn steering_from_the_pane_tells_a_running_thread_and_queues_for_a_stopped_one() {
        let calls = project();
        let steer = |thread: &str, said: &str| {
            open_thread(thread);
            type_steer(said);
            send_steer();
            block_on(async {});
        };
        steer("t1", "Use the new endpoint.");
        let told: Vec<Value> = calls.borrow().iter().filter(|(method, _)| method == "tellPage").map(|(_, params)| params.clone()).collect();
        assert_eq!(told, [json!({ "name": "chat:s-web", "message": { "kind": "steer", "text": "Use the new endpoint.", "from": "person" }, "write": false })]);
        assert!(threads::kv::entries("steer/t1/").is_empty());
        // Its page isn't running: the message waits in storage, and a thread that never started has no page.
        steer("t3", "Rebase on main.");
        steer("t5", "Start with the docs.");
        assert_eq!(threads::kv::entries("steer/t3/").pop().map(|(_, queued)| queued), Some(json!({ "text": "Rebase on main.", "from": "person" })));
        assert_eq!(threads::kv::entries("steer/t5/").len(), 1);
        let note = chat::with(|c| shown(Node::new("Stack").children(detail(c, &the_rows()[4]))));
        assert!(note.contains("gets this when it starts"), "{note}");
        // The field is empty again, and an empty send does nothing.
        send_steer();
        block_on(async {});
        assert_eq!(threads::kv::entries("steer/").len(), 2);
    }

    #[test]
    fn mark_done_writes_done_on_the_entry_and_reopen_takes_it_back() {
        project();
        set_done("t3", true);
        assert_eq!(threads::kv::get(&threads::thread_key(HOME, "t3"))["done"], true);
        assert_eq!(groups()[2].1, Group::Done);
        set_done("t3", false);
        assert_eq!(threads::kv::get(&threads::thread_key(HOME, "t3"))["done"], false);
        assert_eq!(groups()[2].1, Group::Review);
        // The main hears that the registry changed, and makes the sidebar's Threads again.
        assert!(host::testing::take_broadcasts().iter().any(|message| message["name"] == threads::CHANGED), "the main hears that the registry changed");
    }

    #[test]
    fn a_click_on_a_thread_in_the_sidebar_opens_the_pane_on_it_with_its_report_ask_and_steer_field() {
        project();
        listen();
        crate::thread_mail::heard_ask(&json!({ "thread": "t3", "card": { "request": "r3", "tool": "Bash", "summary": "git push" } }));
        host::testing::deliver("sectionSelect", 0, &json!({ "thread": "t3" }));
        assert_eq!(chat::with(|c| c.pane), Some(Pane::Threads));
        assert_eq!(open_id().as_deref(), Some("t3"));
        let pane = chat::with(|c| shown(pane::panel(c).expect("the pane")));
        for words in ["API: return last order", "shop-api", "GET /customers now returns lastOrderAt.", "Allow", "Deny", "Steer this thread", "Mark done", "Open as tab", "Last report"] {
            assert!(pane.contains(words), "{words}: {pane}");
        }
        // A thread that isn't in the registry opens nothing it can show: the list.
        host::testing::deliver("sectionSelect", 0, &json!({ "thread": "gone" }));
        assert_eq!(open_id().as_deref(), Some("gone"));
        refresh();
        assert_eq!(open_id(), None);
    }

    /// Wings's list for this coordinator: a thread's chat in its repo's project, linked, and a browser tab it opened itself.
    fn hear_linked(session: &str, tab: u32) {
        let listed = vec![
            json!({ "tab": "7", "plugin": "browser", "view": "web", "title": "Cart", "icon": "globe", "own": false, "asked": 0, "viewTitle": "Browser" }),
            json!({ "tab": tab.to_string(), "plugin": "chat", "view": "chat", "title": "Web", "icon": "", "own": false, "asked": 0, "viewTitle": "Chat", "linked": true, "session": session, "project": "/work/shop-web" }),
        ];
        crate::browsing::heard(&listed);
    }

    #[test]
    fn a_linked_tab_stays_out_of_the_dock_and_a_thread_whose_session_it_has_draws_its_chat_in_the_pane() {
        project();
        chat::with(|c| c.opened.clear());
        hear_linked("s-web", 9);
        let ids = chat::with(|c| (c.opened.iter().map(|tab| tab.id).collect::<Vec<_>>(), c.linked.iter().map(|tab| tab.id).collect::<Vec<_>>()));
        assert_eq!(ids, (vec![7], vec![9]), "only the browser tab is the chat's to dock");
        assert!(chat::with(|c| crate::dock::items(c).iter().all(|item| *item != Pane::Tab(9))), "a linked tab never gets a dock item");
        let live = |thread: &str| {
            chat::with(|c| c.pane = Some(Pane::Threads));
            open_thread(thread);
            chat::with(|c| shown(pane::panel(c).expect("the pane")))
        };
        let pane = live("t1");
        assert!(pane.contains("\"tab\":\"9\"") && pane.contains("OpenedTab"), "the thread's chat is drawn in place: {pane}");
        for words in ["Back to the threads", "Open as tab", "Mark done", "Web: Last order column"] {
            assert!(pane.contains(words), "{words}: {pane}");
        }
        for left_out in ["Steer this thread", "Last report", "Allow"] {
            assert!(!pane.contains(left_out), "{left_out} is in the live chat: {pane}");
        }
        assert!(chat::with(|c| pane::width_of(c) > pane::NARROW), "the pane opens wide for a live chat");
        // Another thread, whose session no linked tab has, keeps the report, the ask and the steer field.
        let pane = live("t3");
        assert!(!pane.contains("OpenedTab"), "{pane}");
        for words in ["Last report", "Steer this thread"] {
            assert!(pane.contains(words), "{words}: {pane}");
        }
        // The tab closes: the thread that had one goes back to them.
        chat::with(|c| c.pane = Some(Pane::Threads));
        open_thread("t1");
        crate::browsing::heard(&[]);
        let pane = chat::with(|c| shown(pane::panel(c).expect("the pane")));
        assert!(!pane.contains("OpenedTab") && pane.contains("Steer this thread"), "{pane}");
    }
}

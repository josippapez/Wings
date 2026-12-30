//! Claude's checklist in the conversation, under the latest message: open while Claude works through it, one line once the
//! turn ends with some of it left. A list that got done goes into its turn's "Worked for" line (`done_in`). The header's
//! button jumps to it, and opens it again after that.

use wings_plugin::session_provider::{self as wire, TaskStatus};

/// What the agent's list doesn't say of itself: which turn it last changed in, and when each task ran.
#[derive(Debug, Default)]
pub struct Checklist {
    /// The conversation's newest entry when the list last changed.
    after: Option<String>,
    /// The list changed since `time` was last called.
    changed: bool,
    times: Vec<Time>,
}

#[derive(Debug)]
struct Time {
    id: String,
    text: String,
    /// In ms since the epoch.
    started: u64,
    ended: Option<u64>,
}

impl Checklist {
    /// The agent said its list, after the conversation's entry `after`.
    pub fn heard(&mut self, after: Option<&str>) {
        self.after = after.map(str::to_owned);
        self.changed = true;
    }

    /// Whether the list changed since the last call.
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    /// Keeps when each of `tasks` started and ended, as their statuses say at `now` (ms).
    pub fn time(&mut self, tasks: &[wire::Task], now: u64) {
        self.times.retain(|time| tasks.iter().any(|task| task.id == time.id && task.text == time.text && task.status != TaskStatus::Pending));
        for task in tasks {
            let known = self.times.iter_mut().find(|time| time.id == task.id);
            match (task.status, known) {
                (TaskStatus::Running, Some(time)) => time.ended = None,
                (TaskStatus::Running, None) => self.times.push(Time { id: task.id.clone(), text: task.text.clone(), started: now, ended: None }),
                (_, Some(time)) => time.ended = time.ended.or(Some(now)),
                _ => {}
            }
        }
    }

    fn time_of(&self, task: &wire::Task) -> Option<&Time> {
        self.times.iter().find(|time| time.id == task.id)
    }
}

#[cfg(feature = "chat")]
pub use view::*;

#[cfg(feature = "chat")]
mod view {
    use wings_plugin::{
        session_provider::{self as wire, TaskStatus},
        ui::{Node, card, icon, icons, list_button, muted, row, stack, text},
    };

    use crate::{
        chat::{self, Chat},
        view::{Work, lead, show_latest, took, turn_edge},
    };

    /// The most tasks listed at once.
    const LISTED: usize = 12;

    fn left(task: &wire::Task) -> bool {
        matches!(task.status, TaskStatus::Pending | TaskStatus::Running)
    }

    /// How many of `tasks` are done, as "2 of 5 done".
    pub fn count(tasks: &[wire::Task]) -> (usize, String) {
        let done = tasks.iter().filter(|task| task.status == TaskStatus::Done).count();
        (done, format!("{done} of {}", tasks.len()))
    }

    /// The row the list last changed after.
    fn changed_at(c: &Chat) -> Option<usize> {
        let after = c.session.conversation.index_of(c.session.checklist.after.as_deref()?)?;
        c.session.conversation.entries[..=after].iter().rev().find_map(|entry| c.session.place_of_entry(entry.id()))
    }

    /// Whether Claude works on the list now: it changed in the turn under way. A list left over from an earlier turn isn't
    /// opened in one that has nothing to do with it.
    fn under_way(c: &Chat) -> bool {
        c.session.working && changed_at(c).is_some_and(|at| !c.session.rows_in(at + 1..).any(|(_, row)| turn_edge(&row)))
    }

    /// Open while Claude works on it, unless you folded it. Else shut, unless you opened it since it last changed.
    fn is_open(c: &Chat) -> bool {
        if under_way(c) { !c.todos_folded } else { c.todos_opened.is_some() && c.todos_opened == c.session.checklist.after }
    }

    fn set_open(c: &mut Chat, open: bool) {
        if under_way(c) {
            c.todos_folded = !open;
        } else {
            c.todos_opened = if open { c.session.checklist.after.clone() } else { None };
        }
    }

    /// The header's button: goes to the list, or folds it when you are at it already.
    pub fn show() {
        chat::with(|c| {
            let there = c.until.is_none() && !c.scrolled_up && is_open(c);
            set_open(c, !there);
            if !there {
                show_latest(c);
            }
        });
    }

    /// The list under the latest message. None with no list, and with a done one that no turn is at work on.
    pub fn under_latest(c: &Chat) -> Option<Node> {
        let tasks = &c.session.conversation.tasks;
        let (now, open) = (under_way(c), is_open(c));
        if tasks.is_empty() || !(now || open || tasks.iter().any(left)) {
            return None;
        }
        let (done, said) = count(tasks);
        let next = tasks.iter().find(|task| task.status == TaskStatus::Running).or_else(|| tasks.iter().find(|task| left(task)));
        let said = match next.filter(|_| !open) {
            Some(task) => format!("{said} done · {}", words(task)),
            None => format!("{said} done"),
        };
        let mark = (!open).then(|| lead(if done == tasks.len() { check() } else { ring() }));
        let head = row()
            .prop("gap", "s")
            .prop("align", "center")
            .prop("grow", true)
            .maybe(mark)
            .child(text("Tasks").prop("weight", "medium").prop("size", "small"))
            .child(muted(said.as_str()).prop("size", "small").prop("truncate", true).prop("grow", open).prop("title", said.as_str()))
            .child(icon(24, 2.0, if open { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }).prop("size", 12).prop("tone", "muted"));
        let head = list_button([head], move || chat::with(|c| set_open(c, !open))).prop("title", if open { "Fold the tasks" } else { "Show the tasks" });
        Some(match open {
            true => card().prop("variant", "plain").child(stack().prop("gap", "xs").child(head).children(rows(tasks, |task| time(c, task, now)))),
            false => head,
        }
        .key("tasks"))
    }

    /// How many tasks the finished turn of `work` got done, when it finished the list, and the tasks.
    pub fn done_in<'a>(c: &'a Chat, work: &Work) -> Option<&'a [wire::Task]> {
        let tasks = &c.session.conversation.tasks;
        let finished = !tasks.iter().any(left) && tasks.iter().any(|task| task.status == TaskStatus::Done);
        // The list may be made right after the message the turn starts with, before the first row of its work.
        let turn = c.session.walk().before(work.start).unwrap_or(0)..work.worked;
        (finished && changed_at(c).is_some_and(|at| turn.contains(&at))).then_some(tasks)
    }

    /// The tasks of a finished turn's open work, under its line.
    pub fn done_rows(c: &Chat, tasks: &[wire::Task]) -> Node {
        stack().prop("gap", "xs").children(rows(tasks, |task| time(c, task, false)))
    }

    /// How long a done task took, or how long the one under way has run.
    fn time(c: &Chat, task: &wire::Task, now: bool) -> Option<Node> {
        let time = c.session.checklist.time_of(task)?;
        match (task.status, time.ended) {
            (TaskStatus::Done, Some(ended)) => Some(ended.saturating_sub(time.started)).filter(|ms| *ms >= 1000).map(|ms| muted(took(ms))),
            (TaskStatus::Running, _) if now && time.started > 0 => Some(muted("").prop("since", time.started)),
            _ => None,
        }
    }

    /// A line for each of `tasks`, with its `time` at the end. A long list leaves out what is done, which its head counts.
    pub fn rows(tasks: &[wire::Task], time: impl Fn(&wire::Task) -> Option<Node>) -> Vec<Node> {
        let listed: Vec<&wire::Task> = if tasks.len() > LISTED && tasks.iter().any(left) { tasks.iter().filter(|task| left(task)).collect() } else { tasks.iter().collect() };
        let more = listed.len().saturating_sub(LISTED);
        let lines = listed.into_iter().take(LISTED).map(|task| {
            let said = words(task);
            let said = text(said).prop("size", "small").prop("truncate", true).prop("grow", true).prop("title", said);
            let (mark, said) = match task.status {
                TaskStatus::Done => (check(), said.prop("tone", "muted")),
                TaskStatus::Running => (Node::new("Spinner"), said.prop("weight", "medium")),
                TaskStatus::Pending => (ring(), said),
                // Claude Code drops a task rather than cancel it; another agent's cancelled one is muted, with a cross.
                TaskStatus::Cancelled => (icon(24, 2.0, &icons::CLOSE).prop("size", 13).prop("tone", "muted"), said.prop("tone", "muted")),
            };
            crate::view::inset(row().prop("gap", "s").prop("align", "center").prop("grow", true).child(lead(mark)).child(said).maybe(time(task).map(|time| time.prop("size", "small")))).key(format!("task-{}", task.id))
        });
        lines.chain((more > 0).then(|| crate::view::inset(muted(format!("{more} more")).prop("size", "small")).key("tasks-more"))).collect()
    }

    /// What a task reads as: while it runs, in its own wording for that.
    fn words(task: &wire::Task) -> &str {
        task.active.as_deref().filter(|_| task.status == TaskStatus::Running).unwrap_or(&task.text)
    }

    fn check() -> Node {
        icon(24, 2.6, &icons::CHECK).prop("size", 13).prop("tone", "success")
    }

    /// An empty circle, for what is still to do.
    fn ring() -> Node {
        icon(24, 2.0, &["M12 3.5a8.5 8.5 0 1 0 0 17a8.5 8.5 0 1 0 0-17"]).prop("size", 13).prop("tone", "muted")
    }
}

#[cfg(all(test, feature = "chat"))]
mod tests {
    use serde_json::{Value, json};
    use wings_plugin::ui::tree_json;

    use super::*;
    use crate::{chat, session::Session, view::chat_page};

    fn user(said: &str) -> Value {
        json!({ "type": "user", "uuid": format!("u-{said}"), "message": { "role": "user", "content": said } })
    }

    fn reply(said: &str) -> Value {
        json!({ "type": "assistant", "message": { "id": format!("m-{said}"), "content": [{ "type": "text", "text": said }] } })
    }

    fn done() -> Value {
        json!({ "type": "result", "subtype": "success", "is_error": false, "duration_ms": 9_000, "num_turns": 1, "result": "" })
    }

    /// Claude's list of three tasks with the statuses `said`, from its TodoWrite call `id`.
    fn list(id: &str, said: [&str; 3]) -> Value {
        let todos: Vec<Value> = ["Find it", "Fix it", "Test it"].iter().zip(said).map(|(text, status)| json!({ "content": text, "activeForm": format!("Now {text}"), "status": status })).collect();
        json!({ "type": "assistant", "message": { "id": format!("m-{id}"), "content": [{ "type": "tool_use", "id": id, "name": "TodoWrite", "input": { "todos": todos } }] } })
    }

    fn hear(lines: &[Value], working: bool) {
        chat::with(|c| {
            lines.iter().for_each(|line| c.session.take_in(line));
            c.session.working = working;
        });
    }

    fn fresh() {
        chat::with(|c| {
            (c.session, c.todos_folded, c.todos_opened, c.until, c.scrolled_up, c.pane) = (Session::default(), false, None, None, false, None);
            c.session.now = 1_000_000;
        });
    }

    fn shown() -> Option<String> {
        chat::with(|c| under_latest(c)).map(|node| tree_json(node).to_string())
    }

    fn page() -> String {
        chat::with(|c| tree_json(chat_page(c)).to_string())
    }

    #[test]
    fn the_list_is_open_under_the_latest_message_while_claude_works_on_it_and_one_line_once_the_turn_ends() {
        fresh();
        hear(&[user("Fix the total"), list("l1", ["completed", "in_progress", "pending"]), reply("Found it")], true);
        let page_ = page();
        let place = |said: &str| page_.find(said).unwrap_or_else(|| panic!("no {said:?} in {page_}"));
        assert!(place("\"Found it") < place("Now Fix it") && place("Test it") < place("\"Working\""), "{page_}");
        let open = shown().unwrap();
        assert!(open.contains("Find it") && open.contains("Now Fix it") && open.contains("Test it") && open.contains("Spinner"), "{open}");
        hear(&[done()], false);
        let line = shown().unwrap();
        assert!(line.contains("1 of 3 done · Now Fix it") && !line.contains("Test it") && !line.contains("Spinner"), "{line}");
    }

    #[test]
    fn a_list_that_got_done_goes_into_its_turns_line_which_opens_to_the_tasks() {
        fresh();
        hear(&[user("Fix the total"), reply("On it"), list("l1", ["completed", "completed", "completed"]), reply("Fixed"), done()], false);
        assert_eq!(shown(), None);
        let page_ = page();
        assert!(page_.contains("Worked for 9s · 3 tasks done") && !page_.contains("Test it"), "{page_}");
        let key = chat::with(|c| {
            let walk = c.session.walk();
            let answer = walk.within(0, walk.end).rev().find(|at| crate::view::work_before(c, &walk, *at).is_some()).unwrap();
            crate::view::work_key(c, &crate::view::work_before(c, &walk, answer).unwrap())
        });
        chat::toggle_work(&key);
        assert!(page().contains("Test it"), "opened, it lists them");
        chat::toggle_work(&key);
        // The next turn, with nothing to do with it, leaves it there.
        hear(&[user("Thanks. What else?"), reply("Looking")], true);
        assert_eq!(shown(), None);
        assert!(page().contains("3 tasks done"));
    }

    /// Claude often leaves a list unfinished and goes on to something else: it stood open under every message after that.
    #[test]
    fn a_list_left_unfinished_is_one_line_in_a_later_turn_until_claude_goes_on_with_it() {
        fresh();
        hear(&[user("Fix the total"), list("l1", ["completed", "pending", "pending"]), reply("Which one?"), done(), user("Another thing first"), reply("Sure")], true);
        let line = shown().unwrap();
        assert!(line.contains("1 of 3 done · Fix it") && !line.contains("Test it"), "{line}");
        hear(&[list("l2", ["completed", "in_progress", "pending"])], true);
        assert!(shown().unwrap().contains("Test it"));
    }

    #[test]
    fn the_headers_button_goes_to_the_list_and_folds_it_when_you_are_there() {
        fresh();
        hear(&[user("Fix the total"), list("l1", ["completed", "completed", "completed"]), reply("Fixed"), done()], false);
        chat::with(|c| c.scrolled_up = true);
        show();
        assert!(shown().unwrap().contains("Test it"), "a done list opens again");
        assert!(!chat::with(|c| c.scrolled_up), "at the latest message, where it is");
        show();
        assert_eq!(shown(), None);
        // While Claude works, folding it lasts.
        hear(&[user("Again"), list("l2", ["completed", "in_progress", "pending"])], true);
        show();
        assert!(!shown().unwrap().contains("Test it"));
        hear(&[list("l3", ["completed", "completed", "in_progress"])], true);
        assert!(!shown().unwrap().contains("Fix it"));
    }

    #[test]
    fn a_done_task_says_how_long_it_took_and_the_one_under_way_counts() {
        fresh();
        let at = |time: &str, mut line: Value| {
            line["timestamp"] = time.into();
            line
        };
        // Read back from a transcript, whose lines say when they were written.
        hear(&[
            user("Fix the total"),
            at("2026-12-30T10:00:00.000Z", list("l1", ["in_progress", "pending", "pending"])),
            at("2026-12-30T10:01:20.000Z", list("l2", ["completed", "in_progress", "pending"])),
        ], true);
        let open = shown().unwrap();
        let started = wings_plugin::format::parse_time("2026-12-30T10:01:20.000Z").unwrap() as u64;
        assert!(open.contains("1m 20s") && open.contains(&format!("\"since\":{started}")), "{open}");
        // Another list under the same numbers starts over.
        let mut other = Checklist::default();
        let task = |text: &str, status| wire::Task { id: "1".into(), text: text.into(), status, active: None };
        other.time(&[task("A", TaskStatus::Running)], 1_000);
        other.time(&[task("B", TaskStatus::Running)], 5_000);
        assert_eq!(other.times.iter().map(|time| (time.text.as_str(), time.started)).collect::<Vec<_>>(), [("B", 5_000)]);
    }

    #[test]
    fn a_long_list_shows_what_is_left_and_counts_the_rest() {
        let task = |n: usize| wire::Task { id: n.to_string(), text: format!("Task {n}."), status: if n < 5 { TaskStatus::Done } else { TaskStatus::Pending }, active: None };
        let tasks: Vec<wire::Task> = (0..20).map(task).collect();
        let said: String = rows(&tasks, |_| None).into_iter().map(|row| tree_json(row).to_string()).collect();
        assert!(!said.contains("Task 4.") && said.contains("Task 5.") && said.contains("Task 16.") && !said.contains("Task 17.") && said.contains("3 more"), "{said}");
    }
}

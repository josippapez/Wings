//! The Helpers strip, pinned above the message box: the helpers (Task and Agent calls) of the turn under way, and any still
//! running from an earlier one. Folded it is one line, "Helpers · 2 working · 1 needs you"; open it lists them under "Needs
//! you" and "Working", each a one-line row of a mark, the helper's name, what it does now (or what it found) and its time.
//! The finished ones are one line, "Finished · 10 · 1 failed", that a click unfolds into their rows. When nothing works or
//! needs you any more the strip folds again by itself. A click on a row opens the helper's conversation in the sidebar, as
//! the Open on its call does.
//!
//! Nothing here moves on a timer: a working helper's mark is a `Spinner` and its time a text with `since`, which the app
//! draws in its layers (`.claude/rules/moving-parts.md`). A finished helper's time is how long it took, fixed.
//!
//! "Needs you" is a helper whose call auto mode blocked and you haven't allowed or dismissed (`Blocked::helper`), or that Claude
//! Code asks you to allow (`Ask::helper`, from the request's `agent_id` or the call it names). Its row has the card under it
//! with the buttons the Live stack's blocked card and the conversation's permission card have, and the group shows also while
//! the strip is folded: the card is nowhere else. Several scroll inside the group (`NEEDS_HEIGHT`).

use std::cell::Cell;

use wings_plugin::{
    format::truncate,
    ui::{Node, button, card, icon, icons, muted, row, scroll_within, spinner, stack, text},
};

use crate::{
    chat::{self, Chat},
    session::{Item, Tool, doing},
    view,
};

/// Lucide's `users`, on the strip's header when nothing works.
const USERS: [&str; 4] = ["M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2", "M9 11a4 4 0 1 0 0-8a4 4 0 0 0 0 8z", "M22 21v-2a4 4 0 0 0-3-3.87", "M16 3.13a4 4 0 0 1 0 7.75"];
/// How tall the open list is at most, in points: about four rows. Past it the list scrolls inside.
const LIST_HEIGHT: u32 = 120;
/// How tall the cards of several helpers that need you are at most, in points: one whole and part of the next, which says
/// there are more. Six at full height ran past the window's foot and took the message box with them.
const NEEDS_HEIGHT: u32 = 300;
/// The most helpers of earlier turns an opened strip lists when this turn has none.
const HELPERS_LISTED: usize = 10;
/// The most of a result's first line a row shows.
const RESULT_KEPT: usize = 120;

thread_local! {
    /// Whether the strip is open. It starts folded: the header already says what needs you.
    static OPEN: Cell<bool> = const { Cell::new(false) };
    /// Whether the finished helpers are listed, or only the one line that counts them.
    static FINISHED_OPEN: Cell<bool> = const { Cell::new(false) };
    /// Whether a helper worked or needed you when the strip was last drawn, to fold it when that stops.
    static ACTIVE: Cell<bool> = const { Cell::new(false) };
}

/// Whether the strip is open.
pub fn is_open() -> bool {
    OPEN.get()
}

/// The header's helpers pill: fold or unfold the strip.
pub fn toggle() {
    OPEN.set(!OPEN.get());
}

/// Unfold or fold the finished helpers' rows.
fn toggle_finished() {
    FINISHED_OPEN.set(!FINISHED_OPEN.get());
}

/// Fold the strip, and the finished helpers in it, when the last helper that worked or needed you has stopped. Opened again
/// afterwards, by a click or the header's pill, it stays open.
pub fn settle(c: &Chat) {
    let active = turn_lines(c).iter().any(|line| matches!(line.phase, Phase::Working | Phase::Needs));
    if ACTIVE.get() && !active {
        OPEN.set(false);
        FINISHED_OPEN.set(false);
    }
    ACTIVE.set(active);
}

/// Where a helper stands, in the order the groups are listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Needs,
    Working,
    Done,
    Failed,
}

/// One helper's row.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    /// The id of the call that started it.
    pub id: String,
    pub title: String,
    pub phase: Phase,
    /// What it does now, what it asks to do, or the first line of what it found or why it stopped.
    pub doing: String,
    /// While it works or waits: when that began (ms), which the app counts up from.
    pub since: Option<u64>,
    /// Once it ended: how long it took (ms).
    pub took: Option<u64>,
    /// For a helper that needs you: what it waits for.
    pub need: Option<Need>,
}

/// What a helper that needs you waits for, by where its card's state is kept.
#[derive(Debug, Clone, PartialEq)]
pub enum Need {
    /// The block at this place in `Session::blocked`.
    Block(usize),
    /// The permission request with this id.
    Ask(String),
}

/// The helpers the strip lists: those the turn under way started, and any that still run from before it.
pub fn lines(c: &Chat) -> Vec<Line> {
    settle(c);
    let lines = turn_lines(c);
    // The header's pill counts every helper of the session: opened by it with none in this turn, the strip lists the newest.
    if lines.is_empty() && OPEN.get() {
        return c.session.helper_calls().rev().take(HELPERS_LISTED).map(|tool| line_of(tool, c)).collect::<Vec<_>>().into_iter().rev().collect();
    }
    lines
}

/// The helpers of the turn under way and those still running, whether the strip is open or not.
fn turn_lines(c: &Chat) -> Vec<Line> {
    let turn = c.session.turn_helper_ids();
    c.session.helper_calls().filter(|tool| view::subagent_runs(tool, c) || turn.contains(&tool.id.as_str()) || need_of(tool, c).is_some()).map(|tool| line_of(tool, c)).collect()
}

fn line_of(tool: &Tool, c: &Chat) -> Line {
    let sub = c.session.subagents.get(&tool.id).filter(|sub| sub.started > 0);
    let task = c.session.tasks.iter().find(|task| !task.call.is_empty() && task.call == tool.id);
    let running = view::subagent_runs(tool, c);
    let ended = task.and_then(|task| task.ended.as_deref());
    let interrupted = task.is_none() && c.session.was_interrupted(tool);
    let failed = interrupted || task.map_or(matches!(tool.output, Some((_, true))), |_| matches!(ended, Some("failed" | "killed" | "stopped")));
    let need = need_of(tool, c);
    let title = if tool.summary.is_empty() { "Subagent".to_owned() } else { tool.summary.clone() };
    let began = task.filter(|task| task.started > 0).map(|task| task.started).or(sub.map(|sub| sub.started));
    let took = match (task.filter(|task| task.ended.is_some() && task.started > 0), sub) {
        (Some(task), _) => Some(task.ended_at.saturating_sub(task.started)),
        (None, Some(sub)) => Some(sub.last.saturating_sub(sub.started)),
        (None, None) => None,
    }
    .filter(|ms| *ms >= 1000);
    let (phase, doing, since) = match (&need, running, failed) {
        (Some((_, said, at)), _, _) => (Phase::Needs, asks(said), Some(*at)),
        (None, true, _) => (Phase::Working, working(tool, c), began),
        (None, false, true) => (Phase::Failed, found(tool, "Failed", interrupted, ended), None),
        (None, false, false) => (Phase::Done, found(tool, "Done", false, ended), None),
    };
    Line { id: tool.id.clone(), title, phase, doing, since, took: if matches!(phase, Phase::Done | Phase::Failed) { took } else { None }, need: need.map(|(need, ..)| need) }
}

/// What the helper that the call `tool` started waits for you to do, its words ("Bash pnpm test") and when that began (ms): a call
/// auto mode blocked, else a permission request. A request Claude Code has withdrawn is no longer open, so it isn't one.
fn need_of(tool: &Tool, c: &Chat) -> Option<(Need, String, u64)> {
    if let Some((at, blocked)) = crate::blocked::waiting_on(&c.session, &tool.id) {
        return Some((Need::Block(at), blocked.summary.clone(), blocked.at));
    }
    c.session.items.iter().find_map(|item| match item {
        Item::Ask(ask) if ask.helper.as_deref() == Some(tool.id.as_str()) && ask.answer.is_none() && c.session.conversation.requests.iter().any(|open| open.id == ask.request) => Some((Need::Ask(ask.request.clone()), format!("{} {}", ask.tool, ask.summary).trim().to_owned(), ask.asked)),
        _ => None,
    })
}

/// What a blocked call asks to do, from its summary ("Bash pnpm test"): "Asks to run pnpm test".
fn asks(summary: &str) -> String {
    match summary.strip_prefix("Bash ").or_else(|| summary.strip_prefix("PowerShell ")) {
        Some(command) => format!("Asks to run {}", truncate(command, RESULT_KEPT)),
        None if summary.is_empty() => "Asks to go on".to_owned(),
        None => format!("Asks to use {}", truncate(summary, RESULT_KEPT)),
    }
}

/// What a helper that works does now: its own status when Claude Code writes one, else the newest tool of its own session
/// ("Reading subagents.rs"), else the tool `task_progress` last named.
fn working(tool: &Tool, c: &Chat) -> String {
    let seen = c.session.meter.agents.get(&tool.id);
    if let Some(said) = seen.and_then(|seen| seen.summary.clone()) {
        return said;
    }
    let newest = c.session.subagents.get(&tool.id).and_then(|sub| {
        sub.items.iter().rev().find_map(|item| match item {
            Item::Tool(call) => Some(doing(&call.name, &call.summary)),
            _ => None,
        })
    });
    newest.or_else(|| seen.and_then(|seen| seen.last_tool.clone())).unwrap_or_else(|| "Starting".to_owned())
}

/// What a helper that ended found, or why it stopped: the first line of its result, unless that is only Claude Code's receipt
/// for a background start; else `plain`.
fn found(tool: &Tool, plain: &str, interrupted: bool, ended: Option<&str>) -> String {
    if interrupted {
        return "Stopped: Claude Code ended before it answered".to_owned();
    }
    let line = tool
        .output
        .as_ref()
        .map(|(output, _)| output.as_str())
        .filter(|output| !output.starts_with("Async agent launched"))
        .and_then(|output| output.lines().map(str::trim).find(|line| !line.is_empty()))
        .map(|line| truncate(line, RESULT_KEPT));
    match (line, ended) {
        (Some(line), _) => line,
        (None, Some("stopped" | "killed")) => "Stopped".to_owned(),
        (None, _) => plain.to_owned(),
    }
}

/// The header's words: "2 working · 1 needs you · 3 finished", only the parts that aren't zero.
pub fn summary(lines: &[Line]) -> String {
    let count = |phase: Phase| lines.iter().filter(|line| line.phase == phase).count();
    let mut parts = Vec::new();
    for (phase, word) in [(Phase::Working, "working"), (Phase::Needs, "needs you"), (Phase::Done, "finished"), (Phase::Failed, "failed")] {
        match count(phase) {
            0 => {}
            n => parts.push(format!("{n} {word}")),
        }
    }
    parts.join(" · ")
}

/// The strip, over the message box, when the turn has helpers.
pub fn strip(c: &Chat) -> Option<Node> {
    let lines = lines(c);
    if lines.is_empty() {
        return None;
    }
    let open = OPEN.get();
    let working = lines.iter().any(|line| line.phase == Phase::Working);
    let needs = lines.iter().any(|line| line.phase == Phase::Needs);
    let lead = match (working, needs) {
        (true, _) => spinner(),
        (false, true) => Node::new("Dot").prop("tone", "info"),
        _ => icon(24, 2.0, &USERS).prop("size", 13).prop("tone", "muted"),
    };
    let chevron = if open { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_UP };
    let said = summary(&lines);
    let line = row()
        .prop("gap", "m")
        .prop("align", "center")
        .prop("grow", true)
        .child(view::lead(lead))
        .child(text("Helpers").prop("weight", "strong").prop("size", "small"))
        .child(muted(said.clone()).prop("size", "small").prop("truncate", true).prop("grow", true))
        .child(icon(24, 2.0, chevron).prop("size", 12).prop("tone", "muted"));
    let head = wings_plugin::ui::list_button([line], toggle)
        .prop("grow", true)
        .prop("label", if open { "Fold the helpers" } else { "Show the helpers" })
        .prop("title", if open { "Fold the list of helpers" } else { "List the helpers" })
        .key("helpers-head");
    // The turn's Stop, which sat beside "Waiting on 2 subagents" in the conversation, stays one press away while the helpers run.
    let stop = c.session.waiting_on_subagents().map(|_| button("Stop", "outline", false, chat::stop).prop("size", "sm").key("helpers-stop"));
    let header = row().prop("gap", "s").prop("align", "center").child(head).maybe(stop);
    let mut inside = stack().prop("gap", "s").child(header);
    // What needs you shows folded too: its buttons are nowhere else.
    inside = inside.maybe(needs_group(&lines, c));
    if open {
        inside = inside.maybe(groups(&lines, c));
    }
    Some(card().prop("variant", "plain").key("helpers").child(inside))
}

/// The group of helpers that need you: each row has the card with the buttons under it. None when no helper does.
fn needs_group(lines: &[Line], c: &Chat) -> Option<Node> {
    let mine: Vec<&Line> = lines.iter().filter(|line| line.phase == Phase::Needs).collect();
    if mine.is_empty() {
        return None;
    }
    let label = view::inset(muted(format!("Needs you · {}", mine.len())).prop("size", "small")).key("helpers-group-Needs you");
    let cards = mine.iter().map(|line| {
        let card = line.need.as_ref().and_then(|need| match need {
            Need::Block(at) => c.session.blocked.get(*at).map(|blocked| crate::blocked::framed_card_of(*at, blocked, "helper-blocked")),
            Need::Ask(request) => c.session.items.iter().find_map(|item| match item {
                Item::Ask(ask) if ask.request == *request => view::ask_node(ask, c),
                _ => None,
            }),
        });
        stack().prop("gap", "xs").child(row_of(line, c)).maybe(card.map(|card| view::inset(stack().prop("grow", true).child(card)))).key(format!("helper-needs-{}", line.id))
    });
    let cards = stack().prop("gap", "xs").children(cards);
    // One card stays whole: a long one, as an edit's diff, has its buttons at its foot.
    let cards = if mine.len() > 1 { scroll_within(NEEDS_HEIGHT, [cards]).key("helpers-needs-list") } else { cards };
    Some(stack().prop("gap", "xs").child(label).child(cards).key("helpers-needs"))
}

/// The open list: the working helpers under a small muted label, then the finished ones as one line that unfolds into their
/// rows. None when it has no rows.
fn groups(lines: &[Line], c: &Chat) -> Option<Node> {
    let mut body: Vec<Node> = Vec::new();
    let working: Vec<&Line> = lines.iter().filter(|line| line.phase == Phase::Working).collect();
    if !working.is_empty() {
        body.push(view::inset(muted(format!("Working · {}", working.len())).prop("size", "small")).key("helpers-group-Working"));
        body.extend(working.into_iter().map(|line| row_of(line, c)));
    }
    // The helper that ended last first: that is the one you look for.
    let finished: Vec<&Line> = lines.iter().rev().filter(|line| matches!(line.phase, Phase::Done | Phase::Failed)).collect();
    if !finished.is_empty() {
        let open = FINISHED_OPEN.get();
        body.push(finished_line(&finished, open));
        if open {
            body.extend(finished.into_iter().map(|line| row_of(line, c)));
        }
    }
    (!body.is_empty()).then(|| scroll_within(LIST_HEIGHT, [stack().prop("gap", "xs").children(body)]).key("helpers-list"))
}

/// "Finished · 10 · 1 failed", a button that unfolds the finished helpers' rows.
fn finished_line(finished: &[&Line], open: bool) -> Node {
    let failed = finished.iter().filter(|line| line.phase == Phase::Failed).count();
    let mut said = format!("Finished · {}", finished.len());
    if failed > 0 {
        said.push_str(&format!(" · {failed} failed"));
    }
    // `aria-expanded` has the app draw the twisty.
    wings_plugin::ui::list_button([muted(said).prop("size", "small")], toggle_finished)
        .prop("aria-expanded", open)
        .prop("label", if open { "Fold the finished helpers" } else { "List the finished helpers" })
        .key("helpers-group-Finished")
}

/// One helper on one line: its mark, its name, what it does or found (nothing for a bare "Done") and its time at the end.
fn row_of(line: &Line, c: &Chat) -> Node {
    let mark = match line.phase {
        Phase::Working => spinner(),
        Phase::Needs => Node::new("Dot").prop("tone", "info"),
        Phase::Done => icon(24, 2.0, &icons::CHECK).prop("size", 13).prop("tone", "success"),
        Phase::Failed => icon(24, 2.0, &icons::CLOSE).prop("size", 13).prop("tone", "danger"),
    };
    let title = text(line.title.as_str()).prop("weight", "strong").prop("size", "small").prop("truncate", true).prop("title", line.title.as_str());
    let said = line.doing.trim();
    let doing = (!said.is_empty() && !(line.phase == Phase::Done && said == "Done")).then(|| muted(said).prop("size", "small").prop("truncate", true).prop("grow", true).prop("title", said).prop("shimmer", line.phase == Phase::Working));
    let age = match (line.since, line.took) {
        (Some(since), _) => Some(muted("").prop("since", since)),
        (None, Some(ms)) => Some(muted(view::took(ms))),
        (None, None) => None,
    }
    .map(|age| age.prop("size", "small"));
    let mut content = row().prop("gap", "m").prop("align", "center").child(view::lead(mark)).child(title);
    content = match doing {
        Some(doing) => content.child(doing),
        // Nothing to say: a spacer keeps the time at the end.
        None => content.child(stack().prop("grow", true)),
    };
    content = content.maybe(age);
    let key = format!("helper-{}", line.id);
    let id = line.id.clone();
    if crate::subagent_relay::can_open(c, &line.id) {
        wings_plugin::ui::list_button([content], move || crate::tasks_view::open_subagent(&id)).prop("title", "Its conversation, in the sidebar").key(key)
    } else {
        view::inset(content).key(key)
    }
}

/// Each listed helper's name and phase.
#[cfg(test)]
fn phases(c: &Chat) -> Vec<(String, Phase)> {
    lines(c).into_iter().map(|line| (line.title, line.phase)).collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::session::Session;

    fn hear(session: &mut Session, line: serde_json::Value) {
        session.hear(&line);
    }

    fn call(session: &mut Session, id: &str, title: &str) {
        hear(session, json!({ "type": "assistant", "parent_tool_use_id": null, "message": { "content": [{ "type": "tool_use", "id": id, "name": "Agent", "input": { "description": title, "prompt": "go" } }] } }));
    }

    fn within(session: &mut Session, id: &str, message: serde_json::Value) {
        hear(session, json!({ "type": "assistant", "parent_tool_use_id": id, "message": message }));
    }

    fn result(session: &mut Session, id: &str, text: &str, failed: bool) {
        hear(session, json!({ "type": "user", "parent_tool_use_id": null, "message": { "content": [{ "type": "tool_result", "tool_use_id": id, "is_error": failed, "content": text }] } }));
    }

    fn drawn(session: Session) -> Vec<Line> {
        chat::with(|c| {
            c.session = session;
            lines(c)
        })
    }

    #[test]
    fn a_working_helper_says_the_tool_it_runs_and_a_finished_one_the_first_line_of_its_result() {
        let mut session = Session::default();
        hear(&mut session, json!({ "type": "user", "message": { "role": "user", "content": "Look at the cart" } }));
        call(&mut session, "h1", "Find where the session file is written");
        call(&mut session, "h2", "List the discount tests");
        call(&mut session, "h3", "Audit the discount code");
        within(&mut session, "h1", json!({ "content": [{ "type": "tool_use", "id": "t1", "name": "Read", "input": { "file_path": "/repo/src/subagents.rs" } }] }));
        result(&mut session, "h2", "\n\nFound 4 tests in 2 files\nsecond line", false);
        result(&mut session, "h3", "Could not read the folder", true);
        let lines = drawn(session);
        let seen: Vec<_> = lines.iter().map(|line| (line.title.as_str(), line.phase, line.doing.as_str())).collect();
        assert_eq!(
            seen,
            [
                ("Find where the session file is written", Phase::Working, "Reading subagents.rs"),
                ("List the discount tests", Phase::Done, "Found 4 tests in 2 files"),
                ("Audit the discount code", Phase::Failed, "Could not read the folder"),
            ]
        );
        assert_eq!(summary(&lines), "1 working · 1 finished · 1 failed");
        assert_eq!(summary(&lines[..1]), "1 working");
    }

    #[test]
    fn the_strip_lists_the_turn_under_way_and_a_helper_still_running_from_before_it() {
        let mut session = Session::default();
        hear(&mut session, json!({ "type": "user", "message": { "role": "user", "content": "First" } }));
        call(&mut session, "old_done", "Done earlier");
        result(&mut session, "old_done", "ok", false);
        call(&mut session, "old_run", "Still running");
        hear(&mut session, json!({ "type": "user", "message": { "role": "user", "content": "Second" } }));
        call(&mut session, "now", "This turn");
        let titles: Vec<_> = drawn(session).into_iter().map(|line| line.title).collect();
        assert_eq!(titles, ["Still running", "This turn"]);
    }

    const AUTO: &str = "Permission for this action was denied by the Claude Code auto mode classifier. Reason: [Unrequested Process]. If you have other tasks that don't depend on this action, continue working on those.";

    fn bash_in(session: &mut Session, helper: &str, id: &str, command: &str, result: &str, failed: bool) {
        within(session, helper, json!({ "content": [{ "type": "tool_use", "id": id, "name": "Bash", "input": { "command": command } }] }));
        hear(session, json!({ "type": "user", "parent_tool_use_id": helper, "message": { "content": [{ "type": "tool_result", "tool_use_id": id, "is_error": failed, "content": result }] } }));
    }

    #[test]
    fn a_helper_whose_call_auto_mode_blocked_needs_you_until_it_is_allowed() {
        let mut session = Session::default();
        session.now = 9_000;
        hear(&mut session, json!({ "type": "user", "message": { "role": "user", "content": "Run the tests" } }));
        call(&mut session, "h1", "Run the plugin tests");
        call(&mut session, "h2", "Check the cart");
        bash_in(&mut session, "h1", "b1", "pnpm test", AUTO, true);
        let lines = drawn(session);
        let seen: Vec<_> = lines.iter().map(|line| (line.phase, line.doing.as_str(), line.since)).collect();
        assert_eq!(seen, [(Phase::Needs, "Asks to run pnpm test", Some(9_000)), (Phase::Working, "Starting", None)]);
        assert_eq!(summary(&lines), "1 working · 1 needs you");
        // Allowed: it is a working helper again.
        chat::with(|c| c.session.blocked[0].allowed = Some(10_000));
        assert_eq!(chat::with(|c| phases(c)), [("Run the plugin tests".to_owned(), Phase::Working), ("Check the cart".to_owned(), Phase::Working)]);
    }

    /// A page that takes a running Claude Code over hears the live set again, but not the `task_started` that names each
    /// agent's call: the helper counted as finished, and left the strip at your next message.
    #[test]
    fn a_background_helper_still_works_after_the_chat_is_taken_over() {
        let transcript = [
            json!({ "type": "user", "uuid": "u1", "message": { "role": "user", "content": "First" } }),
            json!({ "type": "assistant", "uuid": "a1", "message": { "content": [{ "type": "tool_use", "id": "h1", "name": "Agent", "input": { "description": "Survey the parser", "prompt": "go", "run_in_background": true } }] } }),
            json!({ "type": "user", "uuid": "r1", "message": { "content": [{ "type": "tool_result", "tool_use_id": "h1", "content": "Async agent launched successfully." }] },
                "toolUseResult": { "isAsync": true, "status": "async_launched", "agentId": "a1b2c3d4e5f60718a" } }),
            json!({ "type": "user", "uuid": "u2", "message": { "role": "user", "content": "Second" } }),
        ];
        let live = json!({ "type": "system", "subtype": "background_tasks_changed", "tasks": [{ "task_id": "a1b2c3d4e5f60718a", "task_type": "local_agent", "description": "Survey the parser", "start_time": 4_000 }] });
        let note = crate::reattach::Note { lasting: vec![live], ..Default::default() };
        let mut session = Session::default();
        session.now = 90_000;
        crate::reattach::rebuild(&mut session, &transcript, Some(&note), &[], true);
        assert_eq!(drawn(session).into_iter().map(|line| (line.title, line.phase, line.since)).collect::<Vec<_>>(), [("Survey the parser".to_owned(), Phase::Working, Some(4_000))]);
    }

    /// The block Claude Code's own `permission_denied` line lists (it can come before the helper's failed result) names its helper too.
    #[test]
    fn a_block_listed_from_the_denial_line_names_its_helper_as_well() {
        let mut session = Session::default();
        session.now = 9_000;
        hear(&mut session, json!({ "type": "user", "message": { "role": "user", "content": "Run the tests" } }));
        call(&mut session, "h1", "Run the plugin tests");
        hear(&mut session, json!({ "type": "system", "subtype": "task_started", "task_id": "a1b2c3d4e5f60718a", "tool_use_id": "h1", "description": "x", "task_type": "local_agent" }));
        bash_in(&mut session, "h1", "b1", "pnpm test", "ok, running", false);
        hear(&mut session, json!({ "type": "system", "subtype": "permission_denied", "tool_name": "Bash", "tool_use_id": "b1", "agent_id": "a1b2c3d4e5f60718a", "decision_reason_type": "classifier", "decision_reason": "No", "message": "m" }));
        assert_eq!(session.blocked.len(), 1);
        assert_eq!(drawn(session).iter().map(|line| line.phase).collect::<Vec<_>>(), [Phase::Needs]);
    }

    #[test]
    fn the_strip_is_a_header_and_opens_into_groups_with_a_spinner_and_a_counting_time() {
        let mut session = Session::default();
        session.now = 5_000;
        hear(&mut session, json!({ "type": "user", "message": { "role": "user", "content": "Look" } }));
        call(&mut session, "h1", "Find it");
        within(&mut session, "h1", json!({ "content": [{ "type": "text", "text": "Reading" }] }));
        call(&mut session, "h2", "Done one");
        result(&mut session, "h2", "All good", false);
        let (folded, open) = chat::with(|c| {
            c.session = session;
            OPEN.set(false);
            let folded = wings_plugin::ui::tree_json(strip(c).unwrap()).to_string();
            OPEN.set(true);
            let open = wings_plugin::ui::tree_json(strip(c).unwrap()).to_string();
            OPEN.set(false);
            (folded, open)
        });
        assert!(folded.contains("1 working · 1 finished") && !folded.contains("Find it"), "{folded}");
        assert!(open.contains("Working · 1") && open.contains("Finished · 1") && !open.contains("Needs you"), "{open}");
        assert!(open.contains("Spinner") && open.contains("since"), "{open}");
    }

    fn strip_text(session: Session, open: bool) -> String {
        chat::with(|c| {
            c.session = session;
            OPEN.set(open);
            let said = wings_plugin::ui::tree_json(strip(c).unwrap()).to_string();
            OPEN.set(false);
            said
        })
    }

    /// `n` finished helpers ("Helper 0" ... ), the second one failed, and one working helper if `working`.
    fn finished_session(n: usize, working: bool) -> Session {
        let mut session = Session::default();
        hear(&mut session, json!({ "type": "user", "message": { "role": "user", "content": "Survey it" } }));
        for i in 0..n {
            let id = format!("f{i}");
            call(&mut session, &id, &format!("Helper {i}"));
            match i {
                1 => result(&mut session, &id, "Could not read the folder", true),
                2 => result(&mut session, &id, "Found 4 tests in 2 files", false),
                _ => result(&mut session, &id, "", false),
            }
        }
        if working {
            call(&mut session, "w1", "Still going");
        }
        session
    }

    #[test]
    fn the_finished_helpers_are_one_line_that_counts_them_until_it_is_unfolded() {
        let folded = strip_text(finished_session(10, true), true);
        assert!(folded.contains("Finished · 10 · 1 failed") && folded.contains("Still going"), "{folded}");
        assert!(!folded.contains("Helper 3") && !folded.contains("Found 4 tests"), "{folded}");
        // The line unfolds them: each one line, a bare "Done" left unsaid, a result after its title.
        FINISHED_OPEN.set(true);
        let unfolded = strip_text(finished_session(10, true), true);
        FINISHED_OPEN.set(false);
        assert!(unfolded.contains("Helper 3") && unfolded.contains("Found 4 tests in 2 files") && unfolded.contains("Could not read the folder"), "{unfolded}");
        assert!(!unfolded.contains("\"Done\""), "a bare Done is not shown: {unfolded}");
        assert!(!unfolded.contains("ListRow"), "a row is one line, with no detail under its title: {unfolded}");
    }

    #[test]
    fn the_strip_folds_by_itself_when_nothing_works_or_needs_you_and_opens_again_by_a_click() {
        chat::with(|c| {
            c.session = finished_session(3, true);
            OPEN.set(true);
            assert!(strip(c).is_some() && is_open(), "a helper works: it stays open");
            // The last helper ends.
            result(&mut c.session, "w1", "ok", false);
            assert!(strip(c).is_some());
            assert!(!is_open(), "nothing works: folded");
            toggle();
            assert!(strip(c).is_some() && is_open(), "opened again, it stays open");
            OPEN.set(false);
        });
    }

    /// The block is only in the strip, whose row has the buttons of the permission card, also while the strip is folded.
    #[test]
    fn a_helpers_block_is_only_in_the_strip_with_the_buttons_of_the_permission_card() {
        let mut session = Session::default();
        session.now = 9_000;
        hear(&mut session, json!({ "type": "user", "message": { "role": "user", "content": "Run the tests" } }));
        call(&mut session, "h1", "Run the plugin tests");
        bash_in(&mut session, "h1", "b1", "git status --short", AUTO, true);
        let folded = strip_text(session, false);
        assert!(folded.contains("Needs you · 1") && folded.contains("Asks to run git status --short"), "{folded}");
        for label in ["Allow and retry", "Always allow", "Dismiss"] {
            assert!(folded.contains(label), "{label}: {folded}");
        }
        chat::with(|c| {
            assert!(!crate::blocked::any(c) && crate::blocked::waiting(c) == 0);
            // Allowed or dismissed, it is no longer in the strip's Needs you.
            c.session.blocked[0].dismissed = true;
            assert!(lines(c).iter().all(|line| line.phase == Phase::Working));
        });
    }

    /// Six cards at full height ran past the window's foot: the last ones couldn't be answered, and the message box was gone.
    #[test]
    fn the_cards_of_several_helpers_that_need_you_scroll_under_their_label() {
        let strip_of = |helpers: usize| {
            let mut session = Session::default();
            session.now = 9_000;
            hear(&mut session, json!({ "type": "user", "message": { "role": "user", "content": "Run the tests" } }));
            for i in 0..helpers {
                call(&mut session, &format!("h{i}"), &format!("Helper {i}"));
                bash_in(&mut session, &format!("h{i}"), &format!("b{i}"), &format!("make part{i}"), AUTO, true);
            }
            chat::with(|c| {
                c.session = session;
                OPEN.set(false);
                wings_plugin::ui::tree_json(strip(c).unwrap())
            })
        };
        fn scroll(node: &serde_json::Value) -> Option<&serde_json::Value> {
            if node["type"] == "Scroll" { Some(node) } else { node["children"].as_array()?.iter().find_map(scroll) }
        }
        let six = strip_of(6);
        let list = scroll(&six).expect("a list that scrolls");
        assert_eq!(list["props"]["maxHeight"], NEEDS_HEIGHT);
        let inside = list.to_string();
        assert!((0..6).all(|i| inside.contains(&format!("Asks to run make part{i}"))));
        assert_eq!(inside.matches(r#""text":"Allow and retry""#).count(), 6);
        assert!(!inside.contains("Needs you · 6") && six.to_string().contains("Needs you · 6"), "the label stays in view");
        // One alone is whole, with its buttons.
        assert!(scroll(&strip_of(1)).is_none());
    }

    /// Claude Code's permission request carries the call it is about (`tool_use_id`) and, for a subagent's, `agent_id`: that
    /// ties the card to the helper, which then needs you, with the card's buttons in its row and no card at the conversation's foot.
    #[test]
    fn a_permission_card_a_helper_triggers_is_that_helpers_needs_you_row() {
        let mut session = Session::default();
        session.now = 9_000;
        hear(&mut session, json!({ "type": "user", "message": { "role": "user", "content": "Run the tests" } }));
        call(&mut session, "h1", "Run the plugin tests");
        call(&mut session, "h2", "Check the cart");
        hear(&mut session, json!({ "type": "system", "subtype": "task_started", "task_id": "a1b2c3d4e5f60718a", "tool_use_id": "h1", "description": "x", "task_type": "local_agent" }));
        within(&mut session, "h1", json!({ "content": [{ "type": "tool_use", "id": "b1", "name": "Bash", "input": { "command": "make check" } }] }));
        within(&mut session, "h2", json!({ "content": [{ "type": "tool_use", "id": "b2", "name": "Bash", "input": { "command": "make cart" } }] }));
        // By the call alone, and by the subagent's id.
        hear(&mut session, json!({ "type": "control_request", "request_id": "r1", "request": { "subtype": "can_use_tool", "tool_name": "Bash", "tool_use_id": "b2", "input": { "command": "make cart" } } }));
        hear(&mut session, json!({ "type": "control_request", "request_id": "r2", "request": { "subtype": "can_use_tool", "tool_name": "Bash", "tool_use_id": "other", "agent_id": "a1b2c3d4e5f60718a", "input": { "command": "make check" } } }));
        // One of the chat's own.
        hear(&mut session, json!({ "type": "control_request", "request_id": "r3", "request": { "subtype": "can_use_tool", "tool_name": "Bash", "tool_use_id": "own", "input": { "command": "make own" } } }));
        let owners: Vec<_> = session.items.iter().filter_map(|item| if let Item::Ask(ask) = item { Some((ask.request.as_str(), ask.helper.as_deref())) } else { None }).collect();
        assert_eq!(owners, [("r1", Some("h2")), ("r2", Some("h1")), ("r3", None)]);
        let (lines, page, strip) = chat::with(|c| {
            c.session = session;
            OPEN.set(false);
            (lines(c), wings_plugin::ui::tree_json(crate::view::chat_page(c)).to_string(), wings_plugin::ui::tree_json(strip(c).unwrap()).to_string())
        });
        let seen: Vec<_> = lines.iter().map(|line| (line.title.as_str(), line.phase, line.doing.as_str())).collect();
        assert_eq!(seen, [("Run the plugin tests", Phase::Needs, "Asks to run make check"), ("Check the cart", Phase::Needs, "Asks to run make cart")]);
        assert!(strip.contains("Needs you · 2") && strip.contains("Don't allow") && strip.contains("make cart") && !strip.contains("make own"), "{strip}");
        // The conversation keeps only its own card.
        assert_eq!(page.matches("Don't allow").count(), 3, "the chat's own card, and the strip's two");
        assert_eq!(page.matches("make own").count(), 1, "only the chat's own card shows it");
    }
}

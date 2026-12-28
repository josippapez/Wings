//! What a command has printed so far, while it runs and its line is open: Claude Code is asked for its end once a second,
//! and never while no running command is open or this page is out of sight. A command is known to Claude Code as a task about
//! 3 seconds in (`Session::printing`), so nothing shows before that. A subagent's page has its chat ask.

use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
};

use wings_plugin::{
    host, pages, task,
    ui::{Node, muted, stack},
};

use crate::{
    chat::{self, Chat},
    code_view,
    session::Tool,
    subagent_tab,
};

/// How often an open command's output is read.
const EVERY_MS: u32 = 1_000;
/// How long after a click or a line the page has been built again, so `DRAWN` says what is open now.
const BUILT_MS: u32 = 50;

thread_local! {
    /// The running commands the page shows open, by call, as it was last built.
    static DRAWN: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// The commands whose output showed while they ran.
    static WATCHED: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
    static FOLLOWING: Cell<bool> = const { Cell::new(false) };
}

/// The page starts to be built.
pub fn start_page() {
    DRAWN.with(|drawn| drawn.borrow_mut().clear());
}

/// What the open command `tool` has printed so far, as `view::body` shows what it printed once it ends: the same block in the
/// same place. None for a call that doesn't run, isn't a command, or runs where the page can't ask Claude Code.
pub fn block(tool: &Tool, c: &Chat) -> Option<Node> {
    let asks = subagent_tab::with(subagent_tab::Tab::asks).unwrap_or_else(|| c.input.as_ref().is_some_and(|input| input.session().is_none()));
    if !asks || !crate::session::is_command(&tool.name) || !c.session.runs(tool) {
        return None;
    }
    DRAWN.with(|drawn| drawn.borrow_mut().push(tool.id.clone()));
    let Some(output) = c.session.printed(&tool.id) else {
        return Some(muted("Waiting for output").prop("size", "small"));
    };
    WATCHED.with(|watched| watched.borrow_mut().insert(tool.id.clone()));
    let key = code_view::output_key(&tool.id);
    let shown = code_view::tail_block(&key, output.whole_lines(), "");
    if !(output.truncated && code_view::is_open(&key)) {
        return Some(shown);
    }
    let cut = muted(format!("The last 8 KB of the {} KB it has printed. The rest shows when it ends.", output.bytes.div_ceil(1024)));
    Some(stack().prop("gap", "xs").child(cut.prop("size", "small")).child(shown))
}

/// Whether you saw the call `id` print while it ran: its output then stays where it is when it ends, and what the chat makes
/// of it goes under it.
pub fn watched(id: &str) -> bool {
    WATCHED.with(|watched| watched.borrow().contains(id))
}

/// Reads what the open running commands print for as long as there are any. Called when that may have changed: a click that
/// opens something, a command Claude Code can be asked about, this page back in sight.
pub fn follow() {
    if FOLLOWING.replace(true) {
        return;
    }
    task::spawn(async {
        host::sleep(BUILT_MS).await;
        while host::focused() && read() {
            host::sleep(EVERY_MS).await;
        }
        FOLLOWING.set(false);
    });
}

/// Asks for the output of each open running command whose last answer has come. False when there is none to follow.
fn read() -> bool {
    let open = DRAWN.with(|drawn| drawn.borrow().clone());
    if let Some(chat) = subagent_tab::with(|tab| crate::subagents::chat_page(&tab.session)) {
        if !open.is_empty() {
            drop(pages::tell(&chat, &crate::subagents::read_message(&open), false));
        }
        return !open.is_empty();
    }
    read_for(&open)
}

/// Asks Claude Code for the output of those of `calls` whose last answer has come. False when it knows none of them.
pub fn read_for(calls: &[String]) -> bool {
    let (asked, input) = chat::with(|c| (c.session.read_printing(calls), c.input.clone()));
    let (Some(lines), Some(input)) = (asked, input) else {
        return false;
    };
    if !lines.is_empty() {
        // A failed read says nothing: the command's own result is on its way or Claude Code is gone, which the chat says.
        task::spawn(async move { drop(input.write(&lines).await) });
    }
    true
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use serde_json::{Value, json};
    use wings_plugin::ui::tree_json;

    use super::*;
    use crate::chat::with;

    type Calls = Rc<RefCell<Vec<(String, Value)>>>;

    fn chat_running(command: &str) -> Calls {
        let calls = Calls::default();
        let kept = calls.clone();
        host::testing::answer(move |method, params| {
            kept.borrow_mut().push((method.to_owned(), params.clone()));
            Ok(Value::Null)
        });
        let process = host::spawn("claude", &[], "/work/shop", "", |_| {});
        with(|c| {
            c.session = crate::session::Session::default();
            c.open_outputs.clear();
            c.open_steps.clear();
            c.input = Some(process.input().into());
            c.session.send("Run the tests.", &[], 1, 1);
        });
        hear(json!({ "type": "assistant", "timestamp": "2026-11-25T06:00:00.000Z", "message": { "id": "m1", "content": [{ "type": "tool_use", "id": "b1", "name": "Bash", "input": { "command": command } }] } }));
        calls
    }

    fn hear(line: Value) {
        with(|c| c.session.hear(&line));
    }

    fn started() {
        hear(json!({ "type": "system", "subtype": "task_started", "task_id": "t1", "tool_use_id": "b1", "is_backgrounded": false, "task_type": "local_bash" }));
    }

    fn printed(text: &str, bytes: u64) {
        hear(json!({ "type": "control_response", "response": { "subtype": "success", "request_id": "task-output-t1",
            "response": { "output": text, "total_bytes": bytes, "truncated": bytes > text.len() as u64, "task_id": "t1" } } }));
    }

    fn page() -> String {
        with(|c| tree_json(crate::view::chat_page(c)).to_string())
    }

    /// The page as Wings has it after its timers fired: built, then every wait over.
    fn second() -> String {
        crate::view::view();
        host::testing::fire_timers();
        host::testing::settle();
        page()
    }

    fn reads(calls: &Calls) -> usize {
        calls.borrow().iter().filter(|(method, params)| method == "processWrite" && params["text"].as_str().unwrap().contains("get_task_output")).count()
    }

    fn open_command() {
        with(|c| {
            let first = c.session.items.iter().position(|item| matches!(item, crate::session::Item::Tool(_))).unwrap();
            c.open_steps.insert(c.step_key(first));
            c.open_outputs.insert("b1".into());
        });
        follow();
        host::testing::settle();
    }

    #[test]
    fn an_open_running_command_shows_what_it_prints_and_its_result_takes_the_same_block() {
        let calls = chat_running("pnpm test src/cart");
        open_command();
        let shown = second();
        assert!(shown.contains("Waiting for output") && shown.contains("\"since\":1795586400000"), "{shown}");
        assert_eq!(reads(&calls), 0, "Claude Code doesn't know it as a task yet");
        started();
        follow();
        host::testing::settle();
        second();
        assert_eq!(reads(&calls), 1);
        second();
        assert_eq!(reads(&calls), 1, "one read at a time");
        let lines = |n: usize| (1..=n).map(|at| format!("case {at}.\n")).collect::<String>();
        printed(&lines(23), lines(23).len() as u64);
        let shown = second();
        assert!(shown.contains("Show 3 earlier lines") && shown.contains("case 23.") && !shown.contains("case 3."), "{shown}");
        assert!(!shown.contains("Waiting for output"));
        assert_eq!(reads(&calls), 2);
        // Past 8 KB the first line is cut: it is left out.
        printed(&format!("half a line\n{}", lines(3)), 90_000);
        let shown = second();
        assert!(!shown.contains("half a line") && shown.contains("case 3."), "{shown}");
        let asked = reads(&calls);
        hear(json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "tool_use_id": "b1", "content": format!("{}Tests  24 passed (24)\n", lines(24)) }] } }));
        let shown = second();
        assert!(shown.contains("Show 5 earlier lines") && shown.contains("case 24."), "{shown}");
        second();
        assert_eq!(reads(&calls), asked, "nothing is asked once it ended");
        let under = shown.rsplit("24 passed (24)").next().unwrap();
        assert!(under.contains("24 passed"), "the summary goes under what you were reading: {under}");
    }

    #[test]
    fn nothing_is_asked_while_no_running_command_is_open() {
        let calls = chat_running("pnpm test src/cart");
        started();
        follow();
        host::testing::settle();
        for _ in 0..3 {
            assert!(!second().contains("Waiting for output"));
        }
        assert_eq!(reads(&calls), 0);
        // Opened, it is read, and shut again it isn't.
        open_command();
        second();
        assert_eq!(reads(&calls), 1);
        printed("one\n", 4);
        with(|c| c.open_outputs.clear());
        second();
        second();
        assert_eq!(reads(&calls), 1);
        assert!(!FOLLOWING.get(), "the timer stopped");
    }

    #[test]
    fn a_read_that_fails_keeps_what_was_shown_and_says_nothing() {
        let calls = chat_running("make");
        started();
        open_command();
        second();
        printed("one\n", 4);
        second();
        hear(json!({ "type": "control_response", "response": { "subtype": "error", "request_id": "task-output-t1", "error": "No task found with ID: t1" } }));
        let (shown, asked) = (second(), reads(&calls));
        assert!(shown.contains("one") && !shown.contains("No task found"), "{shown}");
        second();
        assert_eq!(reads(&calls), asked, "a task Claude Code no longer has isn't asked for again");
    }
}

//! What makes "Allow and retry" certain. From your click until the call has run again, Claude Code asks this chat before every
//! call, and the chat allows exactly the one you did, once. It is the `PreToolUse` callback a program that runs Claude Code
//! may register (https://code.claude.com/docs/en/agent-sdk/hooks), registered by a second `initialize` only while something
//! waits, so no other call is slowed. What it allows skips auto mode's review, for any tool and any command, while a deny or
//! ask rule and the sandbox still hold (all measured on 2.1.358). A message alone only tells the classifier what you meant,
//! and the retry could be blocked again. A mod can't allow a call here: Claude Code's own guard, on Team and Enterprise
//! logins and managed computers, ignores its allow.
//!
//! The agent that made the call hears that you allowed it: this chat's Claude by the message `blocked.rs` always sent, a
//! subagent straight from the mod (`direct.rs`), with no turn of the main agent. In a session without the mod, the message
//! goes to this chat's Claude.

use std::collections::VecDeque;

use serde_json::{Value, json};

use crate::blocked::{self, Blocked};
use crate::session::{Outgoing, Provider, Request, Session, WriteId, answer_callback, ask, encode_all};

/// How long what you allowed waits for its call to run again (ms): a subagent hears you only at its next step, after a build
/// or a test run it may be in.
pub const KEPT_FOR: u64 = 10 * 60 * 1000;

/// The callback's id, as Claude Code names it when it asks.
pub const CALLBACK: &str = "wings-pass";

/// How many calls are remembered whole: auto mode blocks one right after it is made.
const CALLS_KEPT: usize = 64;

/// What the chat knows of the calls it may allow.
#[derive(Debug, Default)]
pub struct Passes {
    /// Whether Claude Code asks the chat before each call now.
    pub asking: bool,
    /// The last calls the agents made, by id, newest last: what each says (`said_by`).
    calls: VecDeque<(String, Value)>,
    /// What Claude Code asked and the chat hasn't answered yet: the request, the call, and whether you allowed it.
    answers: Vec<(String, String, bool)>,
}

/// What makes a call of `tool` with `input` the one it is: its whole input, or for a shell command the command and whether it
/// asks to leave the sandbox, as a retry may describe it in other words.
fn said_by(tool: &str, input: &Value) -> Value {
    match input["command"].as_str() {
        Some(command) if matches!(tool, "Bash" | "PowerShell") => json!([tool, command.trim(), input["dangerouslyDisableSandbox"] == true]),
        _ => json!([tool, input]),
    }
}

/// The calls that are `blocked`'s run again: as the agent made it, or as a hook of yours wrote it, which the refusal quotes to
/// the agent. None for one the chat no longer remembers or whose card didn't show you all of it: your message goes alone, and
/// auto mode reviews the retry.
fn calls_of(session: &Session, blocked: &Blocked) -> Vec<Value> {
    let Some((_, call)) = session.passes.calls.iter().find(|(id, call)| *id == blocked.tool_id && on_show(blocked, call)) else {
        return Vec::new();
    };
    let refusals = session.refusals.iter().chain(session.subagents.values().flat_map(|sub| &sub.refusals));
    let hooked = refusals.filter(|refusal| refusal.tool_id == blocked.tool_id).filter_map(|refusal| refusal.hooked.as_deref()).map(|command| {
        let mut call = call.clone();
        call[1] = command.trim().into();
        call
    });
    std::iter::once(call.clone()).chain(hooked).collect()
}

/// Whether `blocked`'s card shows all that `call` says: not a long command or input, what a file edit writes, or a command that
/// asked to leave the sandbox.
fn on_show(blocked: &Blocked, call: &Value) -> bool {
    let said = blocked::said(blocked);
    if said.chars().count() > blocked::SHOWN {
        return false;
    }
    match &call[1] {
        Value::String(command) => said.trim() == command && call[2] != true,
        input => {
            let said = format!("\n{said}\n");
            input.as_object().is_some_and(|fields| {
                fields.iter().all(|(name, value)| {
                    let value = value.as_str().map_or_else(|| value.to_string(), |text| text.trim().to_owned());
                    said.starts_with(&format!("\n{value}\n")) || said.contains(&format!("\n{name}: {value}\n"))
                })
            })
        }
    }
}

/// Whether `blocked` still waits at `now` (ms) for the call you allowed to run again.
fn waits(blocked: &Blocked, now: u64) -> bool {
    !blocked.pass.is_empty() && blocked.allowed.is_some_and(|at| now.saturating_sub(at) < KEPT_FOR)
}

/// Takes in what a line says of the agents' calls: each as it is made, Claude Code asking about one, and that one you allowed
/// has run.
pub fn heard(session: &mut Session, line: &Value) {
    if line["type"] == "control_request" && line["request"]["subtype"] == "hook_callback" && line["request"]["callback_id"] == CALLBACK {
        return asked(session, line);
    }
    if !matches!(line["type"].as_str(), Some("assistant" | "user")) {
        return;
    }
    for block in line["message"]["content"].as_array().into_iter().flatten() {
        match block["type"].as_str() {
            Some("tool_use") => {
                let (Some(id), Some(tool)) = (block["id"].as_str(), block["name"].as_str()) else { continue };
                let calls = &mut session.passes.calls;
                if !calls.iter().any(|(kept, _)| kept == id) {
                    calls.push_back((id.to_owned(), said_by(tool, &block["input"])));
                    if calls.len() > CALLS_KEPT {
                        calls.pop_front();
                    }
                }
            }
            Some("tool_result") => ended(session, block),
            _ => {}
        }
    }
}

/// Claude Code asks about a call before it runs: yes to one you allowed the agent that makes it, which is then the call run
/// again, and no answer to any other, which goes on as it would have.
fn asked(session: &mut Session, line: &Value) {
    let (Some(request), input) = (line["request_id"].as_str(), &line["request"]["input"]) else {
        return;
    };
    let id = input["tool_use_id"].as_str().unwrap_or_default();
    let call = said_by(input["tool_name"].as_str().unwrap_or_default(), &input["tool_input"]);
    // The call that started the subagent that makes this one, none for this chat's own.
    let helper = match input["agent_id"].as_str() {
        Some(agent) => session.agents.call_of(agent).map(|call| Some(call.to_owned())),
        None => Some(None),
    };
    let now = session.now;
    let blocked = session.blocked.iter_mut().find(|blocked| waits(blocked, now) && helper.as_ref() == Some(&blocked.helper) && blocked.again.is_none() && blocked.pass.contains(&call));
    session.passes.answers.push((request.to_owned(), id.to_owned(), blocked.is_some()));
    if let Some(blocked) = blocked {
        blocked.again = Some(id.to_owned());
    }
}

fn ended(session: &mut Session, block: &Value) {
    let Some(id) = block["tool_use_id"].as_str() else {
        return;
    };
    // Of the lines a page reads back as it takes Claude Code over, a call that has its result was answered by the page before.
    session.passes.answers.retain(|(_, call, _)| call != id);
    // A call that came with a message for the agent hasn't run: the agent makes it again.
    let said = block["content"].as_str().or_else(|| block["content"][0]["text"].as_str()).unwrap_or_default();
    let ran = !said.starts_with("<tool_use_error>This call has not run");
    for blocked in session.blocked.iter_mut().filter(|blocked| blocked.again.as_deref() == Some(id)) {
        blocked.again = None;
        if ran {
            blocked.pass.clear();
        }
    }
}

/// The line that has Claude Code ask the chat before each call, or stop asking, by whether something you allowed waits at `now`
/// (ms). None when it does so already. `n` numbers the write.
pub fn tell(session: &mut Session, now: u64, n: u32) -> Option<String> {
    let asking = session.blocked.iter().any(|blocked| waits(blocked, now));
    if asking == std::mem::replace(&mut session.passes.asking, asking) {
        return None;
    }
    Some(ask(&format!("pass-{n}"), Request::AskBeforeCalls(asking.then_some(CALLBACK))))
}

/// What allows a block, to write in one go.
pub struct Approved {
    pub lines: String,
    /// It goes to this chat's Claude, which works on it from now.
    pub to_claude: bool,
}

/// Allows block `at` at `now` (ms): its call is let through once, then your approval goes to the agent that made it. `saved`
/// when Always allow just saved its rule. None when it is not kept or was allowed already.
pub fn approve(session: &mut Session, at: usize, saved: bool, now: u64, n: u32) -> Option<Approved> {
    let by_helper = session.blocked.get(at)?.subagent.is_some();
    let message = if saved && by_helper { blocked::saved_one(session, at, now) } else { blocked::allow_one(session, at, now) }?;
    session.blocked[at].pass = calls_of(session, &session.blocked[at]);
    let asking = tell(session, now, n).unwrap_or_default();
    if let Some(told) = straight(session, at, n) {
        return Some(Approved { lines: asking + &told, to_claude: false });
    }
    let message = encode_all(session.provider().send(Outgoing::text(message), WriteId { stamp: now, n }));
    Some(Approved { lines: asking + &message, to_claude: true })
}

/// The line that tells the subagent whose call block `at` is that you allowed it. None for a block of this chat's own, one
/// whose call can't be let through, and in a session without the mod.
fn straight(session: &mut Session, at: usize, n: u32) -> Option<String> {
    let blocked = session.blocked.get(at).filter(|blocked| !blocked.pass.is_empty())?;
    let (name, helper) = (blocked.subagent.clone()?, blocked.helper.as_deref()?);
    let agent = session.agents.of_call(helper)?.to_owned();
    let (id, text) = (blocked.tool_id.clone(), blocked::to_the_subagent(blocked));
    session.mods.tell_allowed(&agent, &name, &text, &id, n)
}

/// The message that has this chat's Claude pass on your approval of the call `id`, which its subagent couldn't be told of.
pub fn through_claude(session: &mut Session, id: &str, now: u64, n: u32) -> Option<String> {
    let approval = session.blocked.iter().find(|blocked| blocked.tool_id == id)?.approval.clone();
    Some(encode_all(session.provider().send(Outgoing::text(approval), WriteId { stamp: now, n })))
}

/// The answers to what Claude Code asked about the agents' calls, each once.
pub fn answers(session: &mut Session) -> String {
    std::mem::take(&mut session.passes.answers).iter().map(|(request, _, allowed)| answer_callback(request, *allowed)).collect()
}

#[cfg(feature = "chat")]
/// Answers what Claude Code asked about a call, and has it stop asking once what you allowed ran again or its time is up.
pub fn settle() {
    use crate::chat;
    let now = wings_plugin::host::now() as u64;
    if chat::with(|c| !c.session.passes.answers.is_empty() || c.session.passes.asking && !c.session.blocked.iter().any(|blocked| waits(blocked, now))) {
        chat::write(|c, n| Some(answers(&mut c.session) + &tell(&mut c.session, now, n).unwrap_or_default()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AGENT: &str = "a1b2c3d4e5f60718a";

    fn used(helper: Option<&str>, id: &str, tool: &str, input: Value) -> Value {
        json!({ "type": "assistant", "parent_tool_use_id": helper, "message": { "content": [{ "type": "tool_use", "id": id, "name": tool, "input": input }] } })
    }

    fn bash(helper: Option<&str>, id: &str, command: &str) -> Value {
        used(helper, id, "Bash", json!({ "command": command, "description": format!("Run {command}") }))
    }

    fn result(helper: Option<&str>, id: &str, said: &str, failed: bool) -> Value {
        json!({ "type": "user", "parent_tool_use_id": helper, "message": { "content": [{ "type": "tool_result", "tool_use_id": id, "is_error": failed, "content": said }] } })
    }

    fn denied(helper: Option<&str>, id: &str, tool: &str) -> Value {
        let mut line = json!({ "type": "system", "subtype": "permission_denied", "tool_name": tool, "tool_use_id": id, "decision_reason_type": "classifier", "decision_reason": "No" });
        if helper.is_some() {
            line["agent_id"] = AGENT.into();
        }
        line
    }

    /// A chat with the subagent "Probe" of the call `agent1`, with the mod that writes to it when `direct`.
    fn chat(direct: bool) -> Session {
        let mut session = Session::default();
        session.now = 1_000;
        session.hear(&used(None, "agent1", "Agent", json!({ "description": "Probe", "prompt": "go" })));
        session.hear(&json!({ "type": "system", "subtype": "task_started", "task_id": AGENT, "tool_use_id": "agent1", "description": "Probe", "task_type": "local_agent" }));
        if direct {
            crate::direct::tests::loaded(&mut session);
        }
        session
    }

    /// `chat`, where auto mode blocked `command` as the call `id` of the subagent or of the chat's own Claude.
    fn blocked(session: &mut Session, helper: Option<&str>, id: &str, command: &str) {
        session.hear(&bash(helper, id, command));
        session.hear(&denied(helper, id, "Bash"));
        session.hear(&result(helper, id, "Permission for this action was denied by the Claude Code auto mode classifier. Reason: No.", true));
    }

    /// What `lines` write, but the reads of the usage and the context that go with a message.
    fn written(lines: &str) -> Vec<Value> {
        let lines = lines.lines().map(|line| serde_json::from_str::<Value>(line).unwrap());
        lines.filter(|line| !matches!(line["request"]["subtype"].as_str(), Some("get_usage" | "get_context_usage"))).collect()
    }

    /// Whether the line `line` has Claude Code ask before each call, or stop.
    fn asks(line: &Value) -> bool {
        assert_eq!(line["request"]["subtype"], "initialize", "{line}");
        let hooks = &line["request"]["hooks"];
        assert!(*hooks == json!({}) || *hooks == json!({ "PreToolUse": [{ "hookCallbackIds": [CALLBACK], "timeout": 86_400 }] }), "{line}");
        hooks["PreToolUse"].is_array()
    }

    /// Claude Code asks about the call `id`, as 2.1.358 does: whether the chat lets it through.
    fn lets(session: &mut Session, id: &str, tool: &str, input: Value) -> bool {
        lets_agent(session, id.starts_with('s').then_some(AGENT), id, tool, input)
    }

    fn lets_agent(session: &mut Session, agent: Option<&str>, id: &str, tool: &str, input: Value) -> bool {
        let mut asked = json!({ "hook_event_name": "PreToolUse", "tool_name": tool, "tool_input": input, "tool_use_id": id });
        if let Some(agent) = agent {
            asked["agent_id"] = agent.into();
        }
        session.hear(&json!({ "type": "control_request", "request_id": format!("q-{id}"), "request": { "subtype": "hook_callback", "callback_id": CALLBACK, "input": asked } }));
        let answer: Value = serde_json::from_str(answers(session).trim()).expect("one answer to each");
        assert_eq!((&answer["type"], &answer["response"]["subtype"], &answer["response"]["request_id"]), (&json!("control_response"), &json!("success"), &json!(format!("q-{id}"))));
        let said = &answer["response"]["response"];
        assert!(*said == json!({}) || said["hookSpecificOutput"]["permissionDecision"] == "allow", "{said}");
        *said != json!({})
    }

    fn command(command: &str) -> Value {
        json!({ "command": command, "description": "In other words" })
    }

    /// The approval was only a message the classifier read, so the retry could be blocked again: of a piped command, one with a
    /// redirect or a wildcard, and any in a sandbox, it still was.
    #[test]
    fn what_you_allow_the_chats_own_claude_is_let_through_once_and_nothing_else_is() {
        for (sandboxed, blocks) in [(false, "git push origin main"), (false, "cat a.sql | psql shop"), (false, "git log > notes.txt"), (false, "rm *.tmp"), (true, "git push origin main")] {
            let mut session = chat(true);
            session.hear(&json!({ "type": "system", "subtype": "init", "session_id": "s1", "sandbox_enabled": sandboxed }));
            blocked(&mut session, None, "t1", blocks);
            let approved = approve(&mut session, 0, false, 2_000, 7).unwrap();
            let lines = written(&approved.lines);
            assert!(approved.to_claude && lines.len() == 2 && asks(&lines[0]), "{lines:?}");
            assert!(lines[1]["type"] == "user" && lines[1]["message"]["content"].as_str().unwrap().contains("I meant it and approve it"), "{}", lines[1]);
            assert!(approve(&mut session, 0, false, 2_001, 8).is_none(), "once");
            assert!(!lets(&mut session, "t2", "Bash", command(&format!("{blocks} -x"))));
            assert!(!lets(&mut session, "t3", "Bash", json!({ "command": blocks, "dangerouslyDisableSandbox": true })), "out of the sandbox is another call");
            assert!(lets(&mut session, "t4", "Bash", command(blocks)), "{blocks}");
            assert!(!lets(&mut session, "t5", "Bash", command(blocks)), "a second one beside it");
        }
    }

    /// Your click let through what its card left out: a long command's end, a file's new text, a command's way out of the sandbox.
    #[test]
    fn a_call_its_card_does_not_show_whole_goes_as_your_message_alone() {
        for (tool, input, shown) in [
            ("Bash", json!({ "command": "git push\nrm -rf dist" }), true),
            ("Bash", json!({ "command": format!("echo {}\nrm -rf dist", "x".repeat(blocked::SHOWN)) }), false),
            ("Bash", json!({ "command": "git push", "dangerouslyDisableSandbox": true }), false),
            ("Write", json!({ "file_path": "/etc/hosts", "content": "0.0.0.0 example.com" }), false),
            ("mcp__shop__order", json!({ "id": 1, "note": "two\nlines", "to": { "city": "Split" } }), true),
            ("mcp__shop__order", json!({ "id": 1, "note": "x".repeat(blocked::SHOWN) }), false),
            ("mcp__shop__list", json!({}), true),
        ] {
            let mut session = chat(true);
            session.hear(&used(Some("agent1"), "s1", tool, input.clone()));
            session.hear(&denied(Some("agent1"), "s1", tool));
            let approved = approve(&mut session, 0, false, 2_000, 7).unwrap();
            assert_eq!((approved.to_claude, session.passes.asking), (!shown, shown), "{tool} {}", blocked::said(&session.blocked[0]));
            assert_eq!(lets(&mut session, "s2", tool, input), shown);
        }
    }

    /// The same command does something else in another agent's hands, as in another folder: only the one auto mode blocked has it.
    #[test]
    fn only_the_agent_whose_call_it_was_is_let_through() {
        for helper in [None, Some("agent1")] {
            let mut session = chat(true);
            blocked(&mut session, helper, "b1", "rm -rf dist");
            approve(&mut session, 0, false, 2_000, 7).unwrap();
            let own = helper.map(|_| AGENT);
            for other in [None, Some(AGENT), Some("ffffffffffffffff0")].into_iter().filter(|agent| *agent != own) {
                assert!(!lets_agent(&mut session, other, "x1", "Bash", command("rm -rf dist")), "{other:?} for {helper:?}");
            }
            assert!(lets_agent(&mut session, own, "x2", "Bash", command("rm -rf dist")));
        }
    }

    /// One approval of an MCP tool's call went as a message only, as a rule for the tool would have allowed its every call.
    #[test]
    fn one_call_of_an_mcp_tool_is_let_through_and_not_the_tool() {
        let mut session = chat(true);
        session.hear(&used(Some("agent1"), "s1", "mcp__shop__order", json!({ "id": 1, "gift": false })));
        session.hear(&denied(Some("agent1"), "s1", "mcp__shop__order"));
        assert!(!approve(&mut session, 0, false, 2_000, 7).unwrap().to_claude);
        assert!(!lets(&mut session, "s2", "mcp__shop__order", json!({ "id": 2, "gift": false })));
        assert!(!lets(&mut session, "s3", "mcp__shop__cancel", json!({ "id": 1, "gift": false })));
        assert!(lets(&mut session, "s4", "mcp__shop__order", json!({ "gift": false, "id": 1 })));
    }

    /// The approval of a subagent's call took a turn of the main agent, which passed it on in its own words.
    #[test]
    fn what_you_allow_a_subagent_goes_straight_to_it() {
        let mut session = chat(true);
        blocked(&mut session, Some("agent1"), "s1", "cat a.sql | psql shop");
        let approved = approve(&mut session, 0, false, 2_000, 7).unwrap();
        let lines = written(&approved.lines);
        assert!(!approved.to_claude && lines.len() == 2 && asks(&lines[0]), "{lines:?}");
        assert_eq!((&lines[1]["request"]["subtype"], &lines[1]["request"]["kind"]), (&json!("ui_input"), &json!("submit")));
        let told: Value = serde_json::from_str(lines[1]["request"]["value"].as_str().unwrap()).unwrap();
        assert_eq!((&told["to"], &told["name"], &told["allowed"]), (&json!(AGENT), &json!("Probe"), &json!(true)));
        assert_eq!(blocked::allowed(told["text"].as_str().unwrap()), Some(("this command".into(), "cat a.sql | psql shop".into())), "its page shows it as allowed");
        // Without the mod, the chat's Claude passes it on, and the call is let through all the same.
        let mut session = chat(false);
        blocked(&mut session, Some("agent1"), "s1", "git push origin main");
        let approved = approve(&mut session, 0, false, 2_000, 7).unwrap();
        let lines = written(&approved.lines);
        assert!(approved.to_claude && asks(&lines[0]), "{lines:?}");
        assert!(lines[1]["message"]["content"].as_str().unwrap().contains("in the subagent “Probe”"), "{}", lines[1]);
        assert!(lets(&mut session, "s2", "Bash", command("git push origin main")));
    }

    /// The refusal quotes the command as a hook wrote it, and some agents run that one again.
    #[test]
    fn a_command_a_hook_rewrote_is_let_through_as_the_refusal_quotes_it_too() {
        for again in ["git push origin main", "rtk git push origin main"] {
            let mut session = chat(true);
            blocked(&mut session, None, "t1", "git push origin main");
            session.refusals.iter_mut().for_each(|refusal| refusal.hooked = Some("rtk git push origin main".into()));
            assert_eq!(session.refusals.len(), 1);
            approve(&mut session, 0, false, 2_000, 7).unwrap();
            assert!(lets(&mut session, "t2", "Bash", command(again)), "{again}");
        }
    }

    /// Every call waits for the chat's answer while Claude Code asks, so it stops as soon as nothing you allowed waits.
    #[test]
    fn claude_code_asks_only_until_what_you_allowed_ran_or_its_time_is_up() {
        let mut session = chat(true);
        blocked(&mut session, Some("agent1"), "s1", "git push origin main");
        blocked(&mut session, None, "t1", "git push --tags");
        assert_eq!(tell(&mut session, 1_500, 6), None, "a block alone has it ask nothing");
        approve(&mut session, 0, false, 2_000, 7).unwrap();
        assert_eq!(written(&approve(&mut session, 1, false, 2_500, 8).unwrap().lines).len(), 1, "it asks already");
        // A call let through that hasn't run yet is let through again.
        assert!(lets(&mut session, "s3", "Bash", command("git push origin main")));
        session.hear(&result(Some("agent1"), "s3", "<tool_use_error>This call has not run, because a message for you came first. Read it below, and make the call again if it still fits.</tool_use_error>", true));
        assert!(lets(&mut session, "s4", "Bash", command("git push origin main")));
        session.hear(&result(Some("agent1"), "s4", "ok", false));
        assert!(!lets(&mut session, "s5", "Bash", command("git push origin main")), "it ran");
        assert_eq!(tell(&mut session, 2_500 + KEPT_FOR - 1, 9), None, "the other still waits");
        assert!(!asks(&written(&tell(&mut session, 2_500 + KEPT_FOR, 10).unwrap())[0]));
        assert_eq!(tell(&mut session, 2_500 + KEPT_FOR, 11), None);
        session.now = 2_500 + KEPT_FOR;
        assert!(!lets(&mut session, "t2", "Bash", command("git push --tags")), "its time is up");
    }

    #[test]
    fn a_new_conversation_has_claude_code_stop_asking() {
        let mut session = chat(true);
        blocked(&mut session, None, "t1", "git push origin main");
        approve(&mut session, 0, false, 2_000, 7).unwrap();
        session.reset("new");
        assert!(!asks(&written(&tell(&mut session, 2_100, 8).unwrap())[0]));
    }
}

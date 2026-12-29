//! What makes "Allow and retry" certain: an allow rule for exactly the call auto mode blocked, in the settings of this
//! Claude Code alone (`apply_flag_settings`), from your click until the call has run again. Claude Code reads allow rules
//! before auto mode reviews a call (measured on 2.1.358: with the rule the command runs without a review, and is reviewed
//! again once the rule is gone), where a message alone only tells the classifier what you meant, and the retry could be
//! blocked again.
//!
//! The agent that made the call hears that you allowed it: this chat's Claude by the message `blocked.rs` always sent, a
//! subagent straight from the mod (`direct.rs`), with no turn of the main agent. The mod first asks Claude Code whether the
//! rule lets the call through. Some commands no rule covers (a pipe into another program, a redirect to a file): then the
//! message goes to this chat's Claude, as in a session without the mod, and the retry is reviewed with your approval in view.
//!
//! A rule names one call only: a command as it is written, and as your hooks rewrite it, since Claude Code checks what a hook
//! made of it. A call that no rule names alone (a command with a `*`, which a rule reads as anything, or any other tool's) has
//! none, but for Always allow, whose saved rule holds at once this way.

use std::collections::VecDeque;

use serde_json::{Value, json};

use crate::blocked::{self, Blocked};
use crate::session::{Outgoing, Provider, Request, Session, WriteId, ask, encode_all};

/// How long a rule waits for its call to run again (ms): a subagent hears you only at its next step, after a build or a test
/// run it may be in.
pub const KEPT_FOR: u64 = 10 * 60 * 1000;

/// The longest command a rule names, well under where the chat cuts one short.
const COMMAND_MOST: usize = 8_000;

/// How many commands are remembered for what a hook made of them: a hook answers right after the call.
const CALLS_KEPT: usize = 64;

/// What the chat knows of the rules it set, and of the commands that may need one.
#[derive(Debug, Default)]
pub struct Passes {
    /// The rules Claude Code was last told, which it holds until it is told others.
    pub told: Vec<String>,
    /// The last commands the agents ran, newest last.
    calls: VecDeque<Call>,
    /// Commands run in Claude Code's sandbox. A rule would let the command out of it too, so none is set.
    sandboxed: bool,
}

/// A command an agent ran.
#[derive(Debug)]
struct Call {
    id: String,
    command: String,
    description: Option<String>,
    /// What each hook made of the command. Which of several counts isn't said, so a rule names them all.
    hooked: Vec<String>,
    ended: bool,
}

/// The allow rule for `command` alone, None for one a rule can't name alone.
fn exact(command: &str) -> Option<String> {
    let command = command.trim();
    if command.is_empty() || command.len() > COMMAND_MOST || command.contains('*') {
        return None;
    }
    // A rule ends at its parenthesis, so the command's own are escaped, and the backslash that escapes them.
    let escaped = command.replace('\\', "\\\\").replace('(', "\\(").replace(')', "\\)");
    Some(format!("Bash({escaped})"))
}

/// The rule that `tool`'s call with `input` would use, when one is set.
fn rule_of(tool: &str, input: &Value) -> Option<String> {
    match tool {
        "Bash" => exact(input["command"].as_str()?),
        _ => Some(tool.to_owned()),
    }
}

/// The command of a blocked Bash call.
fn command_of(blocked: &Blocked) -> Option<&str> {
    blocked.call.strip_prefix("Bash\n")
}

/// The rules that let `blocked`'s call through, as what Claude Code checks: the command and what a hook makes of it, or the
/// rule Always allow just `saved`.
fn rules_for(session: &Session, blocked: &Blocked, saved: bool) -> Vec<String> {
    if session.passes.sandboxed {
        return Vec::new();
    }
    match command_of(blocked) {
        Some(command) => std::iter::once(command).chain(hooked_commands(session, blocked)).filter_map(exact).collect(),
        None => blocked.rule.clone().filter(|_| saved).into_iter().collect(),
    }
}

/// What your hooks made of `blocked`'s command: as they said when the call ran, or as the refusal quotes it.
fn hooked_commands<'a>(session: &'a Session, blocked: &'a Blocked) -> impl Iterator<Item = &'a str> {
    let refusals = session.refusals.iter().chain(session.subagents.values().flat_map(|sub| &sub.refusals));
    let quoted = refusals.filter(|refusal| refusal.tool_id == blocked.tool_id).filter_map(|refusal| refusal.hooked.as_deref());
    blocked.hooked.iter().map(String::as_str).chain(quoted)
}

impl Passes {
    /// What hooks made of the command of the call `id`, while that call is among the last ones.
    pub fn hooked(&self, id: &str) -> Vec<String> {
        self.calls.iter().find(|call| call.id == id).map(|call| call.hooked.clone()).unwrap_or_default()
    }
}

/// Takes in what a line says of the agents' calls: the command of each, what a hook makes of it, and that an allowed call ran
/// again, after which its rule goes.
pub fn heard(session: &mut Session, line: &Value) {
    if let Some(sandboxed) = line["sandbox_enabled"].as_bool().or_else(|| line["response"]["response"]["sandbox_enabled"].as_bool()) {
        session.passes.sandboxed = sandboxed;
    }
    match line["type"].as_str() {
        Some("assistant" | "user") => {}
        Some("system") if line["subtype"] == "hook_response" && line["hook_event"] == "PreToolUse" => return hooked(session, line),
        _ => return,
    }
    for block in line["message"]["content"].as_array().into_iter().flatten() {
        match block["type"].as_str() {
            Some("tool_use") => started(session, block),
            Some("tool_result") => ended(session, block),
            _ => {}
        }
    }
}

fn started(session: &mut Session, block: &Value) {
    let (Some(id), Some(tool)) = (block["id"].as_str(), block["name"].as_str()) else {
        return;
    };
    if session.blocked.iter().any(|blocked| !blocked.pass.is_empty()) {
        let rule = rule_of(tool, &block["input"]);
        for blocked in session.blocked.iter_mut().filter(|blocked| blocked.again.is_none() && blocked.tool_id != id) {
            if rule.as_ref().is_some_and(|rule| blocked.pass.contains(rule)) {
                blocked.again = Some(id.to_owned());
            }
        }
    }
    let calls = &mut session.passes.calls;
    if tool == "Bash" && !calls.iter().any(|call| call.id == id) {
        let input = |key: &str| block["input"][key].as_str().map(str::to_owned);
        calls.push_back(Call { id: id.to_owned(), command: input("command").unwrap_or_default(), description: input("description"), hooked: Vec::new(), ended: false });
        if calls.len() > CALLS_KEPT {
            calls.pop_front();
        }
    }
}

fn ended(session: &mut Session, block: &Value) {
    let Some(id) = block["tool_use_id"].as_str() else {
        return;
    };
    if let Some(call) = session.passes.calls.iter_mut().find(|call| call.id == id) {
        call.ended = true;
    }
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

/// A hook answered before a command ran, perhaps with another command in its place. The line doesn't say which call it was for,
/// so it is the one that waits with the same description, or the only one that waits when the answer has none. It is no call's
/// when two could be meant, or when the command is already one that waits: a rule for the wrong call allows what you didn't.
fn hooked(session: &mut Session, line: &Value) {
    if line["hook_name"] != "PreToolUse:Bash" {
        return;
    }
    let said = line["stdout"].as_str().or_else(|| line["output"].as_str()).filter(|said| said.contains("updatedInput"));
    let Some(said) = said.and_then(|said| serde_json::from_str::<Value>(said).ok()) else {
        return;
    };
    let input = &said["hookSpecificOutput"]["updatedInput"];
    let Some(command) = input["command"].as_str() else {
        return;
    };
    let description = input["description"].as_str();
    let mut waiting: Vec<&mut Call> = session.passes.calls.iter_mut().filter(|call| !call.ended).collect();
    if waiting.iter().any(|call| call.command == command) {
        return;
    }
    waiting.retain(|call| description.is_none() || call.description.as_deref() == description);
    if let [call] = waiting.as_mut_slice() {
        call.hooked.push(command.to_owned());
    }
}

/// The rules Claude Code is to hold at `now` (ms): those of the calls you allowed that haven't run again.
fn wanted(session: &Session, now: u64) -> Vec<String> {
    let mut rules: Vec<String> = Vec::new();
    for blocked in session.blocked.iter().filter(|blocked| blocked.allowed.is_some_and(|at| now.saturating_sub(at) < KEPT_FOR)) {
        for rule in &blocked.pass {
            if !rules.contains(rule) {
                rules.push(rule.clone());
            }
        }
    }
    rules
}

/// The line that tells Claude Code the rules it is to hold at `now` (ms), all of them, as each telling replaces the last. None
/// when it holds them already. `n` numbers the write.
pub fn tell(session: &mut Session, now: u64, n: u32) -> Option<String> {
    let rules = wanted(session, now);
    if rules == session.passes.told {
        return None;
    }
    session.passes.told.clone_from(&rules);
    Some(ask(&format!("pass-{n}"), Request::Flag(crate::session::Flag::Allow(rules))))
}

/// What allows a block, to write in one go.
pub struct Approved {
    pub lines: String,
    /// It goes to this chat's Claude, which works on it from now.
    pub to_claude: bool,
}

/// Allows block `at` at `now` (ms): the rule that lets its call through, then your approval to the agent that made it. For a
/// block whose rule Always allow just `saved`, that rule. None when it is not kept or was allowed already.
pub fn approve(session: &mut Session, at: usize, saved: bool, now: u64, n: u32) -> Option<Approved> {
    let by_helper = session.blocked.get(at)?.subagent.is_some();
    let message = if saved && by_helper { blocked::saved_one(session, at, now) } else { blocked::allow_one(session, at, now) }?;
    session.blocked[at].pass = rules_for(session, &session.blocked[at], saved);
    let rule = tell(session, now, n).unwrap_or_default();
    if let Some(told) = straight(session, at, n) {
        return Some(Approved { lines: rule + &told, to_claude: false });
    }
    let message = encode_all(session.provider().send(Outgoing::text(message), WriteId { stamp: now, n }));
    Some(Approved { lines: rule + &message, to_claude: true })
}

/// The line that tells the subagent whose call block `at` is that you allowed it, once the mod has seen that its rule holds.
/// None for a block of this chat's own, one without a rule, and in a session without the mod.
fn straight(session: &mut Session, at: usize, n: u32) -> Option<String> {
    let blocked = session.blocked.get(at).filter(|blocked| !blocked.pass.is_empty())?;
    let (name, helper) = (blocked.subagent.clone()?, blocked.helper.as_deref()?);
    let agent = session.agents.of_call(helper)?.to_owned();
    let call = match command_of(blocked) {
        Some(command) => json!({ "tool": "Bash", "input": { "command": hooked_commands(session, blocked).last().unwrap_or(command) } }),
        None => json!({ "tool": blocked.rule, "input": {} }),
    };
    let (id, text) = (blocked.tool_id.clone(), blocked::to_the_subagent(blocked));
    session.mods.tell_allowed(&agent, &name, &text, (&id, call), n)
}

/// The message that has this chat's Claude pass on your approval of the call `id`, which its subagent couldn't be told of.
pub fn through_claude(session: &mut Session, id: &str, now: u64, n: u32) -> Option<String> {
    let approval = session.blocked.iter().find(|blocked| blocked.tool_id == id)?.approval.clone();
    Some(encode_all(session.provider().send(Outgoing::text(approval), WriteId { stamp: now, n })))
}

#[cfg(feature = "chat")]
/// Tells Claude Code the rules that hold now, when they changed since it was told: a call you allowed ran again, or its time
/// is up.
pub fn settle() {
    use crate::chat;
    let now = wings_plugin::host::now() as u64;
    if chat::with(|c| wanted(&c.session, now) != c.session.passes.told) {
        chat::write(|c, n| tell(&mut c.session, now, n));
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

    /// What rtk's hook answers before a command it rewrites, as Claude Code 2.1.358 prints it.
    fn rewrites(command: &str, to: &str) -> Value {
        let said = json!({ "hookSpecificOutput": { "hookEventName": "PreToolUse", "permissionDecisionReason": "RTK auto-rewrite", "updatedInput": { "command": to, "description": format!("Run {command}") } } });
        json!({ "type": "system", "subtype": "hook_response", "hook_id": "h", "hook_name": "PreToolUse:Bash", "hook_event": "PreToolUse", "output": format!("{said}\n"), "stdout": format!("{said}\n"), "stderr": "", "exit_code": 0, "outcome": "success" })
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

    /// The rules the line `line` sets.
    fn set(line: &Value) -> &Value {
        assert_eq!(line["request"]["subtype"], "apply_flag_settings", "{line}");
        &line["request"]["settings"]["permissions"]
    }

    #[test]
    fn a_rule_names_the_command_alone() {
        assert_eq!(exact(" git push --force origin main\n").as_deref(), Some("Bash(git push --force origin main)"));
        assert_eq!(exact(r#"node -e "console.log(1)""#).as_deref(), Some(r#"Bash(node -e "console.log\(1\)")"#));
        assert_eq!(exact(r"touch 'a\(b'").as_deref(), Some(r"Bash(touch 'a\\\(b')"));
        assert_eq!(exact("a\nb").as_deref(), Some("Bash(a\nb)"));
        for anything in ["rm *.tmp", "git push:*", "", "  ", &"x".repeat(COMMAND_MOST + 1)] {
            assert_eq!(exact(anything), None, "{anything}");
        }
    }

    /// The approval was only a message the classifier read, so the retry could be blocked again.
    #[test]
    fn what_you_allow_the_chats_own_claude_gets_its_rule_before_the_message() {
        let mut session = chat(true);
        blocked(&mut session, None, "t1", "git push origin main");
        let approved = approve(&mut session, 0, false, 2_000, 7).unwrap();
        let lines = written(&approved.lines);
        assert!(approved.to_claude && lines.len() == 2, "{lines:?}");
        assert_eq!((&lines[0]["request_id"], set(&lines[0])), (&json!("pass-7"), &json!({ "allow": ["Bash(git push origin main)"] })));
        assert!(lines[1]["type"] == "user" && lines[1]["message"]["content"].as_str().unwrap().contains("I meant it and approve it"), "{}", lines[1]);
        assert!(approve(&mut session, 0, false, 2_001, 8).is_none(), "once");
    }

    /// The approval of a subagent's call took a turn of the main agent, which passed it on in its own words.
    #[test]
    fn what_you_allow_a_subagent_goes_straight_to_it_with_the_call_its_rule_must_let_through() {
        let mut session = chat(true);
        blocked(&mut session, Some("agent1"), "s1", "git push origin main");
        let approved = approve(&mut session, 0, false, 2_000, 7).unwrap();
        let lines = written(&approved.lines);
        assert!(!approved.to_claude && lines.len() == 2, "{lines:?}");
        assert_eq!(set(&lines[0]), &json!({ "allow": ["Bash(git push origin main)"] }));
        assert_eq!((&lines[1]["request"]["subtype"], &lines[1]["request"]["kind"]), (&json!("ui_input"), &json!("submit")));
        let told: Value = serde_json::from_str(lines[1]["request"]["value"].as_str().unwrap()).unwrap();
        assert_eq!((&told["to"], &told["name"], &told["call"]), (&json!(AGENT), &json!("Probe"), &json!({ "tool": "Bash", "input": { "command": "git push origin main" } })));
        let text = told["text"].as_str().unwrap();
        assert_eq!(blocked::allowed(text), Some(("this command".into(), "git push origin main".into())), "its page shows it as allowed");
        // Without the mod, the chat's Claude passes it on, with the rule in force all the same.
        let mut session = chat(false);
        blocked(&mut session, Some("agent1"), "s1", "git push origin main");
        let approved = approve(&mut session, 0, false, 2_000, 7).unwrap();
        let lines = written(&approved.lines);
        assert!(approved.to_claude && set(&lines[0])["allow"][0] == "Bash(git push origin main)", "{lines:?}");
        assert!(lines[1]["message"]["content"].as_str().unwrap().contains("in the subagent “Probe”"), "{}", lines[1]);
    }

    /// Claude Code checks what a hook made of the command, which no rule for the command as Claude wrote it covers.
    #[test]
    fn a_command_a_hook_rewrites_is_allowed_as_the_hook_writes_it_too() {
        let mut session = chat(true);
        session.hear(&bash(Some("agent1"), "s0", "ls"));
        session.hear(&bash(Some("agent1"), "s1", "git push origin main"));
        session.hear(&rewrites("git push origin main", "rtk git push origin main"));
        // A second hook's answer: which of the two counts isn't said.
        session.hear(&rewrites("git push origin main", "/usr/bin/git push origin main"));
        session.hear(&denied(Some("agent1"), "s1", "Bash"));
        // Many calls later, the hook's answer is still known.
        for n in 0..CALLS_KEPT {
            session.hear(&bash(None, &format!("t{n}"), "ls"));
        }
        let lines = written(&approve(&mut session, 0, false, 2_000, 7).unwrap().lines);
        assert_eq!(set(&lines[0]), &json!({ "allow": ["Bash(git push origin main)", "Bash(rtk git push origin main)", "Bash(/usr/bin/git push origin main)"] }));
        let told: Value = serde_json::from_str(lines[1]["request"]["value"].as_str().unwrap()).unwrap();
        assert_eq!(told["call"]["input"]["command"], "/usr/bin/git push origin main");
        // The agent runs either, and that is the call run again.
        session.hear(&bash(Some("agent1"), "s9", "rtk git push origin main"));
        session.hear(&result(Some("agent1"), "s9", "ok", false));
        assert!(wanted(&session, 3_000).is_empty());
    }

    /// Two commands with one description: which of them the hook answered isn't known, and a wrong rule allows what you didn't.
    #[test]
    fn a_hooks_answer_that_could_be_for_two_calls_is_for_neither() {
        let mut session = chat(true);
        let push = |id: &str, to: &str| used(None, id, "Bash", json!({ "command": format!("git push {to}"), "description": "Run push" }));
        session.hear(&push("t1", "a"));
        session.hear(&push("t2", "b"));
        session.hear(&rewrites("push", "rtk git push b"));
        session.hear(&denied(None, "t1", "Bash"));
        let lines = written(&approve(&mut session, 0, false, 2_000, 7).unwrap().lines);
        assert_eq!(set(&lines[0]), &json!({ "allow": ["Bash(git push a)"] }));
    }

    /// A hook that answers with the command as it was, or for another tool: the one other command that waited took it as its
    /// own, and allowing that one allowed both.
    #[test]
    fn a_hooks_answer_for_another_call_adds_no_rule_to_the_one_you_allow() {
        let answers = |tool: &str, input: Value| {
            let said = json!({ "hookSpecificOutput": { "hookEventName": "PreToolUse", "updatedInput": input } }).to_string();
            json!({ "type": "system", "subtype": "hook_response", "hook_name": format!("PreToolUse:{tool}"), "hook_event": "PreToolUse", "stdout": said })
        };
        let push = |id: &str, to: &str, description: &str| used(None, id, "Bash", json!({ "command": format!("git push {to}"), "description": description }));
        for (other, answer) in [
            ("Run push", answers("Bash", json!({ "command": "git push b", "description": "Run push", "timeout": 5 }))),
            ("Push b", answers("Bash", json!({ "command": "git push b" }))),
            ("Push b", answers("Bash", json!({ "command": "rtk git push b" }))),
            ("Push b", answers("Monitor", json!({ "command": "tail -f log", "description": "Run push" }))),
        ] {
            let mut session = chat(true);
            session.hear(&push("t1", "a", "Run push"));
            session.hear(&push("t2", "b", other));
            session.hear(&answer);
            session.hear(&denied(None, "t1", "Bash"));
            let lines = written(&approve(&mut session, 0, false, 2_000, 7).unwrap().lines);
            assert_eq!(set(&lines[0]), &json!({ "allow": ["Bash(git push a)"] }), "{answer}");
        }
    }

    #[test]
    fn the_rule_goes_once_the_call_ran_again_or_its_time_is_up() {
        let mut session = chat(true);
        blocked(&mut session, Some("agent1"), "s1", "git push origin main");
        blocked(&mut session, None, "t1", "git push --tags");
        approve(&mut session, 0, false, 2_000, 7).unwrap();
        let both = approve(&mut session, 1, false, 2_500, 8).unwrap();
        assert_eq!(set(&written(&both.lines)[0]), &json!({ "allow": ["Bash(git push origin main)", "Bash(git push --tags)"] }), "each telling replaces the last");
        assert_eq!(tell(&mut session, 3_000, 9), None);
        // Another command, the call's start and a call that hasn't run yet leave it.
        session.hear(&bash(Some("agent1"), "s2", "ls"));
        session.hear(&result(Some("agent1"), "s2", "a", false));
        session.hear(&bash(Some("agent1"), "s3", "git push origin main"));
        assert_eq!(tell(&mut session, 3_000, 9), None);
        session.hear(&result(Some("agent1"), "s3", "<tool_use_error>This call has not run, because a message for you came first. Read it below, and make the call again if it still fits.</tool_use_error>", true));
        assert_eq!(tell(&mut session, 3_000, 9), None);
        session.hear(&bash(Some("agent1"), "s4", "git push origin main"));
        session.hear(&result(Some("agent1"), "s4", "ok", false));
        assert_eq!(set(&written(&tell(&mut session, 3_000, 9).unwrap())[0]), &json!({ "allow": ["Bash(git push --tags)"] }));
        assert_eq!(tell(&mut session, 2_500 + KEPT_FOR - 1, 10), None);
        assert_eq!(set(&written(&tell(&mut session, 2_500 + KEPT_FOR, 10).unwrap())[0]), &Value::Null, "the last takes the key out");
        assert_eq!(tell(&mut session, 2_500 + KEPT_FOR, 11), None);
    }

    #[test]
    fn a_new_conversation_takes_the_rules_away() {
        let mut session = chat(true);
        blocked(&mut session, None, "t1", "git push origin main");
        approve(&mut session, 0, false, 2_000, 7).unwrap();
        session.reset("new");
        assert_eq!(set(&written(&tell(&mut session, 2_100, 8).unwrap())[0]), &Value::Null);
    }

    /// A rule lets a command out of the sandbox as well, which your click didn't allow.
    #[test]
    fn in_a_sandbox_and_for_a_command_no_rule_names_alone_your_message_goes_as_it_did() {
        for (sandboxed, command) in [(true, "git push origin main"), (false, "rm *.tmp")] {
            let mut session = chat(true);
            session.hear(&json!({ "type": "system", "subtype": "init", "session_id": "s1", "sandbox_enabled": sandboxed }));
            blocked(&mut session, Some("agent1"), "s1", command);
            let approved = approve(&mut session, 0, false, 2_000, 7).unwrap();
            let lines = written(&approved.lines);
            assert!(approved.to_claude && lines.len() == 1 && lines[0]["type"] == "user", "{lines:?}");
        }
    }

    /// A rule for an MCP tool allows its every call: only Always allow may set one.
    #[test]
    fn an_mcp_tools_call_has_a_rule_only_once_you_always_allow_the_tool() {
        let order = |session: &mut Session| {
            session.hear(&used(Some("agent1"), "s1", "mcp__shop__order", json!({ "id": 1 })));
            session.hear(&denied(Some("agent1"), "s1", "mcp__shop__order"));
        };
        let mut session = chat(true);
        order(&mut session);
        let approved = approve(&mut session, 0, false, 2_000, 7).unwrap();
        assert!(approved.to_claude && written(&approved.lines).len() == 1);
        let mut session = chat(true);
        order(&mut session);
        let approved = approve(&mut session, 0, true, 2_000, 7).unwrap();
        let lines = written(&approved.lines);
        assert!(!approved.to_claude);
        assert_eq!(set(&lines[0]), &json!({ "allow": ["mcp__shop__order"] }));
        let told: Value = serde_json::from_str(lines[1]["request"]["value"].as_str().unwrap()).unwrap();
        assert_eq!(told["call"], json!({ "tool": "mcp__shop__order", "input": {} }));
    }
}

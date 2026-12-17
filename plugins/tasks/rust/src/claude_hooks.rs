//! The hooks: what a session is told as it starts, the check that keeps issue keys out of commits and PRs, and each turn
//! from a message to its end, which links the commits the turn made, notes its files and keeps the session's last words
//! on the issue it worked on.

use crate::{
    actor::agent_of,
    domain::{Actor, Issue, Op, Update},
    format::handoff,
    home::home_of,
    local_only::{local_only_denial, writes_to_history},
    session_start::{Start, in_review_text, session_start_text, stale_issues},
    settings,
    turn::{self, Turn, turn_issue},
    writer::{known_prefix, now, prefixes, remember_prefix, stored, write},
};
use serde_json::Value;
use wings_plugin::hooks::{Say, on_hook};

/// The issue this session touched last, in a project's issues.
fn session_issue<'a>(issues: &'a [Issue], session_id: &str) -> Option<&'a Issue> {
    issues.iter().filter(|i| i.sessions.iter().any(|s| s.id == session_id)).reduce(|best, i| if i.updated_at > best.updated_at { i } else { best })
}

pub async fn session_start(input: Value, context: Value) -> Option<Say> {
    if !context["project"].is_object() {
        return None;
    }
    let home = home_of(&context["project"]).await;
    let store = stored(&home.id, &home.name).ok()?;
    let session_id = input["session_id"].as_str().unwrap_or_default();
    let issue = session_issue(&store.issues, session_id);
    let handoff = issue.and_then(|i| handoff(i, session_id, i.sessions.iter().find(|s| s.id == session_id).map_or(0.0, |s| s.seen)));
    let stale = stale_issues(&store.issues, now());
    Some(Say::Context(session_start_text(&Start { project_name: &home.name, keep_local: settings::keep_local(), issue, handoff, stale: &stale, now: now() })))
}

/// Each message in a session starts a turn, and ends one that never reached its end, like one you stopped. When the
/// session's issue is in review, asks the agent to settle it from what the user says.
pub async fn prompt_submit(input: Value, context: Value) -> Option<Say> {
    if !context["project"].is_object() {
        return None;
    }
    if let Some(session_id) = input["session_id"].as_str().filter(|id| !id.is_empty()) {
        let (root, head) = match input["cwd"].as_str().filter(|cwd| !cwd.is_empty()) {
            Some(cwd) => turn::where_it_starts(cwd).await,
            None => (None, None),
        };
        if let Some(left) = turn::start(session_id, Turn { started: now(), root, head, ..Turn::default() }).filter(Turn::worked) {
            record(session_id, left, "", &context).await;
        }
    }
    let home = home_of(&context["project"]).await;
    let store = stored(&home.id, &home.name).ok()?;
    let issue = session_issue(&store.issues, input["session_id"].as_str().unwrap_or_default())?;
    (issue.status == crate::domain::Status::InReview).then(|| Say::Context(in_review_text(issue)))
}

/// The end of a turn: Claude Code's `Stop`, which runs in the background, so nobody waits on it.
pub async fn stop(input: Value, context: Value) -> Option<Say> {
    let session_id = input["session_id"].as_str().filter(|id| !id.is_empty())?;
    let ended = turn::end(session_id)?;
    record(session_id, ended, input["last_assistant_message"].as_str().unwrap_or_default(), &context).await;
    None
}

/// Puts what a turn left on the issue it worked on: the commits it made, its files, and `said`, its last words. A turn
/// that changed nothing and didn't touch the issue leaves the session's last words from before.
async fn record(session_id: &str, turn: Turn, said: &str, context: &Value) {
    if !context["project"].is_object() {
        return;
    }
    let home = home_of(&context["project"]).await;
    let ended = turn::ended(&turn).await;
    let Some(key) = stored(&home.id, &home.name).ok().and_then(|store| {
        let issue = turn_issue(&store.issues, session_id, Some(turn.started))?;
        let touched = issue.sessions.iter().any(|s| s.id == session_id && s.seen >= turn.started);
        (touched || !ended.files.is_empty() || !ended.commits.is_empty()).then(|| issue.key.clone())
    }) else {
        return;
    };
    let by = Actor::Agent(agent_of(&context["session"], session_id));
    // One at a time, and one failing (a full log, say, for a commit link) doesn't stop the others.
    let commits = ended.commits.into_iter().map(|commit| Op::Update(Update { key: key.clone(), commit: Some(commit), ..Update::default() }));
    let end = Op::Turn { key: key.clone(), files: ended.files, said: said.split_whitespace().collect::<Vec<_>>().join(" "), uncommitted: ended.uncommitted };
    for op in commits.chain([end]) {
        drop(write(&home.id, &home.name, &op, &by));
    }
}

pub async fn command_check(input: Value, context: Value) -> Option<Say> {
    turn::note(&input);
    let command = input["tool_input"]["command"].as_str()?;
    if !writes_to_history(command) || !settings::keep_local() {
        return None;
    }
    if context["project"].is_object() {
        let home = home_of(&context["project"]).await;
        if !known_prefix(&home.id) {
            let store = stored(&home.id, &home.name).ok()?;
            remember_prefix(&home.id, &store.prefix, store.issues.len());
        }
    }
    local_only_denial(command, &prefixes()).map(Say::Deny)
}

pub fn register() {
    on_hook("SessionStart", session_start);
    on_hook("PreToolUse", command_check);
    on_hook("UserPromptSubmit", prompt_submit);
    on_hook("Stop", stop);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        kv::memory,
        storage::slot_of,
        tool_defs::{context_of, run},
    };
    use serde_json::json;
    use wings_plugin::task::block_on;

    fn web() -> Value {
        json!({ "id": "proj1", "name": "web", "path": "/work/web" })
    }

    fn ctx(session: Value) -> Value {
        context_of(web(), session)
    }

    fn tool(name: &str, input: Value, session: Value) -> String {
        block_on(run(name.to_owned(), input, ctx(session))).unwrap()
    }

    fn context_text(say: Option<Say>) -> Option<String> {
        match say {
            Some(Say::Context(text)) => Some(text),
            _ => None,
        }
    }

    fn stored_issue(key: &str) -> Issue {
        Issue::from_value(&memory::peek(&format!("issues/{}/{key}", slot_of("proj1"))).unwrap()).unwrap()
    }

    #[test]
    fn the_session_start_line_and_the_commit_check_answer_from_storage() {
        memory::reset(&[]);
        let session = json!({ "id": "s-1", "name": "agent one" });
        tool("create", json!({ "title": "Do it" }), session.clone());
        let start = context_text(block_on(session_start(json!({ "session_id": "s-1" }), ctx(session.clone())))).unwrap();
        assert!(start.contains("Wings Issues is the local tracker for web"));
        assert!(start.contains("This session is on WEB-1 \""));
        assert!(block_on(session_start(json!({ "session_id": "s-1" }), json!({ "project": null, "session": null }))).is_none());
        let bash = |command: &str| block_on(command_check(json!({ "session_id": "s-1", "tool_name": "Bash", "tool_input": { "command": command } }), ctx(session.clone())));
        let Some(Say::Deny(reason)) = bash("git commit -m \"WEB-1 done\"") else { panic!("denied") };
        assert!(reason.starts_with("WEB-1 is a local Wings issue"));
        assert!(bash("git commit -m \"done\"").is_none());
        settings::set_keep_local(false).unwrap();
        assert!(bash("git commit -m \"WEB-1 done\"").is_none(), "with the setting off nothing is denied");
    }

    /// Answers the turn's git calls in `/work/web` as a repo where the session committed "Fix: a" and left b.md changed.
    fn repo() {
        wings_plugin::host::testing::answer(|method, params| {
            if method != "exec" {
                return Ok(Value::Null);
            }
            assert_eq!(params["cwd"].as_str(), Some("/work/web"));
            let stdout = match params["args"][0].as_str().unwrap() {
                "rev-parse" => "/work/web\nfeed0000\n",
                "log" => "abc123def456\x1fFix: a\0\nsrc/a.ts\0fedcba987654\x1fSomeone else's\0\nz.rs\0",
                "diff" => "4\t1\tsrc/a.ts\02\t0\tb.md\0",
                "status" => " M b.md\0",
                other => panic!("{other}"),
            };
            Ok(json!({ "code": 0, "stdout": stdout, "stderr": "" }))
        });
    }

    fn at(ms: f64) {
        crate::writer::CLOCK.with(|c| c.set(ms));
    }

    #[test]
    fn a_turn_links_the_commits_it_made_fills_files_changed_and_keeps_its_last_words_for_the_next_session() {
        memory::reset(&[]);
        repo();
        at(10.0);
        let session = json!({ "id": "t-1", "name": "turn agent", "kind": "claude" });
        let open = tool("create", json!({ "title": "Turned", "status": "in_progress" }), session.clone()).split(' ').nth(1).unwrap().to_owned();
        let log_before = stored_issue(&open).log.len();
        let say = |id: &str, prompt: &str| block_on(prompt_submit(json!({ "session_id": id, "cwd": "/work/web", "prompt": prompt }), ctx(json!({ "id": id, "name": "turn agent", "kind": "claude" }))));
        let call = |id: &str, tool: &str, input: Value| block_on(command_check(json!({ "session_id": id, "tool_name": tool, "tool_input": input }), ctx(session.clone())));
        let stop_with = |id: &str, said: &str| block_on(stop(json!({ "session_id": id, "cwd": "/work/web", "last_assistant_message": said }), ctx(session.clone())));

        at(20.0);
        say("t-1", "fix a and b");
        call("t-1", "Edit", json!({ "file_path": "/work/web/b.md" }));
        call("t-1", "Bash", json!({ "command": "git commit -am \"Fix: a\"" }));
        at(30.0);
        assert!(stop_with("t-1", "Fixed a.\n\nNext: b.").is_none(), "it answers with nothing");
        let issue = stored_issue(&open);
        assert_eq!(issue.links.as_ref().unwrap().commits.as_deref(), Some(&["abc123d".to_owned()][..]), "only the commit it made");
        assert_eq!(issue.log.len(), log_before + 1, "the commit link, no note");
        let rows: Vec<(&str, &str)> = issue.files.as_ref().unwrap().iter().map(|f| (f.path.as_str(), f.what.as_str())).collect();
        assert_eq!(rows, [("b.md", "changed (+2 -0)"), ("src/a.ts", "changed (+4 -1)")]);
        assert_eq!(issue.sessions[0].last, Some(crate::domain::LastTurn { at: 30.0, said: "Fixed a. Next: b.".into(), uncommitted: vec!["b.md".into()] }));
        assert!(tool("get", json!({ "key": open }), session.clone()).contains("last seen 1970-01-01T00:00Z\n    Last turn ended 1970-01-01T00:00Z: Fixed a. Next: b.\n    Not committed then: b.md\n"));

        // Another session picking it up is told where it was left, at its start and when it sets it in progress.
        let next = json!({ "id": "t-2", "name": "next agent", "kind": "claude" });
        let picked = tool("update", json!({ "key": open, "status": "in_progress" }), next.clone());
        assert!(picked.ends_with(&format!("\nWhere the last turn on {open} left off (turn agent, 1970-01-01T00:00Z): Fixed a. Next: b. Not committed then: b.md.")), "{picked}");
        tool("log", json!({ "key": open, "text": "on it" }), next.clone());
        let start = context_text(block_on(session_start(json!({ "session_id": "t-2" }), ctx(next.clone())))).unwrap();
        assert!(!start.contains("Where the last turn"), "nothing new since it last worked on it");

        // A turn that only answers leaves the last words. One you stop is recorded at the next message, without them.
        at(40.0);
        say("t-1", "what is b?");
        stop_with("t-1", "b is a file.");
        assert_eq!(stored_issue(&open).sessions[0].last.as_ref().unwrap().said, "Fixed a. Next: b.");
        at(50.0);
        say("t-1", "change b");
        call("t-1", "Write", json!({ "file_path": "/work/web/b.md" }));
        at(60.0);
        say("t-1", "never mind");
        assert_eq!(stored_issue(&open).sessions[0].last.as_ref().unwrap().said, "");
        let start = context_text(block_on(session_start(json!({ "session_id": "t-2" }), ctx(next)))).unwrap();
        assert!(start.contains(&format!("Where the last turn on {open} left off (turn agent, 1970-01-01T00:00Z): (it ended without a closing message) Not committed then: b.md.")), "{start}");

        // A session on no issue, or one whose issue is done, is left alone.
        let snapshot = || memory::keys().iter().map(|k| (k.clone(), memory::peek(k))).collect::<Vec<_>>();
        tool("update", json!({ "key": open, "status": "done" }), session.clone());
        let before = snapshot();
        for id in ["nobody", "t-1"] {
            at(70.0);
            say(id, "go");
            call(id, "Edit", json!({ "file_path": "/work/web/b.md" }));
            at(80.0);
            stop_with(id, "Done.");
        }
        assert_eq!(snapshot(), before);
        assert!(block_on(stop(json!({ "session_id": "t-1" }), json!({ "project": null, "session": session }))).is_none());
    }

    #[test]
    fn each_message_in_a_session_whose_issue_is_in_review_asks_the_agent_to_settle_it_other_statuses_and_sessions_get_nothing() {
        memory::reset(&[]);
        let session = json!({ "id": "r-1", "name": "review agent", "kind": "claude" });
        let say = |id: &str| context_text(block_on(prompt_submit(json!({ "session_id": id, "prompt": "it works, done" }), ctx(json!({ "id": id, "name": "review agent", "kind": "claude" })))));
        let made = tool("create", json!({ "title": "Wait for the user" }), session.clone());
        let key = made.split(' ').nth(1).unwrap().to_owned();
        assert_eq!(say("r-1"), None, "to do");
        tool("update", json!({ "key": key, "status": "in_review" }), session.clone());
        assert!(say("r-1").unwrap().starts_with(&format!("This session's {key} \"Wait for the user\" is In review. If this message says the work is done")));
        assert_eq!(say("someone-else"), None);
        tool("update", json!({ "key": key, "status": "done" }), session.clone());
        assert_eq!(say("r-1"), None, "done");
    }

    /// What a session's message and the end of its turn read from storage: (entries, gets).
    fn session_turn(cached: bool) -> (usize, usize) {
        memory::reset(&[]);
        repo();
        let session = json!({ "id": "c-1", "name": "count agent", "kind": "claude" });
        for n in 0..40 {
            tool("create", json!({ "title": format!("Issue {n}") }), session.clone());
        }
        tool("log", json!({ "key": "WEB-5", "text": "started" }), session.clone());
        tool("update", json!({ "key": "WEB-5", "status": "in_progress" }), session.clone());
        crate::writer::NO_STORE_CACHE.with(|c| c.set(!cached));
        memory::clear_reads();
        block_on(prompt_submit(json!({ "session_id": "c-1", "cwd": "/work/web", "prompt": "go on" }), ctx(session.clone())));
        block_on(command_check(json!({ "session_id": "c-1", "tool_name": "Edit", "tool_input": { "file_path": "/work/web/b.md" } }), ctx(session.clone())));
        block_on(stop(json!({ "session_id": "c-1", "last_assistant_message": "Done." }), ctx(session)));
        crate::writer::NO_STORE_CACHE.with(|c| c.set(false));
        memory::reads()
    }

    #[test]
    fn a_session_message_and_the_end_of_its_turn_read_no_entries_from_storage_once_main_has_the_project() {
        let before = session_turn(false);
        let after = session_turn(true);
        eprintln!("session before (entries, gets) {before:?}, after {after:?}");
        assert!(before.0 >= 2);
        // The one get is the sidebar's sort order, which it reads as it refreshes after the write.
        assert_eq!(after, (0, 1));
    }
}

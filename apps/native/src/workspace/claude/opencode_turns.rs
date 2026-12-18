//! An OpenCode session's turn, told to the plugins as the Claude Code hooks it stands for (`UserPromptSubmit`,
//! `PreToolUse`, `Stop`), so the Issues plugin records it like a Claude Code turn. OpenCode can't take a refusal or
//! extra context from a hook this way, so the plugins' answers are ignored.
//!
//! The caller is the OpenCode session's own pane and the session it runs (kind opencode), not what `hook_session`
//! makes of a Claude Code hook: the issue the session touched through MCP carries that same session.

use gpui::App;
use serde_json::Value;
use wings_agents::opencode_turns::Turn;
use wings_connect::server::session_pane;

use super::Snapshot;
use crate::{
    page::{plugin::ClaudeCaller, plugin::Running, runtime::Reply},
    workspace::Workspace,
};

/// One step of a turn, ready to send: the plugins that list the hook, and what they are told.
#[derive(Debug, PartialEq)]
pub(super) struct Delivery {
    pub(super) plugins: Vec<String>,
    pub(super) event: &'static str,
    pub(super) input: Value,
    pub(super) caller: ClaudeCaller,
}

/// Where `turn` goes, or `None` when no plugin hooks it or no pane runs its session. A child session never gets here
/// (the stream's reader drops it), and a session no pane runs has no project to record the turn in.
pub(super) fn route(snapshot: &Snapshot, turn: &Turn, plugins: Vec<String>) -> Option<Delivery> {
    let pane = session_pane(&snapshot.agents, turn.session())?;
    let (event, input) = turn.hook();
    Some(Delivery { plugins, event, input, caller: snapshot.caller(Some(pane)) })
}

fn send(running: &Running, delivery: Delivery) {
    for plugin in &delivery.plugins {
        // Nobody waits for the answer.
        let (reply, _answer) = Reply::channel();
        running.call_for_claude(plugin, delivery.event, delivery.input.clone(), &delivery.caller, true, reply);
    }
}

impl Workspace {
    /// Tells the plugins that hook it one step of an OpenCode session's turn. Runs once per step, as the step happens.
    pub(in crate::workspace) fn publish_turn(&self, turn: &Turn, cx: &App) {
        let running = &self.plugin_env.running;
        let plugins = running.hooked(turn.hook().0);
        if plugins.is_empty() {
            return;
        }
        // Only what finding the pane and its project needs, not the shells and tabs a tool call's snapshot reads.
        let snapshot = Snapshot { panes: self.pane_rows(cx), agents: self.agents.values().cloned().collect(), spaces: self.spaces.spaces(), ..Snapshot::default() };
        if let Some(delivery) = route(&snapshot, turn, plugins) {
            send(running, delivery);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use wings_agents::detect::{Agent, AgentKind, AgentState};
    use wings_connect::panes::PaneRow;
    use wings_spaces::spaces::Space;

    fn agent(pane: &str, kind: AgentKind, session: &str) -> Agent {
        Agent {
            pane_id: pane.into(),
            space_id: "/work".into(),
            pid: 1,
            kind,
            session_id: Some(session.into()),
            name: Some("plan".into()),
            state: AgentState::Working,
            waiting_for: None,
            args: vec![],
            launcher: None,
            started_at: 0,
            state_since: None,
            direct: true,
            summary: None,
            weak_name: false,
            claude_dir: None,
        }
    }

    /// A project `/work` with two panes: 3 runs OpenCode in session `ses_a`, 4 runs Claude Code.
    fn snapshot() -> Snapshot {
        let row = |id: &str| PaneRow { id: id.into(), space_id: "/work".into(), cwd: "/work".into(), command: None, title: String::new() };
        let space = Space { id: "/work".into(), name: "Work".into(), path: "/work".into(), parent: None, added_at: None, pinned: false, worktree_include: None, worktree_setup: None, claude_account: None, always_load: None, color: None, home: None, agent_session: None };
        Snapshot {
            panes: vec![row("3"), row("4")],
            agents: vec![agent("3", AgentKind::Opencode, "ses_a"), agent("4", AgentKind::Claude, "ses_claude")],
            spaces: vec![space],
            ..Snapshot::default()
        }
    }

    fn steps(session: &str) -> [Turn; 3] {
        let (cwd, session) = ("/work".to_owned(), session.to_owned());
        [
            Turn::Started { session: session.clone(), cwd: cwd.clone() },
            Turn::Tool { session: session.clone(), cwd: cwd.clone(), tool_name: "Edit".into(), tool_input: json!({ "file_path": "/work/a.rs" }) },
            Turn::Ended { session, cwd, said: "Done.".into() },
        ]
    }

    #[test]
    fn a_turn_step_goes_to_the_plugins_that_hook_it_as_the_opencode_session_in_its_pane() {
        let snapshot = snapshot();
        let caller = ClaudeCaller {
            pane_id: Some("3".into()),
            project: json!({ "id": "/work", "name": "Work", "path": "/work" }),
            session: json!({ "id": "ses_a", "name": "plan", "kind": "opencode" }),
        };
        let sent: Vec<Delivery> = steps("ses_a").iter().filter_map(|turn| route(&snapshot, turn, vec!["tasks".into()])).collect();
        let inputs = [
            ("UserPromptSubmit", json!({ "hook_event_name": "UserPromptSubmit", "session_id": "ses_a", "cwd": "/work", "prompt": "" })),
            ("PreToolUse", json!({ "hook_event_name": "PreToolUse", "session_id": "ses_a", "cwd": "/work", "tool_name": "Edit", "tool_input": { "file_path": "/work/a.rs" } })),
            ("Stop", json!({ "hook_event_name": "Stop", "session_id": "ses_a", "cwd": "/work", "last_assistant_message": "Done." })),
        ];
        let expected: Vec<Delivery> = inputs.into_iter().map(|(event, input)| Delivery { plugins: vec!["tasks".into()], event, input, caller: caller.clone() }).collect();
        assert_eq!(sent, expected);
    }

    #[test]
    fn a_session_no_pane_runs_or_that_claude_code_runs_reaches_no_plugin() {
        let snapshot = snapshot();
        for session in ["ses_unknown", "ses_child", "ses_claude"] {
            assert!(steps(session).iter().all(|turn| route(&snapshot, turn, vec!["tasks".into()]).is_none()), "{session}");
        }
        // Two panes claiming one session can't say which is the caller.
        let mut twice = snapshot;
        twice.agents.push(agent("4", AgentKind::Opencode, "ses_a"));
        assert!(route(&twice, &steps("ses_a")[0], vec!["tasks".into()]).is_none());
    }
}

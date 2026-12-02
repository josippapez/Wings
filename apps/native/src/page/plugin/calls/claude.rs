//! Claude Code's calls of a plugin's main, as the socket hands them on: its MCP tools and its hooks (`onHook`), each with
//! the pane, project and session it came from.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::page::{
    plugin::{
        Access, ClaudeCaller, PluginHost,
        testing::{Rig, WAIT, plugin},
    },
    runtime::{
        Reply,
        fake::{self, Cx, Guest},
    },
};

/// The main of `tasks`: the tool `where`, and the hooks `SessionStart` and `PreToolUse`, which answer as a frame's
/// `onTool` and `onHook` handlers do, with a `toolDone` call.
struct Tasks;

impl Guest for Tasks {
    fn deliver(&mut self, cx: &mut Cx<'_>, kind: &str, token: u32, text: &str) {
        if kind != "tool" {
            return;
        }
        let call: Value = serde_json::from_str(text).unwrap();
        let (pane, project, session) = (
            call["paneId"].as_str().unwrap_or_default(),
            call["project"]["name"].as_str().unwrap_or_default(),
            call["session"]["id"].as_str().unwrap_or_default(),
        );
        let input = &call["arguments"];
        let answer = match call["name"].as_str() {
            Some("where") => format!("{pane} {project} {session}"),
            Some("SessionStart") => json!({ "context": format!(
                "hello {} from {pane} in {project} as {session}",
                input["source"].as_str().unwrap_or_default()
            ) })
            .to_string(),
            Some("PreToolUse") if input["tool_input"]["command"].as_str().is_some_and(|c| c.contains("push")) => {
                json!({ "deny": "no pushing" }).to_string()
            }
            _ => "{}".into(),
        };
        cx.call("toolDone", json!({ "token": token, "text": answer, "isError": false }));
    }
}

/// A running plugin `tasks` with the tool `where` and the hooks `SessionStart` and `PreToolUse`.
fn tasks(rig: &Rig) -> Arc<PluginHost> {
    let tasks = plugin(json!({
        "id": "tasks",
        "contributes": {
            "mcpTools": [
                { "name": "where", "description": "where", "inputSchema": { "type": "object" } },
                { "name": "quiet", "description": "quiet", "inputSchema": { "type": "object" }, "cliOnly": true, "maxSeconds": 615 },
                { "name": "early", "description": "early", "inputSchema": { "type": "object" }, "alwaysLoad": true },
            ],
            "hooks": ["SessionStart", "PreToolUse", "UserPromptSubmit"],
        },
    }));
    let host = Arc::new(PluginHost::with_access(
        rig.root.config("tasks"),
        Access {
            plugin: tasks.clone(),
            builtin: true,
            env: rig.env.clone(),
        },
    ));
    host.start_main(&fake::source("main", || Box::new(Tasks)), |_| {})
    .unwrap();
    rig.env.running.add(&tasks, true, &host);
    host
}

fn caller() -> ClaudeCaller {
    ClaudeCaller {
        pane_id: Some("3".into()),
        project: json!({ "id": "/work", "name": "Work", "path": "/work" }),
        session: json!({ "id": "s1", "name": null, "kind": "claude" }),
    }
}

/// What the plugin answered Claude, waiting for its main to start.
fn ask(rig: &Rig, tool: &str, input: Value, hook: bool) -> Value {
    let started = std::time::Instant::now();
    loop {
        let (reply, answer) = Reply::channel();
        rig.env
            .running
            .call_for_claude("tasks", tool, input.clone(), &caller(), hook, reply);
        match answer.wait(WAIT).expect("the plugin answers") {
            Ok(json) => return serde_json::from_str(&json).unwrap(),
            Err(still) if still.contains("still starting") && started.elapsed() < WAIT => {
                std::thread::sleep(std::time::Duration::from_millis(20))
            }
            Err(error) => panic!("{error}"),
        }
    }
}

#[test]
fn a_hook_reaches_the_plugins_on_hook_with_who_called_and_its_answer_comes_back() {
    let rig = Rig::new(json!({}), vec![]);
    let _tasks = tasks(&rig);
    let start =
        json!({ "hook_event_name": "SessionStart", "source": "startup", "session_id": "s1" });
    assert_eq!(
        ask(&rig, "SessionStart", start, true),
        json!({ "text": r#"{"context":"hello startup from 3 in Work as s1"}"#, "isError": false })
    );
    // An empty context says nothing, and a refusal comes back as `deny`.
    let push = json!({ "hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": { "command": "git push" } });
    assert_eq!(
        ask(&rig, "PreToolUse", push, true)["text"],
        r#"{"deny":"no pushing"}"#
    );
    assert_eq!(rig.env.running.hooked("PreToolUse"), ["tasks"]);
    assert!(rig.env.running.hooked("Journal").is_empty());
}

#[test]
fn a_tool_call_from_claude_carries_its_pane_project_and_session() {
    let rig = Rig::new(json!({}), vec![]);
    let _tasks = tasks(&rig);
    assert_eq!(
        ask(&rig, "where", json!({}), false),
        json!({ "text": "3 Work s1", "isError": false })
    );
    assert_eq!(rig.env.running.mcp_tools()[0]["name"], "tasks__where");
    // A hook the manifest doesn't declare, or a tool it doesn't, isn't run.
    let (reply, answer) = Reply::channel();
    rig.env
        .running
        .call_for_claude("tasks", "Journal", json!({}), &caller(), true, reply);
    assert_eq!(
        answer.wait(WAIT),
        Some(Err("tasks has no tool Journal".into()))
    );
    let (reply, answer) = Reply::channel();
    rig.env
        .running
        .call_for_claude("other", "where", json!({}), &caller(), false, reply);
    assert_eq!(
        answer.wait(WAIT),
        Some(Err("other is turned off in Wings".into()))
    );
}

#[test]
fn a_cli_only_tool_is_marked_in_the_list_and_still_answers_claude_and_other_plugins() {
    let rig = Rig::new(json!({}), vec![]);
    let _tasks = tasks(&rig);
    let listed = rig.env.running.mcp_tools();
    assert!(listed[0].get("cliOnly").is_none());
    // `alwaysLoad` becomes Claude Code's `_meta`; a tool without it carries none.
    assert_eq!(listed[2]["_meta"]["anthropic/alwaysLoad"], true);
    assert!(listed[0].get("_meta").is_none() && listed[1].get("_meta").is_none());
    assert_eq!((listed[1]["name"].as_str(), listed[1]["cliOnly"].as_bool()), (Some("tasks__quiet"), Some(true)));
    // The bridge hears how long a tool that waits on the person may take: without it, it cut a handoff off at 310 s.
    assert_eq!((listed[0].get("maxSeconds"), listed[1]["maxSeconds"].as_u64()), (None, Some(615)));
    // Claude's call (the `wings tasks quiet` command and a direct MCP call both come this way) is checked against all tools.
    ask(&rig, "where", json!({}), false);
    let (reply, answer) = Reply::channel();
    rig.env.running.call_for_claude("tasks", "quiet", json!({}), &caller(), false, reply);
    assert!(!matches!(answer.wait(WAIT), Some(Err(e)) if e.contains("has no tool")));
    // Another plugin's `callTool` goes through `Running::call_tool`, which has no idea of the flag.
    let (reply, answer) = Reply::channel();
    rig.env.running.call_tool(
        crate::page::plugin::ToolCall { target: "tasks".into(), tool: "quiet".into(), input: json!({}), project: None },
        reply,
    );
    assert!(!matches!(answer.wait(WAIT), Some(Err(e)) if e.contains("has no tool")));
}

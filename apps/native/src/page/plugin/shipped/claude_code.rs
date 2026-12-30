//! Claude Code's main, which runs the chats' agents.
use std::sync::Mutex;

use super::*;
use crate::page::runtime::{Link, Role};

const LINES: usize = 10_000;

/// Wings with one Claude Code left running by the main before, whose `LINES` lines it replays as the real one does.
struct Left {
    /// The number of each line the chat was sent.
    sent: Mutex<Vec<u64>>,
    done: Mutex<mpsc::Sender<Result<(), String>>>,
}

impl Link for Left {
    fn big_heap(&self) -> bool {
        true
    }
    fn broadcast(&self, _: String) -> Result<(), String> {
        Ok(())
    }
    fn storage(&self, _: Store) -> Result<String, String> {
        Ok("null".into())
    }
    fn call(&self, method: &str, params: serde_json::Value, reply: Reply) {
        match method {
            "processes" => reply.ok(json!([{ "id": "1", "token": "process-1", "program": "claude", "args": ["-p"], "cwd": "/repo",
                "note": { "key": "k1", "note": null, "acked": 0 }, "kept": LINES, "session": "s1" }]).to_string()),
            "adopt" => {
                std::thread::spawn(move || {
                    // All of them ready before the first goes, as Wings has them: made one at a time, the main kept up.
                    let lines: Vec<String> = (0..LINES).map(printed).collect();
                    let line = reply.lines_in_order();
                    lines.iter().all(|text| line(text))
                });
            }
            "sendFrame" => {
                if params["frame"]["type"] == "x.claude.line" {
                    let mut sent = self.sent.lock().unwrap();
                    sent.push(params["frame"]["line"]["n"].as_u64().unwrap());
                    if sent.len() == LINES {
                        let _ = self.done.lock().unwrap().send(Ok(()));
                    }
                }
                reply.ok("null".into());
            }
            _ => reply.ok("null".into()),
        }
    }
}

/// Line `n` of a reply as Claude Code streams it, for which the plugin sends two frames.
fn printed(n: usize) -> String {
    let event = match n {
        0 => json!({ "type": "message_start", "message": { "id": "m1", "type": "message", "role": "assistant", "model": "claude-opus-5-5", "content": [], "usage": { "input_tokens": 1, "output_tokens": 1 } } }),
        1 => json!({ "type": "content_block_start", "index": 0, "content_block": { "type": "text", "text": "" } }),
        _ => json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": "word " } }),
    };
    json!({ "type": "stream_event", "event": event, "session_id": "s1", "parent_tool_use_id": null, "n": n }).to_string()
}

/// An update of the plugin in a long turn: the answers to what it sent waited behind the lines still to come, and it
/// was stopped at 4,096 of them, with every Claude it ran.
#[test]
fn claude_code_takes_over_a_long_turn_and_sends_the_chat_every_line() {
    let (done, finished) = mpsc::channel();
    let link = std::sync::Arc::new(Left { sent: Mutex::default(), done: Mutex::new(done.clone()) });
    let _main = PageRuntime::open_plugin(module("claude-code", "main"), Role::Main, link.clone(), move |event| {
        if let Event::Error { message, .. } = event {
            let _ = done.send(Err(message));
        }
    })
    .unwrap();
    finished.recv_timeout(std::time::Duration::from_secs(120)).expect("the lines to go to the chat").unwrap();
    assert!(link.sent.lock().unwrap().iter().copied().eq(0..LINES as u64), "every line, in order");
}

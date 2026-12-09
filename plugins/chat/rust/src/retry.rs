//! Try again under a reply that failed because the API was overloaded or the connection was lost. The turn's `result`
//! line says why it failed: `api_error_status` (an HTTP code, absent when nothing was answered), `api_error_type` (the
//! response body's `error.type`, like `overloaded_error`) and `api_error` (Claude Code's own kind, like
//! `connection_failed`). Shapes are from Claude Code 2.1.334's schema. Sending the last prompt again is all a retry is.

use serde_json::Value;

#[cfg(any(feature = "chat", test))]
use crate::session::{Row, Session};

/// HTTP statuses that say "not now": the request timed out, the account is rate limited, or the server failed or is
/// overloaded (529).
const BUSY: [u64; 7] = [408, 429, 500, 502, 503, 504, 529];

/// Claude Code's own kinds of failure that a second try can get past.
const LOST: [&str; 5] = ["connection_failed", "request_timeout", "stream_idle_timeout", "no_response", "computer_slept"];

/// Whether the failed `result` line is one that sending the prompt again can fix.
pub fn retryable(result: &Value) -> bool {
    result["api_error_status"].as_u64().is_some_and(|status| BUSY.contains(&status))
        || result["api_error_type"] == "overloaded_error"
        || result["api_error"].as_str().is_some_and(|kind| LOST.contains(&kind))
}

/// The prompt to send again: the last message you typed, as long as it has no pictures (those aren't kept in the item).
#[cfg(any(feature = "chat", test))]
pub fn prompt(session: &Session) -> Option<String> {
    match session.rows_in(..).rev().find(|(_, row)| matches!(row, Row::Message { .. })) {
        Some((_, Row::Message { said, pictures: [] })) => Some(said.to_owned()),
        _ => None,
    }
}

/// Sends the last prompt again.
#[cfg(feature = "chat")]
fn again() {
    if let Some(said) = crate::chat::with(|c| prompt(&c.session)) {
        crate::chat::send_text(&said);
    }
}

/// The Try again button, under the last error of the conversation, when the turn failed for a reason a retry can fix.
#[cfg(feature = "chat")]
pub fn button(at: usize, c: &crate::chat::Chat) -> Option<wings_plugin::ui::Node> {
    use wings_plugin::ui::{button, row};
    let shown = c.session.retryable && at + 1 == c.session.walk().end && !c.session.working && prompt(&c.session).is_some();
    shown.then(|| row().child(button("Try again", "default", false, again).prop("size", "sm")))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::session::Item;

    fn failed(extra: Value) -> Session {
        let mut session = Session::default();
        session.send("fix the parser", &[], 1, 1);
        let mut line = json!({ "type": "result", "subtype": "success", "is_error": true, "result": "API Error: Overloaded" });
        line.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        session.hear(&line);
        session
    }

    #[test]
    fn an_overloaded_reply_or_a_lost_connection_can_be_tried_again_and_a_bad_request_cannot() {
        assert!(failed(json!({ "api_error_status": 529 })).retryable);
        assert!(failed(json!({ "api_error_type": "overloaded_error" })).retryable);
        assert!(failed(json!({ "api_error": "connection_failed", "api_error_status": null })).retryable);
        assert!(!failed(json!({ "api_error_status": 400, "api_error": "prompt_too_long" })).retryable);
        assert!(!failed(json!({})).retryable);
    }

    #[test]
    fn the_prompt_to_send_again_is_the_last_one_you_typed() {
        let session = failed(json!({ "api_error_status": 503 }));
        assert_eq!(prompt(&session).as_deref(), Some("fix the parser"));
    }

    #[test]
    fn a_later_message_or_a_good_turn_takes_the_retry_away() {
        let mut session = failed(json!({ "api_error_status": 529 }));
        session.hear(&json!({ "type": "result", "subtype": "success", "is_error": false, "result": "done", "duration_ms": 5, "num_turns": 1 }));
        assert!(!session.retryable);
    }

    #[cfg(feature = "chat")]
    #[test]
    fn the_failed_reply_shows_try_again_only_under_the_last_error_while_claude_is_idle() {
        use crate::chat;
        chat::with(|c| {
            c.session = failed(json!({ "api_error_status": 529 }));
            let at = c.session.items.len() - 1;
            let shown = wings_plugin::ui::tree_json(crate::view::item_node(at, c.session.row_at(at).unwrap(), c, true).unwrap()).to_string();
            assert!(shown.contains("API Error: Overloaded") && shown.contains("Try again"), "{shown}");
            // Only the last error has it, and not while Claude works.
            c.session.working = true;
            assert!(button(c.session.items.len() - 1, c).is_none());
            c.session.working = false;
            c.session.items.push(Item::Text("later".into()));
            assert!(button(c.session.items.len() - 2, c).is_none());
        });
    }
}

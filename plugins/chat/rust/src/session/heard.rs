//! What a line Claude Code printed changed that the chat acts on beyond drawing the session again: `Session::hear`
//! answers each line with a `Heard`, so the chat reads no line itself for what the session understands.

use serde_json::Value;

/// What one line heard (with what built up since the chat last heard one, like a reset or a refusal's Edit) asks of the
/// chat.
#[derive(Debug, Default, PartialEq)]
pub struct Heard {
    /// The session's id, when this line named it or named a new one.
    pub named: Option<String>,
    /// Claude stopped working with this line: a turn ended.
    pub ended: bool,
    /// The limit reset the chat keeps for its continue changed.
    pub limit_changed: bool,
    /// Claude Code said how much of the plan is used (`rate_limit_event`).
    pub plan_used: bool,
    /// Claude Code answered a request for the plan's usage.
    pub usage_answered: bool,
    /// Files may have changed: a call that can change them ended, the code was restored, or a turn's result came.
    pub files: bool,
    /// The session was renamed, which its transcript has by now (`session_title_changed`).
    pub renamed: bool,
    /// A rewound conversation gives this message back to the message box.
    pub restored: Option<String>,
    /// Claude Code hadn't finished the turn when asked to take the refused message out: ask again soon (`refusal.rs`).
    pub take_back_again: bool,
    /// The conversation was cleared, so the page drops what it kept of it.
    pub cleared: bool,
    /// Claude Code moved the session into a worktree or back out of it: the folder it works in now.
    pub moved: Option<String>,
    /// What to tell you, as (title, body), when you aren't looking.
    pub alerts: Vec<(String, String)>,
    /// A mod's toast is shown, for this long (ms), after which it goes.
    pub toast_ms: Option<u32>,
    /// A mod booked a notification this long from now (ms).
    pub notify_in: Option<u64>,
}

/// How long a toast shows when its line doesn't say, and at most (ms).
const TOAST_MS: u64 = 4_000;
const TOAST_MOST_MS: u64 = 60_000;

impl Heard {
    /// What `line` says by itself, at `now` (ms), with no session to hear it: of the plan, a turn's result, a rename and a
    /// mod's toast or booked notification.
    pub fn of_line(line: &Value, now: u64) -> Self {
        let system = |subtype: &str| line["type"] == "system" && line["subtype"] == subtype;
        Self {
            plan_used: line["type"] == "rate_limit_event",
            files: line["type"] == "result",
            renamed: system("session_title_changed"),
            toast_ms: system("ui_toast").then(|| line["timeout_ms"].as_u64().unwrap_or(TOAST_MS).min(TOAST_MOST_MS) as u32),
            notify_in: crate::mods::notify_wait(line, now),
            ..Self::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::session::Session;

    fn system(subtype: &str, more: Value) -> Value {
        let mut line = json!({ "type": "system", "subtype": subtype });
        line.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        line
    }

    fn requesting() -> Value {
        system("status", json!({ "status": "requesting" }))
    }

    fn result() -> Value {
        json!({ "type": "result", "subtype": "success", "is_error": false })
    }

    #[test]
    fn the_line_that_names_the_session_says_its_id_once() {
        let mut session = Session::default();
        let init = system("init", json!({ "session_id": "s1" }));
        assert_eq!(session.hear(&init).named.as_deref(), Some("s1"));
        assert_eq!(session.hear(&init).named, None, "the same id again is no news");
        assert_eq!(session.hear(&system("init", json!({ "session_id": "s2" }))).named.as_deref(), Some("s2"));
    }

    #[test]
    fn the_result_that_stops_claude_working_ends_the_turn() {
        let mut session = Session::default();
        assert!(!session.hear(&requesting()).ended);
        let heard = session.hear(&result());
        assert!(heard.ended && heard.files, "{heard:?}");
        assert!(!session.hear(&result()).ended, "a turn ends once");
    }

    #[test]
    fn a_limit_hit_changes_the_reset_the_chat_keeps_and_says_the_plan_was_used() {
        let mut session = Session::default();
        let hit = json!({ "type": "rate_limit_event", "rate_limit_info": { "status": "rejected", "resetsAt": 1795030200, "rateLimitType": "five_hour" } });
        let heard = session.hear(&hit);
        assert!(heard.plan_used && heard.limit_changed, "{heard:?}");
        let heard = session.hear(&hit);
        assert!(heard.plan_used && !heard.limit_changed, "the same reset again: {heard:?}");
        assert!(!session.hear(&result()).plan_used);
    }

    #[test]
    fn a_rename_says_the_transcript_has_the_new_title() {
        let mut session = Session::default();
        assert!(session.hear(&system("session_title_changed", json!({ "title": "Hello" }))).renamed);
        assert!(!session.hear(&system("init", json!({ "session_id": "s1" }))).renamed);
    }

    #[test]
    fn a_toast_says_how_long_it_shows() {
        let mut session = Session::default();
        let toast = |timeout: Value| system("ui_toast", json!({ "plugin": "p", "text": "hi", "timeout_ms": timeout }));
        assert_eq!(session.hear(&toast(json!(1_500))).toast_ms, Some(1_500));
        assert_eq!(session.hear(&toast(Value::Null)).toast_ms, Some(4_000));
        assert_eq!(session.hear(&toast(json!(600_000))).toast_ms, Some(60_000));
        assert_eq!(session.hear(&result()).toast_ms, None);
    }

    #[test]
    fn a_notification_booked_for_later_says_when_from_the_sessions_clock() {
        let mut session = Session::default();
        session.now = 10_000;
        let notify = system("ui_notify", json!({ "plugin": "p", "key": "k", "title": "t", "text": "x", "at": 12_500 }));
        assert_eq!(session.hear(&notify).notify_in, Some(2_500));
        assert_eq!(session.hear(&system("ui_notify", json!({ "plugin": "p", "key": "k", "title": "t", "text": "x" }))).notify_in, None, "now");
    }

    #[test]
    fn a_clear_by_click_comes_out_with_the_next_line_once() {
        let mut session = Session::default();
        session.reset("new");
        assert!(session.hear(&requesting()).cleared);
        assert!(!session.hear(&result()).cleared);
    }

    #[test]
    fn a_transcript_read_back_leaves_what_it_changed_for_the_next_line() {
        let mut session = Session::default();
        session.take_in(&json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "id": "e1", "name": "Edit", "input": {} }] } }));
        session.take_in(&json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "tool_use_id": "e1", "content": "done" }] } }));
        session.take_in(&system("init", json!({ "session_id": "s1" })));
        let heard = session.hear(&system("session_title_changed", json!({ "title": "Hello" })));
        assert!(heard.files, "the edit read back still has git asked again");
        assert_eq!(heard.named, None, "an id read back is no news");
        assert!(!session.hear(&system("session_title_changed", json!({ "title": "Hello" }))).files);
    }
}

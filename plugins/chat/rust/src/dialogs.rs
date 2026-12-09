//! The other `request_user_dialog` kinds this chat answers besides the refusal's (`refusal.rs`). Claude Code sends a kind
//! only to a host that lists it in `supportedDialogKinds` on `initialize` (`Session::opening`, `KINDS`), and each is
//! answered once, from a click, with `{ behavior: "completed", result }` or `{ behavior: "cancelled" }` for a dismissal.
//!
//! - `fable_overage_consent_prompt`: a model that runs on usage credits, which you can continue with, switch away from, or
//!   (on a seat that doesn't pay for them) ask your admin for. Payload (Claude Code 2.1.334): `overagesEnabled`,
//!   `modelName?`, `model?`, `leftOutOf?: "plan" | "seat"`, `endedOn?` (a date, or false), `member?`, `request?{ greyed? }`,
//!   `balanceCents?`, `currency?`. Result `consent`, `switch_default`, `request_admin` or `cancelled`. The words are the
//!   terminal dialog's (`oGn`, `V1a`).
//! - `auto_mode_server_fallback`: auto mode fell back to billed classifier requests and needs a person's
//!   acknowledgement. Payload `{ gatewayHost?, title, paragraphs[], helpUrl }`, result `continue`, `interrupt` or
//!   `cancelled`. Claude Code treats a dismissal as interrupt.
//!
//! Not built: `enum_prompt`. Its payload and result schema are built where Claude Code defines the kind, and the installed
//! bundle holds no definition of them to read.

use serde_json::json;

use crate::session::{Item, Session};

pub use claude_code_parse::dialogs::{AUTO_KIND, AutoFallback, Consent, FABLE_KIND};

/// The kinds the chat declares in `initialize.supportedDialogKinds`: the refusal's and these.
pub const KINDS: [&str; 3] = [crate::refusal::KIND, FABLE_KIND, AUTO_KIND];

/// How you answer a dialog of either kind.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Choice {
    /// Fable: go on with the model on usage credits.
    Consent,
    /// Fable: use the default model for the session.
    SwitchDefault,
    /// Fable: ask your admin for usage credits.
    RequestAdmin,
    /// Auto mode: keep working with the billed classifier.
    Continue,
    /// Auto mode: stop the turn.
    Interrupt,
    /// You dismissed it.
    Cancel,
}

impl Choice {
    fn result(self) -> Option<&'static str> {
        match self {
            Choice::Consent => Some("consent"),
            Choice::SwitchDefault => Some("switch_default"),
            Choice::RequestAdmin => Some("request_admin"),
            Choice::Continue => Some("continue"),
            Choice::Interrupt => Some("interrupt"),
            Choice::Cancel => None,
        }
    }
}

fn answer_line(request: &str, choice: Choice) -> String {
    let response = match choice.result() {
        Some(result) => json!({ "behavior": "completed", "result": result }),
        None => json!({ "behavior": "cancelled" }),
    };
    crate::session::answer(request, response)
}

/// The line that answers `request` with `choice`, which takes the card away and leaves a note of what you chose.
impl Session {
    pub fn answer_dialog(&mut self, request: &str, choice: Choice) -> Option<String> {
        if let Some(at) = self.ops.consents.iter().position(|asked| asked.request == request) {
            let asked = self.ops.consents.remove(at);
            let said = match choice {
                Choice::Consent => format!("You chose to continue with {} on usage credits.", asked.name),
                Choice::SwitchDefault => "You chose to switch to the default model.".to_owned(),
                Choice::RequestAdmin => "You asked your admin for usage credits.".to_owned(),
                _ => "You chose not now.".to_owned(),
            };
            self.say(Item::Note(asked.title(), said));
            return Some(answer_line(request, choice));
        }
        let at = self.ops.fallbacks.iter().position(|asked| asked.request == request)?;
        let asked = self.ops.fallbacks.remove(at);
        let said = match choice {
            Choice::Continue => "You chose to continue.",
            _ => "You stopped the turn.",
        };
        self.say(Item::Note(asked.title, said.to_owned()));
        Some(answer_line(request, choice))
    }

    /// Takes a question away when Claude Code no longer needs the answer: the turn was stopped, or another client answered.
    pub fn withdraw_dialog(&mut self, request: &str) {
        self.ops.consents.retain(|asked| asked.request != request);
        self.ops.fallbacks.retain(|asked| asked.request != request);
    }

    /// Keeps the consent `asked`, with an alert the first time something asks you.
    pub fn ask_consent(&mut self, asked: Consent) {
        let said = (asked.title(), asked.body());
        self.ops.consents.push(asked);
        self.alert_dialog(said);
    }

    /// Keeps the fallback `asked`, with an alert the first time something asks you.
    pub fn ask_fallback(&mut self, asked: AutoFallback) {
        let said = (asked.title.clone(), asked.paragraphs.first().cloned().unwrap_or_default());
        self.ops.fallbacks.push(asked);
        self.alert_dialog(said);
    }

    fn alert_dialog(&mut self, (title, said): (String, String)) {
        if !std::mem::replace(&mut self.asked_you, true) {
            self.alerts.push((title, wings_plugin::format::truncate(&said, 200)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn request(kind: &str, payload: Value) -> Value {
        json!({ "type": "control_request", "request_id": "d1", "request": { "subtype": "request_user_dialog", "dialog_kind": kind, "payload": payload } })
    }

    fn sent(line: &str) -> Value {
        serde_json::from_str(line.trim()).unwrap()
    }

    fn response(session: &mut Session, choice: Choice) -> Value {
        sent(&session.answer_dialog("d1", choice).expect("an answer"))["response"]["response"].clone()
    }

    fn fable() -> Value {
        request(FABLE_KIND, json!({ "overagesEnabled": true, "modelName": "Fable 5", "model": "claude-fable-5", "leftOutOf": "plan", "endedOn": "2026-12-01", "balanceCents": 1250, "currency": "USD" }))
    }

    #[test]
    fn the_chat_declares_every_kind_it_answers() {
        assert_eq!(KINDS, ["refusal_fallback_prompt", "fable_overage_consent_prompt", "auto_mode_server_fallback"]);
    }

    #[test]
    fn each_fable_button_answers_in_the_shape_claude_code_reads() {
        for (choice, result) in [(Choice::Consent, "consent"), (Choice::SwitchDefault, "switch_default"), (Choice::RequestAdmin, "request_admin")] {
            let mut session = Session::default();
            let heard = session.hear(&fable());
            assert_eq!(session.ops.consents.len(), 1);
            assert_eq!(heard.alerts.len(), 1);
            let line = sent(&session.answer_dialog("d1", choice).unwrap());
            assert_eq!(line["response"]["request_id"], "d1");
            assert_eq!(line["response"]["response"], json!({ "behavior": "completed", "result": result }));
            assert!(session.ops.consents.is_empty());
            assert!(matches!(session.items.last(), Some(Item::Note(title, _)) if title.contains("usage credits")));
            assert_eq!(session.answer_dialog("d1", choice), None, "answered once");
        }
        let mut session = Session::default();
        session.hear(&fable());
        assert_eq!(response(&mut session, Choice::Cancel), json!({ "behavior": "cancelled" }));
    }

    #[test]
    fn an_auto_mode_notice_waits_as_a_card_and_answers_each_way() {
        let payload = json!({ "gatewayHost": "gw.example.com", "title": "We're changing auto mode", "paragraphs": ["It no longer charges.", "  ", "Ask your gateway."], "helpUrl": "https://example.com/help" });
        let mut session = Session::default();
        let heard = session.hear(&request(AUTO_KIND, payload.clone()));
        let [asked] = session.ops.fallbacks.as_slice() else { panic!("one card") };
        assert_eq!((asked.title.as_str(), asked.paragraphs.len(), asked.help_url.as_deref()), ("We're changing auto mode", 2, Some("https://example.com/help")));
        assert_eq!(heard.alerts.len(), 1);
        for (choice, expected) in [(Choice::Continue, json!({ "behavior": "completed", "result": "continue" })), (Choice::Interrupt, json!({ "behavior": "completed", "result": "interrupt" })), (Choice::Cancel, json!({ "behavior": "cancelled" }))] {
            if session.ops.fallbacks.is_empty() {
                session.hear(&request(AUTO_KIND, payload.clone()));
            }
            assert_eq!(response(&mut session, choice), expected);
        }
        // A notice with no title, or a link that isn't https, is not shown as one.
        assert!(AutoFallback::parse(&request(AUTO_KIND, json!({ "paragraphs": [] }))).is_none());
        assert_eq!(AutoFallback::parse(&request(AUTO_KIND, json!({ "title": "t", "paragraphs": [], "helpUrl": "javascript:x" }))).unwrap().help_url, None);
    }

    #[test]
    fn a_dialog_claude_code_withdraws_leaves() {
        let mut session = Session::default();
        session.hear(&fable());
        session.hear(&json!({ "type": "control_cancel_request", "request_id": "d1" }));
        assert!(session.ops.consents.is_empty());
        session.hear(&request(AUTO_KIND, json!({ "title": "t", "paragraphs": [] })));
        session.hear(&json!({ "type": "control_cancel_request", "request_id": "d1" }));
        assert!(session.ops.fallbacks.is_empty());
    }
}

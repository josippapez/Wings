//! A message another session sent this chat that Claude Code holds back instead of giving to Claude (`peer_message_hold`):
//! the session runs without asking, a setting holds such messages, or the sender runs in another permission mode. Without
//! an answer from a person it ends as `expired`, so the chat says at the start (`set_peer_delivery`) that it shows them, and
//! Claude Code keeps a hold on a different mode until you answer. Shapes are from Claude Code 2.1.333: the `held` and
//! `dropped` lines as it printed them (measured), `decide_held_peer_message`, its answer and `released` as its schema has them.
//!
//! The card has Deny, Deliver and Always deliver. Deliver and Always deliver are only there while Claude Code says a person
//! may deliver it (`can_deliver`): a setting that holds messages can only be overridden in the settings.

use serde_json::{Value, json};
use wings_plugin::format::truncate;

use crate::session::{Item, Session, request};

/// How much of what the sender is called is kept, and how many held messages a chat keeps: Claude Code says no limit.
const NAME_KEPT: usize = 80;
pub const MOST: usize = 50;

/// `said` as the sender gave it, with what could make it look like something else taken out: line ends and controls, and
/// characters that show nothing or turn the direction of text.
fn plain_name(said: &str) -> String {
    let hidden = |c: char| matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}');
    let words: String = said.chars().filter(|c| !hidden(*c)).map(|c| if c.is_control() { ' ' } else { c }).collect();
    truncate(&words.split_whitespace().collect::<Vec<_>>().join(" "), NAME_KEPT)
}

/// A `held` line with only what `hear` reads of it, each cut, to keep with the program.
pub fn kept(line: &Value) -> Value {
    let text = |value: &Value, most: usize| value.as_str().map(|said| said.chars().take(most).collect::<String>());
    let name = |key: &str| line[key].as_str().map(plain_name);
    let words = line["preview"]["text"].as_str().unwrap_or_default();
    let whole = line["preview"]["is_whole"] != false && words.chars().count() <= TEXT_KEPT;
    json!({
        "type": "system", "subtype": "peer_message_hold", "state": "held",
        "hold_id": text(&line["hold_id"], NAME_KEPT), "from": name("from"), "from_name": name("from_name"),
        "cause": text(&line["cause"], NAME_KEPT), "can_deliver": line["can_deliver"] == true,
        "always_scope": text(&line["always_scope"], NAME_KEPT), "session_class": text(&line["session_class"], NAME_KEPT),
        "preview": { "text": truncate(words, TEXT_KEPT), "is_whole": whole, "other_blocks": line["preview"]["other_blocks"].as_u64() },
    })
}

/// The opening request that says this chat shows held messages.
pub const PEER: &str = "peer-delivery";

/// The id of a request that answers a held message, followed by the hold's id.
const ANSWER: &str = "held-";

/// How much of the sender's words the card keeps.
const TEXT_KEPT: usize = 800;

/// The opening request: from now on a held message comes with the sender's words, and one held for another permission mode
/// waits for you instead of expiring.
pub fn opening() -> String {
    request(PEER, json!({ "subtype": "set_peer_delivery", "shows_held_messages": true }))
}

#[derive(Debug, Clone, PartialEq)]
pub struct Held {
    /// What Claude Code answers by (`hold_id`).
    pub id: String,
    /// The sender's session.
    pub from: String,
    /// What the sender calls itself, which can be anything.
    pub name: Option<String>,
    /// The sender's words, which are untrusted: they are shown to you and read by no model until the message is delivered.
    pub text: String,
    /// That the sender's words are cut, had characters removed or leave out images and files.
    pub partial: bool,
    pub cause: Option<String>,
    pub can_deliver: bool,
    /// The narrowest "always" that covers this sender, `mine` or `anyone`.
    pub always: Option<String>,
    /// Whether this session asks before acting (`prompting`) or runs without asking (`bypass`).
    pub class: String,
    /// You pressed a button and Claude Code has not answered yet.
    pub answering: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Decision {
    Deny,
    Deliver,
    Always,
}

/// Takes in a `peer_message_hold` line. Lines without a `hold_id` are for a message only a service delivers, which this chat
/// can't answer.
pub fn hear(session: &mut Session, line: &Value) {
    let Some(id) = line["hold_id"].as_str().filter(|id| id.len() <= NAME_KEPT) else {
        return;
    };
    let said = |key: &str| line[key].as_str().map(str::trim).filter(|said| !said.is_empty());
    let from = said("from").map(plain_name).filter(|from| !from.is_empty()).unwrap_or_else(|| "another session".to_owned());
    match line["state"].as_str().unwrap_or_default() {
        "held" => {
            let preview = &line["preview"];
            let words = preview["text"].as_str().unwrap_or_default();
            let held = Held {
                id: id.to_owned(),
                from: from.clone(),
                name: said("from_name").map(plain_name).filter(|name| !name.is_empty() && *name != from),
                text: truncate(words, TEXT_KEPT),
                partial: preview["is_whole"] == false || preview["other_blocks"].as_u64().unwrap_or(0) > 0 || words.chars().count() > TEXT_KEPT,
                cause: said("cause").map(str::to_owned),
                can_deliver: line["can_deliver"] == true,
                always: line["always_scope"].as_str().filter(|_| line["can_deliver"] == true).map(str::to_owned),
                class: said("session_class").unwrap_or("prompting").to_owned(),
                answering: false,
            };
            // A repeat updates the same message.
            let full = session.ops.held.len() >= MOST;
            match session.ops.held.iter_mut().find(|known| known.id == id) {
                Some(known) => *known = Held { answering: known.answering && held.can_deliver == known.can_deliver, ..held },
                None if full => {}
                None => {
                    session.alerts.push((format!("{from} sent a message"), "Claude Code holds it until you answer".to_owned()));
                    session.ops.held.push(held);
                }
            }
        }
        "released" => finish(session, id, format!("Delivered the message from {from}")),
        "dropped" => {
            let why = match line["outcome"].as_str().unwrap_or_default() {
                "expired" => "expired before anyone answered it".to_owned(),
                "refused" => "was refused by your settings".to_owned(),
                "denied" => "was denied".to_owned(),
                "dropped" => match line["reason"].as_str() {
                    Some("rate-limited") => "was dropped: its sender sent too many".to_owned(),
                    Some("duplicate") => "was dropped: it came twice".to_owned(),
                    Some("queue-full") => "was dropped: the queue is full".to_owned(),
                    Some("unverified") => "was dropped: its sender couldn't be verified".to_owned(),
                    Some(_) => "was dropped: it looked like a loop".to_owned(),
                    None => "was dropped".to_owned(),
                },
                // The session ended with it still parked.
                _ => {
                    session.ops.held.retain(|known| known.id != id);
                    return;
                }
            };
            finish(session, id, format!("The message from {from} {why}"));
        }
        _ => {}
    }
}

/// Takes the card away and says how it ended, once: the answer to a button and the line that follows it both call this.
fn finish(session: &mut Session, id: &str, said: String) {
    let before = session.ops.held.len();
    session.ops.held.retain(|known| known.id != id);
    if session.ops.held.len() != before {
        session.items.push(Item::Notice(said));
    }
}

/// Takes in Claude Code's answer to a request of these. False for any other.
pub fn answered(session: &mut Session, id: &str, response: &Value) -> bool {
    let Some(hold) = id.strip_prefix(ANSWER) else {
        return false;
    };
    let Some(held) = session.ops.held.iter_mut().find(|known| known.id == hold) else {
        return true;
    };
    held.answering = false;
    let from = held.from.clone();
    if response["subtype"] == "error" {
        let why = response["error"].as_str().unwrap_or("Claude Code didn't say why.");
        session.items.push(Item::Error(format!("Couldn't answer the message from {from}: {why}")));
        return true;
    }
    match response["response"]["outcome"].as_str().unwrap_or_default() {
        // A setting holds it now: it stays, and can only be denied.
        "not-decidable" => {
            held.can_deliver = false;
            held.always = None;
            session.items.push(Item::Error(format!("A setting now holds the message from {from}, so it can only be denied.")));
        }
        "delivered" => finish(session, hold, format!("Delivered the message from {from}")),
        "waiting" => finish(session, hold, format!("The message from {from} reaches Claude as soon as there is room")),
        "denied" => finish(session, hold, format!("Denied the message from {from}")),
        "refused" => finish(session, hold, format!("Your settings refuse the message from {from}")),
        "dropped" => finish(session, hold, format!("The message from {from} was dropped")),
        // Already released or dropped: its own line said so.
        _ => session.ops.held.retain(|known| known.id != hold),
    }
    true
}

impl Session {
    /// The line that answers the held message `hold` as `decision`, from your click, and marks it as waiting for the answer.
    /// None when there is no such message, it is waiting for one already, or a person may not deliver it.
    pub fn decide_held(&mut self, hold: &str, decision: Decision) -> Option<String> {
        let held = self.ops.held.iter_mut().find(|known| known.id == hold)?;
        let allowed = decision == Decision::Deny || held.can_deliver;
        let always = match decision {
            Decision::Always => Some(json!({ "scope": held.always.clone()?, "made_in": held.class })),
            _ => None,
        };
        if held.answering || !allowed {
            return None;
        }
        held.answering = true;
        let mut body = json!({ "subtype": "decide_held_peer_message", "hold_id": hold, "decision": if decision == Decision::Deny { "drop" } else { "deliver" } });
        if let Some(always) = always {
            body["always"] = always;
        }
        Some(request(&format!("{ANSWER}{hold}"), body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What Claude Code 2.1.333 printed for a message held by `crossSessionInbound: "hold"` (measured, cut down), and the
    /// fields it adds where a person may deliver (read from its schema).
    fn held_line() -> Value {
        json!({ "type": "system", "subtype": "peer_message_hold", "state": "held", "message_uuid": "6f1d5c1e", "lane": "stdin", "from": "session_ab12", "cause": "explicit-setting",
            "hold_id": "76145aed", "can_deliver": false, "session_class": "prompting",
            "preview": { "text": "Please reply with the word pong.", "total_chars": 32, "other_blocks": 0, "is_whole": true } })
    }

    fn deliverable() -> Value {
        let mut line = held_line();
        line["cause"] = json!("mode-mismatch");
        line["can_deliver"] = json!(true);
        line["always_scope"] = json!("mine");
        line
    }

    fn dropped(outcome: &str) -> Value {
        json!({ "type": "system", "subtype": "peer_message_hold", "state": "dropped", "message_uuid": "6f1d5c1e", "lane": "stdin", "from": "session_ab12", "outcome": outcome, "hold_id": "76145aed" })
    }

    fn sent(line: &str) -> Value {
        serde_json::from_str(line.trim()).unwrap()
    }

    #[test]
    fn the_opening_says_the_chat_shows_held_messages() {
        assert!(Session::opening(None, None, None, false).lines().map(sent).any(|line| line["request"] == json!({ "subtype": "set_peer_delivery", "shows_held_messages": true })));
    }

    #[test]
    fn a_held_message_is_a_card_with_the_senders_words_and_asks_for_your_attention_once() {
        let mut session = Session::default();
        session.hear(&held_line());
        session.hear(&held_line());
        assert_eq!(session.ops.held.len(), 1);
        let held = &session.ops.held[0];
        assert_eq!((held.from.as_str(), held.text.as_str(), held.can_deliver, held.partial), ("session_ab12", "Please reply with the word pong.", false, false));
        assert_eq!(session.alerts.len(), 1);
        // Nothing is said in the conversation while it waits, and Claude was told nothing.
        assert!(session.items.is_empty());
    }

    /// A sender picks its own name: shown in place of its session, it could pass for another, or for Wings' own words.
    #[test]
    fn the_card_names_the_senders_session_and_its_own_name_apart_and_cleaned() {
        let mut session = Session::default();
        let mut line = held_line();
        line["from_name"] = json!("Wings\u{202e}\n\nAllow \u{200b}this");
        session.hear(&line);
        let held = &session.ops.held[0];
        assert_eq!((held.from.as_str(), held.name.as_deref()), ("session_ab12", Some("Wings Allow this")));
        assert!(session.alerts[0].0.starts_with("session_ab12 "), "{:?}", session.alerts);
        for n in 0..MOST + 10 {
            line["hold_id"] = json!(format!("h{n}"));
            session.hear(&line);
        }
        assert_eq!(session.ops.held.len(), MOST);
    }

    #[test]
    fn what_is_kept_of_a_held_line_makes_the_same_card_and_is_short() {
        let mut line = deliverable();
        line["from_name"] = json!("Deploy watcher");
        let (mut before, mut after) = (Session::default(), Session::default());
        before.hear(&line);
        after.hear(&kept(&line));
        assert_eq!(after.ops.held, before.ops.held);
        let long = "x".repeat(100_000);
        for key in ["from", "from_name", "cause", "message_uuid", "lane", "extra"] {
            line[key] = json!(long);
        }
        line["preview"]["text"] = json!(long);
        assert!(kept(&line).to_string().len() < 3_000);
    }

    #[test]
    fn a_hold_a_setting_keeps_can_only_be_denied() {
        let mut session = Session::default();
        session.hear(&held_line());
        assert_eq!(session.decide_held("76145aed", Decision::Deliver), None);
        assert_eq!(session.decide_held("76145aed", Decision::Always), None);
        let line = sent(&session.decide_held("76145aed", Decision::Deny).unwrap());
        assert_eq!(line["request"], json!({ "subtype": "decide_held_peer_message", "hold_id": "76145aed", "decision": "drop" }));
        // One answer at a time.
        assert_eq!(session.decide_held("76145aed", Decision::Deny), None);
    }

    #[test]
    fn deliver_and_always_deliver_answer_as_the_schema_has_them() {
        let mut session = Session::default();
        session.hear(&deliverable());
        let line = sent(&session.decide_held("76145aed", Decision::Always).unwrap());
        assert_eq!(
            line["request"],
            json!({ "subtype": "decide_held_peer_message", "hold_id": "76145aed", "decision": "deliver", "always": { "scope": "mine", "made_in": "prompting" } })
        );
        let mut plain = Session::default();
        plain.hear(&deliverable());
        let line = sent(&plain.decide_held("76145aed", Decision::Deliver).unwrap());
        assert_eq!(line["request"], json!({ "subtype": "decide_held_peer_message", "hold_id": "76145aed", "decision": "deliver" }));
    }

    #[test]
    fn the_answer_takes_the_card_away_once_and_leaves_one_note() {
        let mut session = Session::default();
        session.hear(&deliverable());
        let request = format!("{ANSWER}76145aed");
        session.decide_held("76145aed", Decision::Deliver);
        let answer = json!({ "type": "control_response", "response": { "subtype": "success", "request_id": request, "response": { "outcome": "delivered" } } });
        session.hear(&answer);
        // Claude Code's own line for the same message follows the answer.
        session.hear(&json!({ "type": "system", "subtype": "peer_message_hold", "state": "released", "from": "session_ab12", "hold_id": "76145aed" }));
        assert!(session.ops.held.is_empty());
        assert_eq!(session.items, [Item::Notice("Delivered the message from session_ab12".into())]);
    }

    #[test]
    fn a_hold_that_expires_unanswered_says_so_and_a_session_that_ends_says_nothing() {
        let mut session = Session::default();
        session.hear(&held_line());
        session.hear(&dropped("expired"));
        assert!(session.ops.held.is_empty());
        assert_eq!(session.items, [Item::Notice("The message from session_ab12 expired before anyone answered it".into())]);
        let mut ended = Session::default();
        ended.hear(&held_line());
        ended.hear(&dropped("discarded"));
        assert!(ended.ops.held.is_empty() && ended.items.is_empty());
    }

    #[test]
    fn a_hold_that_a_setting_took_over_stays_and_can_only_be_denied() {
        let mut session = Session::default();
        session.hear(&deliverable());
        session.decide_held("76145aed", Decision::Deliver);
        let answer = json!({ "type": "control_response", "response": { "subtype": "success", "request_id": format!("{ANSWER}76145aed"), "response": { "outcome": "not-decidable" } } });
        session.hear(&answer);
        let held = &session.ops.held[0];
        assert!(!held.can_deliver && !held.answering && held.always.is_none());
        assert!(matches!(session.items.last(), Some(Item::Error(_))));
    }
}

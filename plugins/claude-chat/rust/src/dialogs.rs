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

use serde_json::{Value, json};
use wings_plugin::format::truncate;

use crate::session::{Item, Session, model_name};

pub const FABLE_KIND: &str = "fable_overage_consent_prompt";
pub const AUTO_KIND: &str = "auto_mode_server_fallback";

/// The kinds the chat declares in `initialize.supportedDialogKinds`: the refusal's and these.
pub const KINDS: [&str; 3] = [crate::refusal::KIND, FABLE_KIND, AUTO_KIND];

/// How much of Claude Code's texts a card keeps.
const KEPT: usize = 1_000;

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
    format!("{}\n", json!({ "type": "control_response", "response": { "subtype": "success", "request_id": request, "response": response } }))
}

/// The dialog of `kind` in a `control_request` line, with its request id and payload. None for another kind.
fn dialog<'a>(line: &'a Value, kind: &str) -> Option<(&'a str, &'a Value)> {
    let body = &line["request"];
    if body["subtype"] != "request_user_dialog" || body["dialog_kind"] != kind {
        return None;
    }
    Some((line["request_id"].as_str()?, &body["payload"]))
}

fn words(value: &Value) -> Option<String> {
    value.as_str().map(str::trim).filter(|said| !said.is_empty()).map(|said| truncate(said, KEPT))
}

/// Whose usage the model was included in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Left {
    Plan,
    Seat,
}

/// A model that runs on usage credits: continue, switch to the default model, or ask your admin.
#[derive(Debug, Clone, PartialEq)]
pub struct Consent {
    pub request: String,
    /// The model's name as Claude Code shows it ("Fable 5"), or from its id.
    pub name: String,
    pub overages: bool,
    pub left_out_of: Option<Left>,
    /// The day the model's inclusion ended, "2026-12-01", when Claude Code says one.
    pub ended_on: Option<String>,
    /// Your seat doesn't buy usage credits: you can ask your admin.
    pub member: bool,
    /// Why asking your admin isn't possible right now, when it isn't.
    pub greyed: Option<String>,
    pub balance_cents: Option<i64>,
    pub currency: String,
}

impl Consent {
    /// Reads the `control_request` line. None for another kind of dialog, and for one with no request id.
    pub fn parse(line: &Value) -> Option<Consent> {
        let (request, payload) = dialog(line, FABLE_KIND)?;
        let name = words(&payload["modelName"]).or_else(|| words(&payload["model"]).map(|model| model_name(&model))).unwrap_or_else(|| "This model".to_owned());
        Some(Consent {
            request: request.to_owned(),
            name,
            overages: payload["overagesEnabled"].as_bool().unwrap_or(false),
            left_out_of: match payload["leftOutOf"].as_str() {
                Some("plan") => Some(Left::Plan),
                Some("seat") => Some(Left::Seat),
                _ => None,
            },
            ended_on: payload["endedOn"].as_str().filter(|day| day_name(day).is_some()).map(str::to_owned),
            member: payload["member"].as_bool().unwrap_or(false),
            greyed: words(&payload["request"]["greyed"]),
            balance_cents: payload["balanceCents"].as_i64(),
            currency: payload["currency"].as_str().filter(|code| !code.is_empty()).unwrap_or("USD").to_owned(),
        })
    }

    /// The model's first word: "Fable".
    fn family(&self) -> &str {
        self.name.split(' ').next().unwrap_or_default()
    }

    /// Credits cover messages now: they are on and not used up.
    pub fn usable(&self) -> bool {
        self.overages && self.balance_cents.is_none_or(|cents| cents > 0)
    }

    /// Credits are off but there is a balance to turn back on.
    pub fn can_reenable(&self) -> bool {
        !self.overages && self.balance_cents.is_some_and(|cents| cents > 0)
    }

    /// "Fable 5 now runs on usage credits".
    pub fn title(&self) -> String {
        match self.left_out_of {
            Some(_) => format!("{} now runs on usage credits", self.family()),
            None => format!("{} now uses usage credits", self.name),
        }
    }

    /// "You have $12.50 in credits.", when there is a balance to say.
    fn balance(&self) -> Option<String> {
        let cents = self.balance_cents.filter(|cents| *cents > 0)?;
        let amount = format!("{}.{:02}", cents / 100, cents % 100);
        Some(match self.currency.as_str() {
            "USD" => format!("${amount}"),
            code => format!("{amount} {code}"),
        })
    }

    /// What the card says: why the model costs credits, and what the balance is.
    pub fn body(&self) -> String {
        let (name, family) = (&self.name, self.family());
        let have = self.balance().map(|amount| format!(" You have {amount} in credits.")).unwrap_or_default();
        let Some(left) = self.left_out_of else {
            return match (&self.balance(), self.overages) {
                (Some(_), true) => format!("{name} runs on usage credits.{have}"),
                _ => format!("{name} runs on usage credits, purchased separately from your plan."),
            };
        };
        if self.member && !self.usable() {
            return format!("{family} runs on usage credits, purchased separately from your plan.");
        }
        let said = if !name.starts_with("Fable") {
            match left {
                Left::Seat => format!("{family} runs on usage credits, purchased separately from your plan."),
                Left::Plan => format!("{name} {} usage credits.", if self.overages { "runs on your" } else { "requires" }),
            }
        } else if let Some(day) = self.ended_on.as_deref().and_then(day_name) {
            let who = if left == Left::Seat { "standard seats" } else { "Pro" };
            format!("Fable was included in {who} as a promotion until {day}, and now {} usage credits.", if self.overages { "runs on your" } else { "requires" })
        } else {
            format!("{name} {} usage credits.", if self.overages { "runs on" } else { "requires" })
        };
        match (self.member, self.overages) {
            (true, _) => said,
            (false, true) => format!("{said}{have}"),
            (false, false) if self.can_reenable() => format!("{said} Turn them on to continue.{have}"),
            _ => said,
        }
    }

    /// The quieter line under the body: that there are no credits yet, or that they are off.
    pub fn hint(&self) -> Option<String> {
        if self.can_reenable() {
            return self.left_out_of.is_none().then(|| format!("Usage credits are turned off. Re-enable to use {}.", self.name));
        }
        if self.usable() {
            return None;
        }
        Some(match self.member {
            true => "Your seat doesn't buy usage credits, so only your admin can turn them on.".to_owned(),
            false => "You don't have usage credits yet. Set up usage credits on claude.ai, then send your message again.".to_owned(),
        })
    }

    /// The button that goes on with the model, when it can: Continue with usage credits, or Turn on and continue.
    pub fn go_on(&self) -> Option<&'static str> {
        if self.usable() {
            Some("Continue with usage credits")
        } else if self.can_reenable() && !self.member {
            Some("Turn on usage credits and continue")
        } else {
            None
        }
    }

    /// The button that asks your admin, on a seat that doesn't buy credits: its text and whether it can be pressed.
    pub fn ask_admin(&self) -> Option<(String, bool)> {
        if !self.member || self.usable() {
            return None;
        }
        Some(match &self.greyed {
            Some(why) => (why.clone(), false),
            None => (if self.overages { "Request more from your admin" } else { "Request usage credits from your admin" }.to_owned(), true),
        })
    }
}

/// "December 1", for a day written "2026-12-01". None for anything else.
fn day_name(day: &str) -> Option<String> {
    let mut parts = day.split('-');
    let (year, month, date) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() || !(year == "2026" || year == "2027") || month.len() != 2 || date.len() != 2 {
        return None;
    }
    const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    let month = MONTHS.get(month.parse::<usize>().ok()?.checked_sub(1)?)?;
    let date: u32 = date.parse().ok().filter(|date| (1..=31).contains(date))?;
    Some(format!("{month} {date}"))
}

/// Auto mode's classifier fell back to billed requests: Claude Code's own title and paragraphs, and a help link.
#[derive(Debug, Clone, PartialEq)]
pub struct AutoFallback {
    pub request: String,
    pub title: String,
    pub paragraphs: Vec<String>,
    pub help_url: Option<String>,
}

impl AutoFallback {
    /// Reads the `control_request` line. None for another kind of dialog, one with no request id and one with no title.
    pub fn parse(line: &Value) -> Option<AutoFallback> {
        let (request, payload) = dialog(line, AUTO_KIND)?;
        Some(AutoFallback {
            request: request.to_owned(),
            title: words(&payload["title"])?,
            paragraphs: payload["paragraphs"].as_array().into_iter().flatten().filter_map(words).collect(),
            help_url: payload["helpUrl"].as_str().filter(|url| url.starts_with("https://")).map(str::to_owned),
        })
    }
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
            self.items.push(Item::Note(asked.title(), said));
            return Some(answer_line(request, choice));
        }
        let at = self.ops.fallbacks.iter().position(|asked| asked.request == request)?;
        let asked = self.ops.fallbacks.remove(at);
        let said = match choice {
            Choice::Continue => "You chose to continue.",
            _ => "You stopped the turn.",
        };
        self.items.push(Item::Note(asked.title, said.to_owned()));
        Some(answer_line(request, choice))
    }

    /// Takes a question away when Claude Code no longer needs the answer: the turn was stopped, or another client answered.
    pub fn withdraw_dialog(&mut self, request: &str) {
        self.ops.consents.retain(|asked| asked.request != request);
        self.ops.fallbacks.retain(|asked| asked.request != request);
    }

    /// Keeps the dialog `line` asks, when it is one of these kinds, with an alert the first time something asks you. False
    /// for any other kind.
    pub fn ask_dialog(&mut self, line: &Value) -> bool {
        let (title, said) = if let Some(asked) = Consent::parse(line) {
            let said = (asked.title(), asked.body());
            self.ops.consents.push(asked);
            said
        } else if let Some(asked) = AutoFallback::parse(line) {
            let said = (asked.title.clone(), asked.paragraphs.first().cloned().unwrap_or_default());
            self.ops.fallbacks.push(asked);
            said
        } else {
            return false;
        };
        if !std::mem::replace(&mut self.asked_you, true) {
            self.alerts.push((title, wings_plugin::format::truncate(&said, 200)));
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn a_fable_dialog_says_what_the_terminal_does() {
        let asked = Consent::parse(&fable()).expect("a consent");
        assert_eq!(asked.title(), "Fable now runs on usage credits");
        assert_eq!(asked.body(), "Fable was included in Pro as a promotion until December 1, and now runs on your usage credits. You have $12.50 in credits.");
        assert_eq!((asked.go_on(), asked.ask_admin(), asked.hint()), (Some("Continue with usage credits"), None, None));
        assert_eq!(Consent::parse(&request(AUTO_KIND, json!({}))), None);
    }

    #[test]
    fn what_is_said_follows_the_seat_and_the_credits() {
        let with = |payload: Value| Consent::parse(&request(FABLE_KIND, payload)).unwrap();
        // A seat with no credits: only the admin can turn them on, and a greyed request says why it can't be sent.
        let member = with(json!({ "overagesEnabled": false, "modelName": "Fable 5", "leftOutOf": "seat", "endedOn": false, "member": true, "request": {} }));
        assert_eq!(member.body(), "Fable runs on usage credits, purchased separately from your plan.");
        assert_eq!((member.go_on(), member.ask_admin()), (None, Some(("Request usage credits from your admin".to_owned(), true))));
        let greyed = with(json!({ "overagesEnabled": true, "balanceCents": 0, "modelName": "Fable 5", "leftOutOf": "seat", "member": true, "request": { "greyed": "Asked 2 days ago" } }));
        assert_eq!(greyed.ask_admin(), Some(("Asked 2 days ago".to_owned(), false)));
        // Credits turned off with a balance: turning them on is the way to go on.
        let off = with(json!({ "overagesEnabled": false, "modelName": "Sonnet 5.5", "balanceCents": 500, "currency": "EUR" }));
        assert_eq!(off.body(), "Sonnet 5.5 runs on usage credits, purchased separately from your plan.");
        assert_eq!((off.go_on(), off.hint().as_deref()), (Some("Turn on usage credits and continue"), Some("Usage credits are turned off. Re-enable to use Sonnet 5.5.")));
        assert_eq!(off.balance().as_deref(), Some("5.00 EUR"));
        // Neither credits nor a seat that can ask: you can only switch or not now.
        let none = with(json!({ "overagesEnabled": false, "model": "claude-opus-5-5" }));
        assert_eq!((none.title().as_str(), none.go_on(), none.ask_admin()), ("Opus 5.5 now uses usage credits", None, None));
        assert!(none.hint().unwrap().contains("claude.ai"));
    }

    #[test]
    fn each_fable_button_answers_in_the_shape_claude_code_reads() {
        for (choice, result) in [(Choice::Consent, "consent"), (Choice::SwitchDefault, "switch_default"), (Choice::RequestAdmin, "request_admin")] {
            let mut session = Session::default();
            session.hear(&fable());
            assert_eq!(session.ops.consents.len(), 1);
            assert_eq!(session.alerts.len(), 1);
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
        session.hear(&request(AUTO_KIND, payload.clone()));
        let [asked] = session.ops.fallbacks.as_slice() else { panic!("one card") };
        assert_eq!((asked.title.as_str(), asked.paragraphs.len(), asked.help_url.as_deref()), ("We're changing auto mode", 2, Some("https://example.com/help")));
        assert_eq!(session.alerts.len(), 1);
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

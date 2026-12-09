//! A refusal Claude Code can try again on another model: its `request_user_dialog` control request of the kind
//! `refusal_fallback_prompt`. The payload (Claude Code 2.1.334): `originalModel`, `fallbackModel`, `apiRefusalCategory`,
//! `guidanceText`, `servedNotice { text, learnMoreUrl }` and `retractedMessageUuids`.

use serde_json::Value;
use wings_plugin::format::truncate;

use crate::model_name;

/// The kind of dialog this page can show, as `initialize` lists it.
pub const KIND: &str = "refusal_fallback_prompt";

/// How much of Claude Code's texts the card keeps.
const KEPT: usize = 1_000;

#[derive(Debug, Clone, PartialEq)]
pub struct Refusal {
    /// The request id Claude Code knows it by, which the answer carries.
    pub request: String,
    pub original: String,
    pub fallback: String,
    pub category: Option<String>,
    pub guidance: String,
    pub notice: Option<String>,
}

/// How you answer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Choice {
    Retry,
    Edit,
    Cancel,
}

impl Refusal {
    /// Reads the `control_request` line. None for another kind of dialog, and for one with no request id.
    pub fn parse(line: &Value) -> Option<Refusal> {
        let body = &line["request"];
        if body["subtype"] != "request_user_dialog" || body["dialog_kind"] != KIND {
            return None;
        }
        let payload = &body["payload"];
        let text = |key: &str| payload[key].as_str().map(str::trim).filter(|said| !said.is_empty()).map(|said| truncate(said, KEPT));
        Some(Refusal {
            request: line["request_id"].as_str()?.to_owned(),
            original: payload["originalModel"].as_str().unwrap_or_default().to_owned(),
            fallback: payload["fallbackModel"].as_str().unwrap_or_default().to_owned(),
            category: payload["apiRefusalCategory"].as_str().filter(|said| !said.is_empty()).map(str::to_owned),
            guidance: text("guidanceText").unwrap_or_default(),
            notice: payload["servedNotice"]["text"].as_str().map(str::trim).filter(|said| !said.is_empty()).map(|said| truncate(said, KEPT)),
        })
    }

    /// "Opus 5.5 declined this request."
    pub fn title(&self) -> String {
        match self.original.as_str() {
            "" => "The model declined this request".to_owned(),
            model => format!("{} declined this request", model_name(model)),
        }
    }

    /// The model the retry runs on, as its button says.
    pub fn fallback_name(&self) -> String {
        match self.fallback.as_str() {
            "" => "another model".to_owned(),
            model => model_name(model),
        }
    }
}

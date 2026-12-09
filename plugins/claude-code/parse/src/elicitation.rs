//! What an MCP server asks you in the middle of a turn (Claude Code's `elicitation` control request): a message with a form
//! to fill, or a link to open. Claude Code waits for the answer, so the chat shows a card for it and answers once, from
//! your click: Submit (or Open and continue for a link), Decline or Cancel.
//!
//! The form is the server's `requested_schema`: an object of string, number, integer, boolean and choice fields. A field of
//! another shape makes it a card that can only be declined or cancelled.

use std::collections::HashMap;

use serde_json::{Map, Value, json};
use wings_plugin::format::truncate;

/// How much of the server's message the card keeps.
const MESSAGE_KEPT: usize = 2_000;

#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    Text,
    Number { whole: bool },
    Bool,
    /// The values the server accepts, each with the label it is shown by.
    Choice(Vec<(String, String)>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub key: String,
    pub title: String,
    pub description: String,
    pub required: bool,
    pub input: Input,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Form(Vec<Field>),
    /// A link the server wants you to open, which is https.
    Url(String),
    /// Something this page can't show, and why: it can only be declined or cancelled.
    Other(String),
}

/// How you answer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    Accept,
    Decline,
    Cancel,
}

impl Action {
    pub fn word(self) -> &'static str {
        match self {
            Action::Accept => "accept",
            Action::Decline => "decline",
            Action::Cancel => "cancel",
        }
    }
}

#[derive(Debug)]
pub struct Elicitation {
    /// The request id Claude Code knows it by, which the answer carries.
    pub request: String,
    pub server: String,
    pub message: String,
    pub kind: Kind,
    /// What you typed or picked, by field: the text as typed, `true` or `false` for a box, the value of a choice.
    pub values: HashMap<String, String>,
}

impl Elicitation {
    /// Reads the `control_request` line. None when it has no request id to answer under.
    pub fn parse(line: &Value) -> Option<Elicitation> {
        let request = line["request_id"].as_str()?.to_owned();
        let body = &line["request"];
        let kind = match body["mode"].as_str().unwrap_or("form") {
            "form" => match fields(&body["requested_schema"], &body["property_order"]) {
                Ok(fields) => Kind::Form(fields),
                Err(why) => Kind::Other(why),
            },
            "url" => match body["url"].as_str().filter(|url| url.starts_with("https://")) {
                Some(url) => Kind::Url(url.to_owned()),
                None => Kind::Other(format!("It points at {}, which isn't an https link, so it isn't opened here.", body["url"].as_str().unwrap_or("nothing"))),
            },
            other => Kind::Other(format!("It asks in a way Wings doesn't know ({other}).")),
        };
        let values = match &kind {
            Kind::Form(fields) => defaults(fields, &body["requested_schema"]["properties"]),
            _ => HashMap::new(),
        };
        Some(Elicitation {
            request,
            server: body["mcp_server_name"].as_str().unwrap_or("An MCP server").to_owned(),
            message: truncate(body["message"].as_str().unwrap_or_default(), MESSAGE_KEPT),
            kind,
            values,
        })
    }

    /// What you have in the field `key`.
    pub fn value(&self, key: &str) -> &str {
        self.values.get(key).map_or("", String::as_str)
    }

    /// What Submit sends: the filled fields as an object, or why they aren't ready.
    pub fn content(&self) -> Result<Value, String> {
        let Kind::Form(fields) = &self.kind else {
            return Err("There is no form to submit.".to_owned());
        };
        let mut content = Map::new();
        for field in fields {
            let said = self.value(&field.key).trim();
            let value = match &field.input {
                Input::Bool => Some(json!(said == "true")),
                _ if said.is_empty() => None,
                Input::Text => Some(json!(said)),
                Input::Number { whole } => Some(number(said, *whole).ok_or_else(|| format!("{} must be {}.", field.title, if *whole { "a whole number" } else { "a number" }))?),
                Input::Choice(options) => {
                    options.iter().find(|(value, _)| value == said).ok_or_else(|| format!("Pick one of the choices for {}.", field.title))?;
                    Some(json!(said))
                }
            };
            match value {
                Some(value) => {
                    content.insert(field.key.clone(), value);
                }
                None if field.required => return Err(format!("{} is required.", field.title)),
                None => {}
            }
        }
        Ok(Value::Object(content))
    }

    /// The answer's content for `action`: the form's for Submit, none for the rest and for a link.
    pub fn answer_content(&self, action: Action) -> Result<Option<Value>, String> {
        match (action, &self.kind) {
            (Action::Accept, Kind::Form(_)) => self.content().map(Some),
            (Action::Accept, Kind::Url(_)) => Ok(None),
            (Action::Accept, Kind::Other(_)) => Err("It can only be declined or cancelled here.".to_owned()),
            _ => Ok(None),
        }
    }

    /// The link to open, for a link.
    pub fn url(&self) -> Option<&str> {
        match &self.kind {
            Kind::Url(url) => Some(url),
            _ => None,
        }
    }
}

/// The fields of a form's schema, in the order the server gave, else by name. Why it can't be shown when one is of a shape
/// this page has no control for.
fn fields(schema: &Value, order: &Value) -> Result<Vec<Field>, String> {
    let properties = schema["properties"].as_object().ok_or("It has no fields to fill.")?;
    let mut keys: Vec<&str> = order.as_array().into_iter().flatten().filter_map(Value::as_str).filter(|key| properties.contains_key(*key)).collect();
    keys.extend(properties.keys().map(String::as_str).filter(|key| !keys.contains(key)).collect::<Vec<_>>());
    let required: Vec<&str> = schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    keys.into_iter()
        .map(|key| -> Result<Field, String> {
            let property = &properties[key];
            let title = property["title"].as_str().filter(|title| !title.is_empty()).unwrap_or(key).to_owned();
            let input = input_of(property).ok_or_else(|| format!("It asks for “{title}” in a form Wings can't show."))?;
            Ok(Field { key: key.to_owned(), description: property["description"].as_str().unwrap_or_default().to_owned(), required: required.contains(&key), title, input })
        })
        .collect()
}

/// The control a property takes, none for a shape this page has no control for.
fn input_of(property: &Value) -> Option<Input> {
    // A choice is a list of values, or of `const` and `title`; `enumNames` is the older way to label the values.
    let choices: Option<Vec<(String, String)>> = if let Some(values) = property["enum"].as_array() {
        let names = property["enumNames"].as_array();
        values
            .iter()
            .enumerate()
            .map(|(at, value)| {
                let value = value.as_str()?;
                Some((value.to_owned(), names.and_then(|names| names.get(at)?.as_str()).unwrap_or(value).to_owned()))
            })
            .collect()
    } else if let Some(options) = property["oneOf"].as_array() {
        options.iter().map(|option| Some((option["const"].as_str()?.to_owned(), option["title"].as_str().or(option["const"].as_str())?.to_owned()))).collect()
    } else {
        None
    };
    if property["enum"].is_array() || property["oneOf"].is_array() {
        return choices.map(Input::Choice);
    }
    match property["type"].as_str()? {
        "string" => Some(Input::Text),
        "number" => Some(Input::Number { whole: false }),
        "integer" => Some(Input::Number { whole: true }),
        "boolean" => Some(Input::Bool),
        _ => None,
    }
}

/// What the form starts with: the schema's defaults.
fn defaults(fields: &[Field], properties: &Value) -> HashMap<String, String> {
    fields
        .iter()
        .filter_map(|field| {
            let default = &properties[field.key.as_str()]["default"];
            let said = match default {
                Value::String(said) => said.clone(),
                Value::Number(number) => number.to_string(),
                Value::Bool(on) => on.to_string(),
                _ => return None,
            };
            Some((field.key.clone(), said))
        })
        .collect()
}

/// A number as typed: whole, or with a fraction unless `whole`.
fn number(said: &str, whole: bool) -> Option<Value> {
    if let Ok(n) = said.parse::<i64>() {
        return Some(json!(n));
    }
    let n: f64 = said.parse().ok().filter(|n: &f64| n.is_finite() && !whole)?;
    Some(json!(n))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What claude 2.1.327 printed for a form (read from its output).
    fn form() -> Value {
        json!({ "type": "control_request", "request_id": "31ad4bf7", "request": { "subtype": "elicitation", "mcp_server_name": "elicit", "message": "Pick a flavour and count", "mode": "form",
            "requested_schema": { "type": "object", "properties": {
                "flavour": { "type": "string", "title": "Flavour", "enum": ["vanilla", "mint"] },
                "count": { "type": "number", "title": "Count" },
                "note": { "type": "string", "title": "Note", "description": "Anything else" },
                "hot": { "type": "boolean", "title": "Hot" } }, "required": ["flavour"] },
            "property_order": ["flavour", "count", "note", "hot"] } })
    }

    #[test]
    fn a_form_has_its_fields_in_the_servers_order_with_their_controls() {
        let asked = Elicitation::parse(&form()).expect("a question");
        assert_eq!((asked.request.as_str(), asked.server.as_str(), asked.message.as_str()), ("31ad4bf7", "elicit", "Pick a flavour and count"));
        let Kind::Form(fields) = &asked.kind else { panic!("a form") };
        let shown: Vec<(&str, &Input, bool)> = fields.iter().map(|field| (field.key.as_str(), &field.input, field.required)).collect();
        assert_eq!(
            shown,
            [
                ("flavour", &Input::Choice(vec![("vanilla".into(), "vanilla".into()), ("mint".into(), "mint".into())]), true),
                ("count", &Input::Number { whole: false }, false),
                ("note", &Input::Text, false),
                ("hot", &Input::Bool, false),
            ]
        );
        assert_eq!(fields[2].description, "Anything else");
    }

    #[test]
    fn choices_labels_and_defaults_come_from_the_schema() {
        let mut line = form();
        line["request"]["requested_schema"]["properties"] = json!({
            "size": { "type": "string", "oneOf": [{ "const": "s", "title": "Small" }, { "const": "l", "title": "Large" }], "default": "l" },
            "colour": { "type": "string", "enum": ["r", "g"], "enumNames": ["Red", "Green"] },
            "age": { "type": "integer", "default": 7 },
            "agree": { "type": "boolean", "default": true } });
        line["request"].as_object_mut().unwrap().remove("property_order");
        line["request"]["requested_schema"]["required"] = json!([]);
        let asked = Elicitation::parse(&line).unwrap();
        let Kind::Form(fields) = &asked.kind else { panic!("a form") };
        // Without an order they are by name.
        assert_eq!(fields.iter().map(|field| field.key.as_str()).collect::<Vec<_>>(), ["age", "agree", "colour", "size"]);
        assert_eq!(fields[2].input, Input::Choice(vec![("r".into(), "Red".into()), ("g".into(), "Green".into())]));
        assert_eq!(fields[3].input, Input::Choice(vec![("s".into(), "Small".into()), ("l".into(), "Large".into())]));
        assert_eq!(asked.content().unwrap(), json!({ "age": 7, "agree": true, "size": "l" }));
        let mut asked = asked;
        asked.values.insert("age".into(), "7.5".into());
        assert_eq!(asked.content(), Err("age must be a whole number.".to_owned()));
    }
}

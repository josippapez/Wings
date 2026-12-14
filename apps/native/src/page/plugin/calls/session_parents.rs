//! `setSessionParents`: a plugin says which past sessions belong under another, as a project's threads under the project
//! chat that started them, so Past sessions lists them there instead of as sessions of their own.

use serde_json::Value;

use super::{Access, Shared};
use crate::page::plugin::ui::{slice, units};

/// The most sessions one call names.
const MAX: usize = 500;

/// A past session that belongs under another, and the name to list it by when the plugin gives one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionParent {
    pub session: String,
    pub parent: String,
    pub title: Option<String>,
}

/// Up to 500 entries with a session and a parent that isn't itself, each id at most 200 long and the title cut to 120.
fn clean(raw: Option<&Value>) -> Result<Vec<SessionParent>, String> {
    let list = raw.and_then(Value::as_array).ok_or("setSessionParents sessions must be a list")?;
    let id = |entry: &Value, key: &str| entry.get(key).and_then(Value::as_str).filter(|id| !id.is_empty() && units(id) <= 200).map(str::to_owned);
    Ok(list
        .iter()
        .take(MAX)
        .filter_map(|entry| {
            let (session, parent) = (id(entry, "session")?, id(entry, "parent")?);
            let title = entry.get("title").and_then(Value::as_str).map(str::trim).filter(|title| !title.is_empty()).map(|title| slice(title, 120));
            (session != parent).then_some(SessionParent { session, parent, title })
        })
        .collect())
}

impl Shared {
    /// `setSessionParents`: replaces what the plugin said before. It names your sessions, so it needs what `pastSessions` does.
    pub(super) fn set_session_parents(&self, access: &Access, params: &Value) -> Result<String, String> {
        let id = &access.plugin.manifest.id;
        if !access.plugin.manifest.permissions.transcript.iter().any(|kind| kind == "user") {
            return Err(format!("{id} may not group your Claude sessions: it needs \"user\" in permissions.transcript"));
        }
        access.env.set_session_parents(id, clean(params.get("sessions"))?);
        Ok("null".into())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::page::plugin::testing::{Rig, Seen};

    #[test]
    fn a_plugin_with_the_users_prompts_names_the_sessions_under_another_and_the_rest_is_refused() {
        let rig = Rig::new(json!({ "permissions": { "transcript": ["user"] } }), vec![]);
        let sessions = json!([
            { "session": "t1", "parent": "c1", "title": "  Add a cart badge " },
            { "session": "t2", "parent": "c1" },
            { "session": "c1", "parent": "c1", "title": "its own parent" },
            { "session": "", "parent": "c1" },
            { "parent": "c1" },
            "not an entry",
        ]);
        assert_eq!(rig.allows("setSessionParents", json!({ "sessions": sessions })), json!(null));
        assert_eq!(
            rig.env.seen().pop(),
            Some(Seen::SessionParents(
                "probe".into(),
                vec![
                    SessionParent { session: "t1".into(), parent: "c1".into(), title: Some("Add a cart badge".into()) },
                    SessionParent { session: "t2".into(), parent: "c1".into(), title: None },
                ]
            ))
        );
        assert_eq!(rig.refuses("setSessionParents", json!({ "sessions": "t1" })), "setSessionParents sessions must be a list");
        let without = Rig::new(json!({}), vec![]);
        assert_eq!(
            without.refuses("setSessionParents", json!({ "sessions": [] })),
            "probe may not group your Claude sessions: it needs \"user\" in permissions.transcript"
        );
    }
}

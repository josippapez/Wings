//! `editProject`: Wings' own chat opens the Edit project dialog of one of the homes (Projects view), from the Context pane.
//! The dialog is Wings' own window, so the chat can't change the home's repos behind the person's back: it asks, and they confirm.

use serde_json::Value;

use super::Shared;
use crate::page::plugin::env::Access;

impl Shared {
    pub(super) fn edit_project_call(&self, access: &Access, params: &Value) -> Result<String, String> {
        if !self.is_chat(access) {
            return Err(format!("{} may not edit projects", self.config.id));
        }
        let Some(home) = params.get("home").and_then(Value::as_str).filter(|home| !home.is_empty()) else {
            return Err("editProject takes the home's id".into());
        };
        access.env.edit_project(home);
        Ok("null".into())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::page::plugin::testing::{Caller, Rig, Seen, plugin};

    fn chat(id: &str, builtin: bool, session_chat: bool) -> Rig {
        Rig::with(plugin(json!({ "id": id, "permissions": { "processes": ["cat []"], "sessionChat": session_chat } })), builtin, vec![])
    }

    #[test]
    fn only_wings_own_chat_may_open_the_edit_dialog() {
        let params = json!({ "home": "/home/u/Wings Projects/Shop" });
        for rig in [chat("chat", false, true), chat("chat", true, false), chat("probe", true, false)] {
            let refused = Caller::start(&rig.host).call("editProject", params.clone()).unwrap_err();
            assert!(refused.contains("may not edit projects"), "{refused}");
            assert!(!rig.env.seen().iter().any(|seen| matches!(seen, Seen::EditProject(_))));
        }
        let rig = chat("session-chat", true, true);
        let page = Caller::start(&rig.host);
        assert_eq!(page.call("editProject", params), Ok(serde_json::Value::Null));
        assert_eq!(rig.env.seen().pop(), Some(Seen::EditProject("/home/u/Wings Projects/Shop".into())));
        assert!(page.call("editProject", json!({})).is_err());
    }
}

//! The tabs of the project that holds the chat, as Wings lists them to a page whose plugin declares
//! `permissions.projectTabs` (`host::on_project_tabs`): chats, terminals and other plugins' pages, with what each is doing.
//! The title's menu lists them (`title_menu`); a Wings that doesn't list them leaves the list empty.

use crate::chat;
use serde_json::Value;

/// What a tab holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Chat,
    Terminal,
    Page,
}

/// One tab of the project, in the strip's order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectTab {
    /// The tab's id, which `host::show_project_tab` takes.
    pub tab: String,
    pub kind: Kind,
    /// For a page: the plugin and view it shows.
    pub plugin: Option<String>,
    pub view: Option<String>,
    /// What its tab shows.
    pub title: String,
    /// For a page: its view's icon, a name from the manifest's list (`message`, `globe`...).
    pub icon: Option<String>,
    /// Its agent's `working`, `blocked`, `done` or `idle`, when it has one.
    pub state: Option<String>,
    /// The programs its terminal runs, like `node`.
    pub running: Vec<String>,
    /// This chat's own tab.
    pub current: bool,
    /// A terminal lent to this chat, which shows it beside the conversation (`dock.rs`).
    pub docked: bool,
}

impl ProjectTab {
    pub fn of(value: &Value) -> Option<Self> {
        let text = |key: &str| value[key].as_str().filter(|said| !said.is_empty()).map(str::to_owned);
        let kind = match value["kind"].as_str()? {
            "chat" => Kind::Chat,
            "terminal" => Kind::Terminal,
            _ => Kind::Page,
        };
        Some(Self {
            tab: match &value["tab"] {
                Value::String(tab) => tab.clone(),
                Value::Number(tab) => tab.to_string(),
                _ => return None,
            },
            kind,
            plugin: text("plugin"),
            view: text("view"),
            title: text("title").unwrap_or_default(),
            icon: text("icon"),
            state: text("state"),
            running: value["running"].as_array().map(|running| running.iter().filter_map(Value::as_str).map(str::to_owned).collect()).unwrap_or_default(),
            current: value["current"].as_bool().unwrap_or(false),
            docked: value["docked"].as_bool().unwrap_or(false),
        })
    }

    /// Its agent waits on you.
    pub fn blocked(&self) -> bool {
        self.state.as_deref() == Some("blocked")
    }

    /// Its agent is at work.
    pub fn working(&self) -> bool {
        self.state.as_deref() == Some("working")
    }
}

/// Wings listed the project's tabs: kept only when they changed, so an unchanged list changes nothing.
pub fn heard(listed: &[Value]) {
    let tabs: Vec<ProjectTab> = listed.iter().filter_map(ProjectTab::of).collect();
    chat::with(|c| {
        if c.project_tabs != tabs {
            c.project_tabs = tabs;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_unchanged_list_changes_nothing_and_a_changed_one_is_kept() {
        let list = json!([
            { "tab": "1", "kind": "chat", "title": "Round the discount", "state": "working", "running": [], "current": true },
            { "tab": "2", "kind": "chat", "title": "Fix the cart", "state": "blocked", "running": [], "current": false },
            { "tab": "3", "kind": "terminal", "title": "pnpm dev", "state": null, "running": ["node"], "current": false },
            { "tab": "4", "kind": "page", "plugin": "browser", "view": "web", "title": "Browser", "icon": "globe", "state": null, "running": [], "current": false },
        ]);
        heard(list.as_array().unwrap());
        let before = chat::with(|c| c.project_tabs.clone());
        assert_eq!(before.len(), 4);
        assert_eq!(before[2].running, ["node"]);
        heard(list.as_array().unwrap());
        assert_eq!(chat::with(|c| c.project_tabs.clone()), before);
        heard(&list.as_array().unwrap()[..1]);
        assert_eq!(chat::with(|c| c.project_tabs.len()), 1);
    }
}

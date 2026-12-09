//! The permissions that are a plain yes or no, what a plugin may call or hear from other plugins, and notifications.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use crate::manifest::{Permissions, Plugin};

/// Whether the plugin may see which local ports the programs in each pane listen on.
pub fn may_read_ports(plugin: &Plugin) -> bool {
    plugin.manifest.permissions.ports
}

/// Whether the plugin may read the recent output of the terminal panes.
pub fn may_read_pane_output(plugin: &Plugin) -> bool {
    plugin.manifest.permissions.pane_output
}

/// Whether the plugin may read pictures from, open and reveal files anywhere on this computer.
pub fn may_use_local_files(plugin: &Plugin) -> bool {
    plugin.manifest.permissions.local_files
}

/// Whether the plugin may write a file called `name` (a file name, not a path) with `writeTextFile`.
pub fn may_write_file(plugin: &Plugin, name: &str) -> bool {
    plugin.manifest.permissions.write_files.iter().any(|allowed| allowed == name)
}

/// Whether the plugin's pages may show web pages, keep their site data and add browser extensions.
pub fn may_show_web_views(plugin: &Plugin) -> bool {
    plugin.manifest.permissions.web_view
}

/// Whether the plugin's pages may run scripts in the web pages they show.
pub fn may_run_web_scripts(plugin: &Plugin) -> bool {
    plugin.manifest.permissions.web_view && plugin.manifest.permissions.web_scripts
}

/// Whether the plugin's web pages may use the extensions added in Wings' Browser: it needs pages to use them in.
pub fn may_use_browser_extensions(plugin: &Plugin) -> bool {
    plugin.manifest.permissions.web_view && plugin.manifest.permissions.browser_extensions
}

/// Whether the plugin may import another browser's cookies into its web views' store, on the user's click.
pub fn may_import_browser_cookies(plugin: &Plugin) -> bool {
    plugin.manifest.permissions.browser_cookies
}

/// Whether the plugin may read what an OpenCode session is doing.
/// Whether the plugin's `callTools` names this tool, or every tool of its plugin.
pub fn may_call_tool(plugin: &Plugin, target: &str, tool: &str) -> bool {
    plugin.manifest.permissions.call_tools.iter().any(|e| match e.split_once(' ') {
        Some((p, t)) => p == target && t == tool,
        None => e == target,
    })
}

/// Whether the plugin's `openViews` names this view of this other plugin (`<plugin> <view>`, no wildcard).
pub fn may_open_view(plugin: &Plugin, target: &str, view: &str) -> bool {
    plugin.manifest.permissions.open_views.iter().any(|e| e.split_once(' ').is_some_and(|(p, v)| p == target && v == view))
}

/// Whether the plugin's `events` names this event of this plugin.
pub fn may_hear_event(plugin: &Plugin, from: &str, name: &str) -> bool {
    plugin.manifest.permissions.events.iter().any(|e| e.split_once(' ').is_some_and(|(p, n)| p == from && n == name))
}

pub fn may_create_worktrees(plugin: &Plugin) -> bool {
    plugin.manifest.permissions.worktrees
}

pub fn may_use_claude_accounts(plugin: &Plugin) -> bool {
    plugin.manifest.permissions.claude_accounts
}

/// Whether the plugin may act as the Session chat: list the session providers, call them and hear their frames.
pub fn may_use_session_chat(plugin: &Plugin) -> bool {
    plugin.manifest.permissions.session_chat
}

/// Whether the plugin is Wings' own chat: a built-in plugin that may act as the Session chat. A plugin from outside
/// may not, so it can't call a built-in provider or take the chat's place.
pub fn is_session_chat(plugin: &Plugin, builtin: bool) -> bool {
    builtin && may_use_session_chat(plugin)
}

/// The ids of the session providers the plugin's manifest declares.
pub fn session_provider_ids(plugin: &Plugin) -> impl Iterator<Item = &str> {
    plugin.manifest.contributes.session_providers.iter().map(|provider| provider.id.as_str())
}

pub fn may_send_to_agents(plugin: &Plugin) -> bool {
    plugin.manifest.permissions.send_to_agents
}

pub fn may_read_agent_activity(plugin: &Plugin) -> bool {
    plugin.manifest.permissions.agent_activity
}

/// Whether the plugin's tab pages may hear their project's tabs, switch to one, and open Wings' palette.
pub fn may_see_project_tabs(plugin: &Plugin) -> bool {
    plugin.manifest.permissions.project_tabs
}

/// Whether the plugin may scan the disks for the names and sizes of their files and folders, and list them.
pub fn may_scan_disks(plugin: &Plugin) -> bool {
    plugin.manifest.permissions.disk_usage
}

/// Whether the plugin may read what Claude Code told `wings statusline`.
pub fn may_read_statusline(plugin: &Plugin) -> bool {
    plugin.manifest.permissions.statusline
}

/// Whether the plugin may open terminals and move focus between panes.
pub fn may_use_panes(plugin: &Plugin) -> bool {
    plugin.manifest.permissions.panes.is_some()
}

/// Notifications a plugin may show in any minute: enough for a burst of its own updates, too few to flood
/// Notification Center.
pub const NOTIFY_LIMIT: usize = 20;
const NOTIFY_WINDOW: Duration = Duration::from_secs(60);
const NOTIFY_TITLE_MAX: usize = 64;
const NOTIFY_BODY_MAX: usize = 256;

/// When each plugin showed its recent notifications, for the rate limit.
#[derive(Default)]
pub struct NotifyLog(HashMap<String, Vec<Instant>>);

impl NotifyLog {
    /// Counts a notification at `now` if the plugin is under the limit, else says how long until it can.
    pub fn allow(&mut self, plugin_id: &str, now: Instant) -> Result<(), Duration> {
        let sent = self.0.entry(plugin_id.to_string()).or_default();
        sent.retain(|t| now.duration_since(*t) < NOTIFY_WINDOW);
        if sent.len() >= NOTIFY_LIMIT {
            return Err(NOTIFY_WINDOW - now.duration_since(sent[0]));
        }
        sent.push(now);
        Ok(())
    }
}

/// Whether everything `child` asks for is already granted by `parent`'s permissions: each list entry, map entry and
/// switch it sets is one the parent has too. Compared field by field over the manifest's own JSON, so a permission added
/// later is covered by the rule without this changing.
pub fn covered_by(child: &Permissions, parent: &Permissions) -> bool {
    use serde_json::Value;
    fn covered(child: &Value, parent: &Value) -> bool {
        match (child, parent) {
            (Value::Null | Value::Bool(false), _) => true,
            (Value::Array(items), Value::Array(held)) => items.iter().all(|item| held.contains(item)),
            (Value::Object(entries), Value::Object(held)) => entries.iter().all(|(key, value)| held.get(key) == Some(value)),
            (child, parent) => child == parent,
        }
    }
    let (Ok(Value::Object(child)), Ok(Value::Object(parent))) = (serde_json::to_value(child), serde_json::to_value(parent)) else {
        return false;
    };
    child.iter().all(|(key, value)| covered(value, parent.get(key).unwrap_or(&Value::Null)))
}

pub fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    text.chars().take(max - 1).chain(['…']).collect()
}

/// The title and body to show, cut to length. The plugin's name leads the title, so a plugin can't pass
/// for Wings or Claude.
pub fn notification(plugin: &Plugin, title: &str, body: &str) -> Result<(String, String), String> {
    let id = &plugin.manifest.id;
    if !plugin.manifest.permissions.notify {
        return Err(format!("{id} may not show notifications"));
    }
    let title = title.trim();
    if title.is_empty() {
        return Err("A notification needs a title".into());
    }
    Ok((format!("{}: {}", plugin.manifest.name, clip(title, NOTIFY_TITLE_MAX)), clip(body.trim(), NOTIFY_BODY_MAX)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{loading::load, test_support::plugin};
    use serde_json::Value;
    use std::{fs, path::Path};

    #[test]
    fn a_companion_is_covered_by_its_parent_only_when_it_asks_for_nothing_more() {
        let own = |name: &str| {
            let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins").join(name);
            serde_json::from_str::<crate::manifest::Manifest>(&fs::read_to_string(dir.join("wings-plugin.json")).unwrap()).unwrap().permissions
        };
        let (chat, code) = (own("claude-chat"), own("claude-code"));
        assert!(covered_by(&code, &chat), "claude-code asks for what claude-chat already holds");
        assert!(!covered_by(&chat, &code), "and not the other way round");

        let mut more = code.clone();
        more.processes.push("claude edit-hook-extra []".into());
        assert!(!covered_by(&more, &chat), "a process the parent lacks");
        let mut more = code.clone();
        more.fetch.push("GET https://example.com/".into());
        assert!(!covered_by(&more, &chat), "a list the parent lacks");
        let mut more = code.clone();
        more.disk_usage = true;
        assert!(!covered_by(&more, &chat), "a switch the parent lacks");
        assert!(covered_by(&Permissions::default(), &Permissions::default()));
    }

    #[test]
    fn claude_accounts_need_their_permission() {
        let dir = std::env::temp_dir().join(format!("wings-claude-accounts-perm-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("main.js"), "").unwrap();
        let manifest = |permissions: Value| {
            let m = serde_json::json!({ "id": "t", "name": "T", "version": "1", "api": 1, "main": "main.js", "permissions": permissions });
            fs::write(dir.join("wings-plugin.json"), m.to_string()).unwrap();
            load(&dir).unwrap()
        };
        assert!(!may_use_claude_accounts(&manifest(serde_json::json!({}))));
        assert!(!may_use_claude_accounts(&manifest(serde_json::json!({ "worktrees": true, "panes": ["claude"] }))));
        assert!(may_use_claude_accounts(&manifest(serde_json::json!({ "claudeAccounts": true }))));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn statusline_needs_its_permission() {
        let dir = std::env::temp_dir().join(format!("wings-statusline-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("main.js"), "").unwrap();
        let manifest = |permissions: Value| {
            let m = serde_json::json!({ "id": "t", "name": "T", "version": "1", "api": 1, "main": "main.js", "permissions": permissions });
            fs::write(dir.join("wings-plugin.json"), m.to_string()).unwrap();
            load(&dir).unwrap()
        };
        assert!(!may_read_statusline(&manifest(serde_json::json!({}))));
        assert!(!may_read_statusline(&manifest(serde_json::json!({ "transcript": ["assistant"] }))));
        assert!(may_read_statusline(&manifest(serde_json::json!({ "statusline": true }))));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn web_views_and_cookie_imports_each_need_their_permission() {
        let dir = std::env::temp_dir().join(format!("wings-web-view-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("main.js"), "").unwrap();
        let manifest = |permissions: Value| {
            let m = serde_json::json!({ "id": "t", "name": "T", "version": "1", "api": 1, "main": "main.js", "permissions": permissions });
            fs::write(dir.join("wings-plugin.json"), m.to_string()).unwrap();
            load(&dir).unwrap()
        };
        let none = manifest(serde_json::json!({ "openUrl": ["https://"], "fetch": ["https://example.com/"] }));
        assert!(!may_show_web_views(&none) && !may_import_browser_cookies(&none));
        // Showing pages is not reading another browser's cookies: each is its own line in the approval.
        let web = manifest(serde_json::json!({ "webView": true }));
        assert!(may_show_web_views(&web) && !may_import_browser_cookies(&web));
        assert!(may_import_browser_cookies(&manifest(serde_json::json!({ "webView": true, "browserCookies": true }))));
        // Running scripts in those pages is a third thing, and needs pages to run them in.
        assert!(!may_run_web_scripts(&web) && !may_run_web_scripts(&manifest(serde_json::json!({ "webScripts": true }))));
        assert!(may_run_web_scripts(&manifest(serde_json::json!({ "webView": true, "webScripts": true }))));
        // Using the Browser's extensions is a fourth, also only in pages of its own.
        assert!(!may_use_browser_extensions(&web) && !may_use_browser_extensions(&manifest(serde_json::json!({ "browserExtensions": true }))));
        assert!(may_use_browser_extensions(&manifest(serde_json::json!({ "webView": true, "browserExtensions": true }))));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn pane_output_needs_its_permission() {
        let dir = std::env::temp_dir().join(format!("wings-pane-output-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("main.js"), "").unwrap();
        let manifest = |permissions: Value| {
            let m = serde_json::json!({ "id": "t", "name": "T", "version": "1", "api": 1, "main": "main.js", "permissions": permissions });
            fs::write(dir.join("wings-plugin.json"), m.to_string()).unwrap();
            load(&dir).unwrap()
        };
        assert!(!may_read_pane_output(&manifest(serde_json::json!({}))));
        assert!(!may_read_pane_output(&manifest(serde_json::json!({ "panes": [], "sendToAgents": true, "ports": true }))));
        assert!(may_read_pane_output(&manifest(serde_json::json!({ "paneOutput": true }))));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ports_need_their_permission() {
        let dir = std::env::temp_dir().join(format!("wings-ports-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("main.js"), "").unwrap();
        let manifest = |permissions: Value| {
            let m = serde_json::json!({ "id": "t", "name": "T", "version": "1", "api": 1, "main": "main.js", "permissions": permissions });
            fs::write(dir.join("wings-plugin.json"), m.to_string()).unwrap();
            load(&dir).unwrap()
        };
        assert!(!may_read_ports(&manifest(serde_json::json!({}))));
        assert!(!may_read_ports(&manifest(serde_json::json!({ "exec": ["lsof"], "statusline": true }))));
        assert!(may_read_ports(&manifest(serde_json::json!({ "ports": true }))));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn sending_to_agents_needs_its_permission() {
        let dir = std::env::temp_dir().join(format!("wings-send-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("main.js"), "").unwrap();
        let manifest = |permissions: Value| {
            let m = serde_json::json!({ "id": "t", "name": "T", "version": "1", "api": 1, "main": "main.js", "permissions": permissions });
            fs::write(dir.join("wings-plugin.json"), m.to_string()).unwrap();
            load(&dir).unwrap()
        };
        assert!(!may_send_to_agents(&manifest(serde_json::json!({ "panes": ["claude"] }))));
        assert!(may_send_to_agents(&manifest(serde_json::json!({ "sendToAgents": true }))));
        assert!(!may_create_worktrees(&manifest(serde_json::json!({ "sendToAgents": true }))));
        assert!(may_create_worktrees(&manifest(serde_json::json!({ "worktrees": true }))));
        let caller = manifest(serde_json::json!({ "callTools": ["tasks list", "changes"] }));
        assert!(may_call_tool(&caller, "tasks", "list") && may_call_tool(&caller, "changes", "recent_commits"));
        assert!(!may_call_tool(&caller, "tasks", "create") && !may_call_tool(&caller, "disk", "collect"));
        assert!(!may_call_tool(&manifest(serde_json::json!({})), "tasks", "list"));
        let hearer = manifest(serde_json::json!({ "events": ["pr-tracker pr-state"] }));
        assert!(may_hear_event(&hearer, "pr-tracker", "pr-state"));
        assert!(!may_hear_event(&hearer, "pr-tracker", "other") && !may_hear_event(&hearer, "disk", "pr-state"));
        assert!(!may_hear_event(&manifest(serde_json::json!({})), "pr-tracker", "pr-state"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn acting_as_the_session_chat_needs_its_permission_and_declaring_a_provider_grants_none() {
        let dir = std::env::temp_dir().join(format!("wings-session-chat-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("main.js"), "").unwrap();
        let manifest = |permissions: Value, contributes: Value| {
            let m = serde_json::json!({ "id": "t", "name": "T", "version": "1", "api": 1, "main": "main.js", "permissions": permissions, "contributes": contributes });
            fs::write(dir.join("wings-plugin.json"), m.to_string()).unwrap();
            load(&dir).unwrap()
        };
        let provider = serde_json::json!({ "sessionProviders": [{ "id": "claude", "name": "Claude Code" }] });
        assert!(!may_use_session_chat(&manifest(serde_json::json!({}), serde_json::json!({}))));
        let declares = manifest(serde_json::json!({ "callTools": ["tasks"], "events": ["a b"], "openViews": ["a b"] }), provider.clone());
        assert!(!may_use_session_chat(&declares));
        assert_eq!(session_provider_ids(&declares).collect::<Vec<_>>(), ["claude"]);
        assert!(may_use_session_chat(&manifest(serde_json::json!({ "sessionChat": true }), serde_json::json!({}))));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn opening_another_plugins_view_needs_the_exact_entry() {
        let dir = std::env::temp_dir().join(format!("wings-openviews-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("main.js"), "").unwrap();
        let manifest = |permissions: Value| {
            let m = serde_json::json!({ "id": "t", "name": "T", "version": "1", "api": 1, "main": "main.js", "permissions": permissions });
            fs::write(dir.join("wings-plugin.json"), m.to_string()).unwrap();
            load(&dir).unwrap()
        };
        assert!(!may_open_view(&manifest(serde_json::json!({})), "claude-chat", "chat"));
        // The tools permission doesn't grant views.
        assert!(!may_open_view(&manifest(serde_json::json!({ "callTools": ["claude-chat"] })), "claude-chat", "chat"));
        let caller = manifest(serde_json::json!({ "openViews": ["claude-chat chat"] }));
        assert!(may_open_view(&caller, "claude-chat", "chat"));
        assert!(!may_open_view(&caller, "claude-chat", "history") && !may_open_view(&caller, "tasks", "chat"));
        // A bare plugin id names no view.
        assert!(!may_open_view(&manifest(serde_json::json!({ "openViews": ["claude-chat"] })), "claude-chat", "chat"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn agent_activity_needs_its_permission() {
        let dir = std::env::temp_dir().join(format!("wings-activity-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("main.js"), "").unwrap();
        let manifest = |permissions: Value| {
            let m = serde_json::json!({ "id": "t", "name": "T", "version": "1", "api": 1, "main": "main.js", "permissions": permissions });
            fs::write(dir.join("wings-plugin.json"), m.to_string()).unwrap();
            load(&dir).unwrap()
        };
        assert!(!may_read_agent_activity(&manifest(serde_json::json!({}))));
        assert!(!may_read_agent_activity(&manifest(serde_json::json!({ "transcript": ["assistant"], "statusline": true }))));
        assert!(may_read_agent_activity(&manifest(serde_json::json!({ "agentActivity": true }))));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn disk_usage_needs_its_permission() {
        let dir = std::env::temp_dir().join(format!("wings-diskusage-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("main.js"), "").unwrap();
        let manifest = |permissions: Value| {
            let m = serde_json::json!({ "id": "t", "name": "T", "version": "1", "api": 1, "main": "main.js", "permissions": permissions });
            fs::write(dir.join("wings-plugin.json"), m.to_string()).unwrap();
            load(&dir).unwrap()
        };
        assert!(!may_scan_disks(&manifest(serde_json::json!({}))));
        assert!(!may_scan_disks(&manifest(serde_json::json!({ "exec": ["df"], "ports": true }))));
        assert!(may_scan_disks(&manifest(serde_json::json!({ "diskUsage": true }))));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn notifications_need_permission_are_cut_to_length_and_rate_limited() {
        let mut p = plugin(Path::new("/tmp"), &[], &[]);
        assert!(notification(&p, "Done", "").unwrap_err().contains("may not show notifications"));
        p.manifest.permissions.notify = true;
        assert_eq!(notification(&p, " Build passed ", "main is green").unwrap(), ("T: Build passed".into(), "main is green".into()));
        assert!(notification(&p, "  ", "body").unwrap_err().contains("needs a title"));
        let (title, body) = notification(&p, &"t".repeat(500), &"ü".repeat(5000)).unwrap();
        assert_eq!((title.chars().count(), body.chars().count()), (3 + NOTIFY_TITLE_MAX, NOTIFY_BODY_MAX));
        assert!(body.ends_with('…'));

        let mut log = NotifyLog::default();
        let start = Instant::now();
        for i in 0..NOTIFY_LIMIT as u64 {
            assert!(log.allow("a", start + Duration::from_secs(i)).is_ok());
        }
        assert_eq!(log.allow("a", start + Duration::from_secs(10)), Err(Duration::from_secs(50)));
        // Each plugin has its own budget, and a refused call doesn't use any.
        assert!(log.allow("b", start + Duration::from_secs(10)).is_ok());
        assert!(log.allow("a", start + Duration::from_secs(59)).is_err());
        assert!(log.allow("a", start + Duration::from_secs(60)).is_ok());
        assert!(log.allow("a", start + Duration::from_secs(60)).is_err());
    }
}

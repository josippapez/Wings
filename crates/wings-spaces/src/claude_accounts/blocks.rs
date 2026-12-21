//! The MCP servers an account's `settings.json` blocks: `deniedMcpServers`. Claude Code hides a denied server completely
//! (`/mcp` doesn't list it), and has no command that edits the list, so Wings does, for the entries that name a server
//! (`{ "serverName": "teams" }`). Entries of another shape (`serverCommand`, `serverUrl`) are listed but never changed.
//!
//! A write changes only that key and goes in whole or not at all (a temporary file, then a rename), as Claude Code
//! writes the file, so the sync between the default account's `settings.json` and a sharing account's (`SettingsWatcher`)
//! takes it in like any other change. A file that isn't a JSON object is refused, never overwritten.

use std::path::Path;

use serde_json::{Map, Value, json};

use super::{SETTINGS, SETTINGS_SYNC, write_whole};

const KEY: &str = "deniedMcpServers";
/// The longest a server's name may be, in characters.
const NAME_LIMIT: usize = 200;

/// What `deniedMcpServers` holds.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Blocked {
    /// The `serverName` entries, in the file's order.
    pub names: Vec<String>,
    /// The entries of any other shape, each as one line (`serverUrl https://x/*`), which Wings shows and never edits.
    pub others: Vec<String>,
}

/// The servers the account in `dir` blocks. A missing file or key is none.
pub fn blocked(dir: &Path) -> Result<Blocked, String> {
    let settings = read(&dir.join(SETTINGS))?.unwrap_or_default();
    let Some(list) = settings.get(KEY) else { return Ok(Blocked::default()) };
    let Value::Array(list) = list else { return Err(not_a_list(dir)) };
    let mut found = Blocked::default();
    for entry in list {
        match entry.get("serverName").and_then(Value::as_str) {
            Some(name) => found.names.push(name.to_owned()),
            None => found.others.push(describe(entry)),
        }
    }
    Ok(found)
}

/// Blocks the server `server` in the account in `dir`, or unblocks it: adds `{ "serverName": server }`, or removes the
/// entries that name it. Writes nothing when the file already says so. `Ok(true)` when it wrote.
pub fn set_blocked(dir: &Path, server: &str, block: bool) -> Result<bool, String> {
    let name = valid_server(server)?;
    let _one_at_a_time = SETTINGS_SYNC.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let path = dir.join(SETTINGS);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let mut settings = match &text {
        Some(text) => match serde_json::from_str(text) {
            Ok(Value::Object(settings)) => settings,
            _ => return Err(format!("{} isn't a JSON object, so Wings left it alone", path.display())),
        },
        None => Map::new(),
    };
    let mut list = match settings.get(KEY) {
        None => Vec::new(),
        Some(Value::Array(list)) => list.clone(),
        Some(_) => return Err(not_a_list(dir)),
    };
    let named = |entry: &Value| entry.get("serverName").and_then(Value::as_str) == Some(name);
    let before = list.len();
    if block {
        if list.iter().any(named) {
            return Ok(false);
        }
        list.push(json!({ "serverName": name }));
    } else {
        list.retain(|entry| !named(entry));
        if list.len() == before {
            return Ok(false);
        }
    }
    // The key keeps its place in the file when it was there and a new one goes last. An empty list leaves the key out.
    let had = settings.contains_key(KEY);
    let mut next = Map::new();
    for (key, value) in settings {
        match (key == KEY, list.is_empty()) {
            (false, _) => next.insert(key, value),
            (true, false) => next.insert(key, Value::Array(list.clone())),
            (true, true) => None,
        };
    }
    if !had {
        next.insert(KEY.to_owned(), Value::Array(list));
    }
    let settings = next;
    let mut out = serde_json::to_string_pretty(&settings).map_err(|e| e.to_string())?;
    if text.as_deref().is_none_or(|text| text.ends_with('\n')) {
        out.push('\n');
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    write_whole(&path, out.as_bytes(), &path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(true)
}

fn valid_server(server: &str) -> Result<&str, String> {
    let ok = !server.trim().is_empty() && server.chars().count() <= NAME_LIMIT && !server.chars().any(char::is_control);
    if ok { Ok(server) } else { Err(format!("A server's name is 1 to {NAME_LIMIT} characters on one line")) }
}

fn not_a_list(dir: &Path) -> String {
    format!("{KEY} in {} isn't a list, so Wings left it alone", dir.join(SETTINGS).display())
}

fn read(path: &Path) -> Result<Option<Map<String, Value>>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => match serde_json::from_str(&text) {
            Ok(Value::Object(settings)) => Ok(Some(settings)),
            _ => Err(format!("{} isn't a JSON object, so Wings left it alone", path.display())),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// An entry that doesn't name a server, as one short line.
fn describe(entry: &Value) -> String {
    let line = match entry {
        Value::Object(fields) => fields
            .iter()
            .map(|(key, value)| match value {
                Value::String(text) => format!("{key} {text}"),
                other => format!("{key} {other}"),
            })
            .collect::<Vec<_>>()
            .join(", "),
        other => other.to_string(),
    };
    line.chars().take(120).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(name: &str, settings: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("wings-blocks-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        if !settings.is_empty() {
            std::fs::write(dir.join(SETTINGS), settings).unwrap();
        }
        dir
    }

    fn text(dir: &Path) -> String {
        std::fs::read_to_string(dir.join(SETTINGS)).unwrap()
    }

    #[test]
    fn a_server_is_blocked_and_unblocked_and_the_rest_of_the_file_stays() {
        let before = "{\n  \"model\": \"x\",\n  \"deniedMcpServers\": [\n    {\n      \"serverUrl\": \"https://a/*\"\n    }\n  ],\n  \"hooks\": {}\n}\n";
        let dir = account("block", before);
        assert_eq!(set_blocked(&dir, "teams", true), Ok(true));
        assert_eq!(set_blocked(&dir, "teams", true), Ok(false), "already blocked");
        let now = blocked(&dir).unwrap();
        assert_eq!((now.names, now.others), (vec!["teams".to_owned()], vec!["serverUrl https://a/*".to_owned()]));
        // Same keys in the same order, the list where it was.
        let keys: Vec<String> = serde_json::from_str::<Map<String, Value>>(&text(&dir)).unwrap().keys().cloned().collect();
        assert_eq!(keys, ["model", "deniedMcpServers", "hooks"]);
        assert_eq!(set_blocked(&dir, "teams", false), Ok(true));
        assert_eq!(text(&dir), before, "back as it was");
        assert_eq!(set_blocked(&dir, "teams", false), Ok(false));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_key_goes_when_its_last_entry_does_and_a_missing_file_is_made() {
        let dir = account("empty", "{\n  \"model\": \"x\"\n}\n");
        set_blocked(&dir, "teams", true).unwrap();
        set_blocked(&dir, "teams", false).unwrap();
        assert_eq!(text(&dir), "{\n  \"model\": \"x\"\n}\n");
        let none = account("none", "");
        assert_eq!(set_blocked(&none, "teams", false), Ok(false));
        assert!(!none.join(SETTINGS).exists());
        set_blocked(&none, "docs", true).unwrap();
        assert_eq!(blocked(&none).unwrap().names, ["docs"]);
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(none);
    }

    #[test]
    fn a_file_that_does_not_parse_or_a_key_that_is_not_a_list_is_refused_and_left_alone() {
        for bad in ["{ not json", "[1]", "{\"deniedMcpServers\": \"teams\"}"] {
            let dir = account("bad", bad);
            assert!(set_blocked(&dir, "teams", true).is_err(), "{bad}");
            assert!(set_blocked(&dir, "teams", false).is_err(), "{bad}");
            assert!(blocked(&dir).is_err(), "{bad}");
            assert_eq!(text(&dir), bad);
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn a_name_is_one_short_line() {
        let dir = account("name", "");
        for bad in ["", "  ", "a\nb", &"x".repeat(201)] {
            assert!(set_blocked(&dir, bad, true).is_err(), "{bad:?}");
        }
        assert!(!dir.join(SETTINGS).exists());
        assert!(set_blocked(&dir, "claude.ai Figma", true).is_ok());
        let _ = std::fs::remove_dir_all(dir);
    }
}

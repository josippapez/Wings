//! Where each profile's Chromium data lives, so that no two profiles ever share any. Chrome-style CEF keeps its global
//! context in `Default` under the profiles' root whatever `cache_path` names, and only that context's profile can have
//! extensions (the DevTools protocol loads them into it). The profile that starts Chromium in a run is the global one;
//! every other keeps its data in a folder of its own, named by `runtime::dir_name`, which its pages' context opens. So
//! before CEF starts, the starting profile's folder becomes `Default`, and the profile `Default` held goes back to its
//! own folder; `Default.owner` names whose `Default` is.

use std::path::{Path, PathBuf};

const DEFAULT: &str = "Default";
const OWNER: &str = "Default.owner";

/// The profile whose data `Default` holds, if one is noted.
fn owner(root: &Path) -> Option<String> {
    std::fs::read_to_string(root.join(OWNER)).ok().map(|owner| owner.trim().to_owned()).filter(|owner| !owner.is_empty())
}

/// The folder holding the data of the profile `name` (`runtime::dir_name`) under the profiles' root `root`.
pub fn home(root: &Path, name: &str) -> PathBuf {
    match owner(root).as_deref() == Some(name) {
        true => root.join(DEFAULT),
        false => root.join(name),
    }
}

/// Makes `Default` hold the data of the profile `name`, which starts Chromium: the profile it held goes back to its own
/// folder first. Each step is a rename, in an order a run stopped between two of them picks up from. A `Default` from
/// before owners were noted counts as the starting profile's. Fails rather than put two profiles' data in one folder.
pub fn make_global(root: &Path, name: &str) -> Result<(), String> {
    let default = root.join(DEFAULT);
    let held = owner(root);
    if held.as_deref() != Some(name) {
        if let Some(held) = held.filter(|_| default.exists()) {
            // A folder left empty (CEF made one for a context) is replaced; one with data stops it.
            std::fs::rename(&default, root.join(&held)).map_err(|error| format!("Chromium's data of {held} can't go back to its folder: {error}"))?;
        }
        std::fs::write(root.join(OWNER), name).map_err(|error| error.to_string())?;
    }
    let own = root.join(name);
    if !default.exists() && own.exists() {
        std::fs::rename(&own, &default).map_err(|error| format!("Chromium's data of {name} can't be opened: {error}"))?;
    }
    Ok(())
}

const SQLITE3: &str = "/usr/bin/sqlite3";

/// Fails when two versions of Chromium wrote the cookies. An argument of its own: sqlite3 runs the rest of the one that failed,
/// and `-bail` only keeps it from the next.
const SAME_VERSION: &str = "CREATE TEMP TABLE same(yes CHECK(yes));\
    INSERT INTO same SELECT a.value = b.value FROM main.meta a, old.meta b WHERE a.key = 'version' AND b.key = 'version';";

/// Puts claude.ai's cookies of the profile `old` in the one it runs on, unless that one is signed in there.
const MERGE: &str = "INSERT OR REPLACE INTO main.cookies SELECT * FROM old.cookies \
      WHERE (host_key IN ('claude.ai', 'claude.com') OR host_key LIKE '%.claude.ai' OR host_key LIKE '%.claude.com') \
      AND NOT EXISTS (SELECT 1 FROM main.cookies WHERE name = 'sessionKey' AND host_key LIKE '%claude.ai');";

/// Moves the profiles the plugin `from` kept for its accounts (`<from>.<scope>~<account>`) to the plugin profile `to`
/// (`browser.<scope>`), which shows those accounts' pages now: Claude chat signed in to claude.ai in web views of its own until
/// the Browser took them over. A profile `to` hasn't for the account is the old folder renamed, with all it kept; into one it
/// has go claude.ai's cookies. What can't be moved stays where it is, and the account signs in once more. Runs before Chromium
/// starts, which holds the files open. Answers the accounts it moved.
pub fn move_accounts(root: &Path, from: &str, to: &str) -> Vec<String> {
    let Ok(folders) = std::fs::read_dir(root) else { return Vec::new() };
    let mut accounts = Vec::new();
    let names: Vec<String> = folders.flatten().filter_map(|folder| folder.file_name().into_string().ok()).collect();
    for name in names.iter().filter(|name| name.strip_prefix(from).is_some_and(|rest| rest.starts_with('.'))) {
        let Some((_, account)) = name.split_once('~') else { continue };
        let (old, new) = (root.join(name), home(root, &format!("{to}~{account}")));
        let moved = if new.join("Cookies").exists() {
            merge(&old.join("Cookies"), &new.join("Cookies")).and_then(|()| std::fs::remove_dir_all(&old).map_err(|error| error.to_string()))
        } else {
            // One Chromium made and never used gives way.
            let _ = std::fs::remove_dir(&new);
            std::fs::rename(&old, &new).map_err(|error| error.to_string())
        };
        match moved {
            Ok(()) => accounts.push(account.to_owned()),
            Err(why) => eprintln!("[chromium] {from}'s sign-ins of {account} stay where they were: {why}"),
        }
    }
    accounts
}

fn merge(old: &Path, new: &Path) -> Result<(), String> {
    let attach = format!("ATTACH '{}' AS old;", old.to_string_lossy().replace('\'', "''"));
    let out = std::process::Command::new(SQLITE3).arg("-bail").arg(new).arg(attach).arg(SAME_VERSION).arg(MERGE).stdin(std::process::Stdio::null()).output().map_err(|error| error.to_string())?;
    // Its words name columns and files, never a cookie's value.
    out.status.success().then_some(()).ok_or_else(|| String::from_utf8_lossy(&out.stderr).trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn holds(folder: &Path, what: &str) -> bool {
        std::fs::read_to_string(folder.join("Cookies")).is_ok_and(|read| read == what)
    }

    fn with(root: &Path, folder: &str, what: &str) {
        std::fs::create_dir_all(root.join(folder)).unwrap();
        std::fs::write(root.join(folder).join("Cookies"), what).unwrap();
    }

    /// Whichever profile starts Chromium, its own data is in `Default` and every other profile's in its own folder:
    /// the Browser's cookies never show in another plugin's pages, nor theirs in the Browser's.
    #[test]
    fn the_profile_starting_chromium_gets_default_and_every_other_keeps_its_own() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        make_global(root, "browser.a").unwrap();
        assert!(!root.join(DEFAULT).exists(), "nothing yet: CEF makes it");
        with(root, DEFAULT, "browser's");
        with(root, "notes.b", "notes'");
        assert_eq!((home(root, "browser.a"), home(root, "notes.b")), (root.join(DEFAULT), root.join("notes.b")));

        make_global(root, "notes.b").unwrap();
        assert!(holds(&root.join(DEFAULT), "notes'") && holds(&root.join("browser.a"), "browser's"));
        assert_eq!((home(root, "browser.a"), home(root, "notes.b")), (root.join("browser.a"), root.join(DEFAULT)));

        make_global(root, "browser.a").unwrap();
        assert!(holds(&root.join(DEFAULT), "browser's") && holds(&root.join("notes.b"), "notes'"));
        make_global(root, "browser.a").unwrap();
        assert!(holds(&root.join(DEFAULT), "browser's"), "the same profile again moves nothing");
    }

    #[cfg(target_os = "macos")]
    fn cookies(folder: &Path, sql: &str) -> String {
        std::fs::create_dir_all(folder).unwrap();
        let out = std::process::Command::new(SQLITE3).arg(folder.join("Cookies")).arg(sql).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap()
    }

    /// An account signed in to claude.ai in the chat's own web views is signed in in the Browser: with all the folder held
    /// where the Browser had none, with claude.ai's cookies where it had one, and as it was where it was signed in already.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_accounts_the_chat_signed_in_are_the_browsers() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let store = |folder: &str, version: u32, rows: &[(&str, &str, &str)]| {
            let rows: String = rows.iter().map(|(host, name, value)| format!("INSERT INTO cookies VALUES('{host}','{name}','{value}');")).collect();
            cookies(&root.join(folder), &format!("CREATE TABLE meta(key, value); INSERT INTO meta VALUES('version','{version}'); CREATE TABLE cookies(host_key, name, value, UNIQUE(host_key, name)); {rows}"));
        };
        let old = [(".claude.ai", "sessionKey", "chats"), (".claude.ai", "cf", "chats"), (".example.com", "sid", "chats")];
        store("claude-chat.c~default", 24, &old);
        std::fs::create_dir_all(root.join("browser.b~default")).unwrap();
        store("claude-chat.c~work", 24, &old);
        store("browser.b~work", 24, &[(".claude.ai", "cf", "browsers"), (".example.com", "sid", "browsers")]);
        store("claude-chat.c~home", 24, &old);
        store("browser.b~home", 24, &[(".claude.ai", "sessionKey", "browsers")]);
        store("claude-chat.c~late", 23, &old);
        store("browser.b~late", 24, &[]);
        let mut moved = move_accounts(root, "claude-chat", "browser.b");
        moved.sort();
        assert_eq!(moved, ["default", "home", "work"]);
        let read = |folder: &str| cookies(&root.join(folder), "SELECT host_key || ' ' || name || ' ' || value FROM cookies ORDER BY 1;");
        assert_eq!(read("browser.b~default"), ".claude.ai cf chats\n.claude.ai sessionKey chats\n.example.com sid chats\n");
        assert_eq!(read("browser.b~work"), ".claude.ai cf chats\n.claude.ai sessionKey chats\n.example.com sid browsers\n");
        assert_eq!(read("browser.b~home"), ".claude.ai sessionKey browsers\n");
        let left: Vec<_> = ["default", "work", "home", "late"].into_iter().filter(|account| root.join(format!("claude-chat.c~{account}")).exists()).collect();
        assert_eq!((left, read("browser.b~late").as_str()), (vec!["late"], ""), "one another Chromium wrote stays");
    }

    /// A start stopped between two renames leaves no profile's data in another's place: the next start picks up.
    #[test]
    fn a_start_stopped_half_way_is_picked_up() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        // Stopped after `Default` went back to its owner's folder: noted for the old owner, no `Default`.
        with(root, "browser.a", "browser's");
        with(root, "notes.b", "notes'");
        std::fs::write(root.join(OWNER), "browser.a").unwrap();
        make_global(root, "notes.b").unwrap();
        assert!(holds(&root.join(DEFAULT), "notes'") && holds(&root.join("browser.a"), "browser's"));
        // Stopped after noting the new owner, before its folder became `Default`.
        std::fs::rename(root.join(DEFAULT), root.join("notes.b")).unwrap();
        make_global(root, "notes.b").unwrap();
        assert!(holds(&root.join(DEFAULT), "notes'"));
    }

    /// A `Default` from before owners were noted stays the starting profile's, an empty folder CEF made for a context
    /// is no obstacle, and a folder of data in the way stops the start rather than mixing two profiles.
    #[test]
    fn an_old_default_is_kept_and_data_in_the_way_stops_the_start() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        with(root, DEFAULT, "browser's");
        std::fs::create_dir_all(root.join("browser.a")).unwrap();
        make_global(root, "browser.a").unwrap();
        assert!(holds(&root.join(DEFAULT), "browser's"));
        make_global(root, "notes.b").unwrap();
        assert!(holds(&root.join("browser.a"), "browser's"), "into the empty folder CEF had made");
        with(root, DEFAULT, "notes'");
        with(root, "notes.b", "stray");
        assert!(make_global(root, "browser.a").is_err());
        assert!(holds(&root.join(DEFAULT), "notes'") && holds(&root.join("notes.b"), "stray") && holds(&root.join("browser.a"), "browser's"));
    }
}

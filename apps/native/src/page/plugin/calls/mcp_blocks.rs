//! `claudeMcpBlocks` and `setClaudeMcpBlocked`: the servers an account's `settings.json` blocks, listed, and blocked or
//! unblocked from a click in one of Wings' own plugins. The other keys of the file stay, and a file that isn't JSON is left alone.

use std::fs;

use serde_json::{Value, json};

use crate::page::plugin::testing::{Caller, Rig, plugin};

/// A built-in plugin with `claudeAccounts`, and two account folders in a scratch folder: the default one, whose
/// `settings.json` holds `settings` when it is given, and `.claude-work`.
fn setup(tag: &str, builtin: bool) -> (Rig, std::path::PathBuf, std::path::PathBuf) {
    let base = std::env::temp_dir().join(format!("wings-mcp-blocks-{}-{tag}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let (default, work) = (base.join(".claude"), base.join(".claude-work"));
    fs::create_dir_all(&default).unwrap();
    fs::create_dir_all(&work).unwrap();
    let rig = Rig::with(plugin(json!({ "permissions": { "claudeAccounts": true } })), builtin, vec![]);
    *rig.env.claude.lock().unwrap() = vec![default.clone(), work.clone()];
    (rig, default, work)
}

fn of_default() -> Value {
    json!({ "account": { "session": null }, "cwd": "/a" })
}

fn change(server: &str, blocked: bool) -> Value {
    let mut params = of_default();
    params["server"] = json!(server);
    params["blocked"] = json!(blocked);
    params
}

#[test]
fn the_blocked_servers_are_listed_by_name_and_the_other_entries_as_lines() {
    let (rig, default, _) = setup("list", true);
    assert_eq!(rig.allows("claudeMcpBlocks", of_default()), json!({ "servers": [], "others": [] }));
    fs::write(
        default.join("settings.json"),
        r#"{ "deniedMcpServers": [{ "serverName": "teams" }, { "serverUrl": "https://x.example/*" }, { "serverName": "docs" }] }"#,
    )
    .unwrap();
    assert_eq!(
        rig.allows("claudeMcpBlocks", of_default()),
        json!({ "servers": ["teams", "docs"], "others": ["serverUrl https://x.example/*"] })
    );
    let _ = fs::remove_dir_all(default.parent().unwrap());
}

#[test]
fn a_click_blocks_and_unblocks_in_the_chats_account_and_keeps_the_rest_of_the_file() {
    let (rig, default, work) = setup("click", true);
    let file = default.join("settings.json");
    let before = "{\n  \"model\": \"x\",\n  \"permissions\": {\n    \"allow\": [\n      \"Bash(ls)\"\n    ]\n  },\n  \"deniedMcpServers\": [\n    {\n      \"serverUrl\": \"https://x.example/*\"\n    }\n  ]\n}\n";
    fs::write(&file, before).unwrap();
    let page = Caller::start(&rig.host);
    assert_eq!(page.call_after_click("setClaudeMcpBlocked", change("teams", true)), Ok(Value::Null));
    let now: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(now["deniedMcpServers"], json!([{ "serverUrl": "https://x.example/*" }, { "serverName": "teams" }]));
    assert_eq!((&now["model"], &now["permissions"]), (&json!("x"), &json!({ "allow": ["Bash(ls)"] })));
    assert_eq!(page.call_after_click("setClaudeMcpBlocked", change("teams", false)), Ok(Value::Null));
    assert_eq!(fs::read_to_string(&file).unwrap(), before, "back as it was, the other entry kept");
    assert!(!work.join("settings.json").exists(), "only the chat's account was written");

    // A named account's own file, by the account the chat names.
    let mut params = change("docs", true);
    params["account"] = json!({ "session": null, "pick": { "name": "work" } });
    assert_eq!(page.call_after_click("setClaudeMcpBlocked", params), Ok(Value::Null));
    assert_eq!(fs::read_to_string(&file).unwrap(), before);
    assert!(fs::read_to_string(work.join("settings.json")).unwrap().contains("\"serverName\": \"docs\""));
    let _ = fs::remove_dir_all(default.parent().unwrap());
}

#[test]
fn a_settings_file_that_does_not_parse_is_refused_and_not_overwritten() {
    let (rig, default, _) = setup("parse", true);
    let file = default.join("settings.json");
    fs::write(&file, "{ \"model\": ").unwrap();
    let page = Caller::start(&rig.host);
    let refused = page.call_after_click("setClaudeMcpBlocked", change("teams", true)).unwrap_err();
    assert!(refused.contains("left it alone"), "{refused}");
    assert!(rig.refuses("claudeMcpBlocks", of_default()).contains("left it alone"));
    assert_eq!(fs::read_to_string(&file).unwrap(), "{ \"model\": ");
    let _ = fs::remove_dir_all(default.parent().unwrap());
}

#[test]
fn the_change_needs_a_click_a_built_in_plugin_the_permission_and_a_sane_request() {
    let (rig, default, _) = setup("gate", true);
    let page = Caller::start(&rig.host);
    let refused = page.call("setClaudeMcpBlocked", change("teams", true)).unwrap_err();
    assert!(refused.contains("change the blocked MCP servers only right after you click"), "{refused}");
    assert!(rig.refuses("setClaudeMcpBlocked", change("teams", true)).contains("only right after you click"), "main has no click");
    for params in [
        change("", true),
        change("a\nb", true),
        json!({ "account": { "session": null }, "cwd": "/a", "server": "teams" }),
        // A request that would copy a transcript into another account.
        json!({ "account": { "session": "s", "pick": { "name": "work" }, "bring": true }, "cwd": "/a", "server": "teams", "blocked": true }),
        json!({ "account": { "session": null }, "server": "teams", "blocked": true }),
    ] {
        assert!(page.call_after_click("setClaudeMcpBlocked", params.clone()).is_err(), "{params}");
    }
    assert!(!default.join("settings.json").exists(), "nothing was written");
    let _ = fs::remove_dir_all(default.parent().unwrap());

    let (other, folder, _) = setup("other", false);
    let page = Caller::start(&other.host);
    assert_eq!(
        page.call_after_click("setClaudeMcpBlocked", change("teams", true)).unwrap_err(),
        "Only Wings' own plugins can change the blocked MCP servers"
    );
    assert!(!folder.join("settings.json").exists());
    let _ = fs::remove_dir_all(folder.parent().unwrap());

    let without = Rig::new(json!({}), vec![]);
    assert_eq!(without.refuses("claudeMcpBlocks", of_default()), "probe may not use Claude Code accounts");
    assert_eq!(
        Caller::start(&without.host).call_after_click("setClaudeMcpBlocked", change("teams", true)).unwrap_err(),
        "probe may not use Claude Code accounts"
    );
}

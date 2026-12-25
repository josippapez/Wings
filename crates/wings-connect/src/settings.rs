//! Puts `wings statusline` in Claude Code's `statusLine` setting without taking it over: the status line you
//! already had runs after Wings, on the same input, so it still shows. It also adds `wings hook` to the
//! `SessionStart`, `PreToolUse`, `UserPromptSubmit` and `Stop` hooks, after the hooks you have. Removing Wings puts yours back as it was.
//! On Windows a hook starts `wings.exe` with `args` and no shell; the status line has no such form, so it is written for
//! the shell Claude Code runs it in there (`Style`).

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

const PASS: &str = " statusline --pass | {\n";
/// `PASS` in PowerShell, whose script block gets the piped input as `$input`.
const PS_PASS: &str = " statusline --pass | & {\n$input | ";

/// Before a PowerShell pipe: Windows PowerShell 5.1 reads a program in the console's code page and writes to one in
/// ASCII, which garbles everything else. Without a byte order mark, which your status line would read as input: where the
/// console reads UTF-8 already, `InputEncoding` is what adds one.
const PS_UTF8: &str = "$OutputEncoding = [Console]::InputEncoding = [Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false\n";

/// The shell Claude Code runs the status line in: `sh`, or on Windows Git Bash, else PowerShell.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Style {
    Sh,
    GitBash,
    PowerShell,
}

fn style() -> Style {
    if !cfg!(windows) {
        Style::Sh
    } else if git_bash() {
        Style::GitBash
    } else {
        Style::PowerShell
    }
}

/// Where Claude Code looks for Git Bash: `CLAUDE_CODE_GIT_BASH_PATH`, beside the `git` on PATH, or Git's own folder.
fn git_bash() -> bool {
    let named = std::env::var_os("CLAUDE_CODE_GIT_BASH_PATH").map(PathBuf::from);
    let beside_git = wings_plugins::exec::find_program("git").and_then(|git| Some(git.parent()?.parent()?.join("bin").join("bash.exe")));
    let installed = std::env::var_os("ProgramFiles").map(|dir| PathBuf::from(dir).join(r"Git\bin\bash.exe"));
    [named, beside_git, installed].into_iter().flatten().any(|bash| bash.is_file())
}

/// Whether the status line names Wings without quotes, as one on a Windows drive (`C:/…`) can be.
fn is_bare(path: &str) -> bool {
    wings_plugins::paths::on_a_drive(path) && is_one_word(path)
}

/// Whether a path with `/` reads as one word in Git Bash and in PowerShell, unquoted.
pub(crate) fn is_one_word(path: &str) -> bool {
    !path.is_empty() && path.chars().all(|c| c.is_alphanumeric() || ":/._-+~".contains(c))
}

/// The settings file of an account, `None` being the default one.
pub fn settings_path(account: Option<&str>) -> PathBuf {
    wings_spaces::claude_accounts::dir(account).join("settings.json")
}

fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

fn unquote(s: &str) -> Option<String> {
    Some(s.strip_prefix('\'')?.strip_suffix('\'')?.replace(r"'\''", "'"))
}

/// Whether `exe` is a Wings program: `wings`, or a copy Cargo keeps in `target/*/deps` as `wings-<hash>`. Such a copy
/// once wrote itself in, and read as someone else's command it stayed there, wrapped, after `cargo clean` removed it.
fn is_wings(exe: &str) -> bool {
    // Split by hand: a Windows path is read the same on every system.
    let name = exe.rsplit(['/', '\\']).next().unwrap_or_default();
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    stem == "wings" || stem.strip_prefix("wings-").is_some_and(|hash| !hash.is_empty() && hash.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// The command Wings writes. Yours goes in a group so it runs in Claude Code's own shell, unchanged.
fn wrap(exe: &Path, yours: Option<&str>, style: Style) -> String {
    let exe = exe.to_string_lossy();
    // Git Bash eats unquoted backslashes; `/` works in both of Windows' shells.
    let exe = if style == Style::Sh { exe.into_owned() } else { exe.replace('\\', "/") };
    if yours.is_none() && style != Style::Sh && is_bare(&exe) {
        return format!("{exe} statusline");
    }
    let (wings, pass, end) = match style {
        Style::PowerShell => (format!("& '{}'", exe.replace('\'', "''")), PS_PASS, "\n}"),
        Style::Sh | Style::GitBash => (quote(&exe), PASS, "\n}"),
    };
    let utf8 = if style == Style::PowerShell { PS_UTF8 } else { "" };
    match yours {
        Some(yours) => format!("{utf8}{wings}{pass}{yours}{end}"),
        None => format!("{wings} statusline"),
    }
}

/// The Wings program in a command Wings wrote, and the status line it runs after itself.
fn unwrap(command: &str) -> Option<(String, Option<String>)> {
    let command = command.strip_prefix(PS_UTF8).unwrap_or(command);
    let (wings, yours) = match command.split_once(PS_PASS).or_else(|| command.split_once(PASS)) {
        Some((wings, rest)) => (wings, Some(rest.strip_suffix("\n}")?.to_string())),
        None => (command.strip_suffix(" statusline")?, None),
    };
    let exe = match wings.strip_prefix("& '") {
        Some(rest) => rest.strip_suffix('\'')?.replace("''", "'"),
        None if is_bare(wings) => wings.to_string(),
        None => unquote(wings)?,
    };
    is_wings(&exe).then_some((exe, yours))
}

/// Your status line with any Wings wrappers peeled off it: one Wings in front is all it needs.
fn yours_only(mut yours: Option<String>) -> Option<String> {
    while let Some((_, inner)) = yours.as_deref().and_then(unwrap) {
        yours = inner;
    }
    yours
}

fn read(path: &Path) -> Result<Map<String, Value>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => match serde_json::from_str(&text) {
            Ok(Value::Object(settings)) => Ok(settings),
            _ => Err(format!("{} isn't valid JSON, so Wings left it alone", path.display())),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Map::new()),
        Err(e) => Err(e.to_string()),
    }
}

/// Claude Code writes this file with two-space indents and keeps its key order, and so does Wings.
fn write(path: &Path, settings: &Map<String, Value>) -> Result<(), String> {
    let mut text = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    text.push('\n');
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    crate::write_whole(path, text.as_bytes()).map_err(|e| e.to_string())
}

fn command(settings: &Map<String, Value>) -> Option<&str> {
    let line = settings.get("statusLine")?;
    (line.get("type")?.as_str()? == "command").then_some(())?;
    line.get("command")?.as_str()
}

/// The hooks Wings adds, with the matcher each one has. `PreToolUse` is for every tool, in subagents too: the plan limit's
/// note has to reach an edit or a subagent's start, not just a command, and `wings hook` answers in about 8 ms. `Stop` (the
/// end of a turn) is the last field, `async`: it runs in the background, so Claude Code never waits on it.
const HOOKS: [(&str, Option<&str>, bool); 4] =
    [("SessionStart", None, false), ("PreToolUse", None, false), ("UserPromptSubmit", None, false), ("Stop", None, true)];
/// Claude Code's own cap is 600 s; Wings answers within 2 s or says nothing.
const HOOK_TIMEOUT: u64 = 5;

/// The Wings program in a hook Wings wrote: `command` and `args` on Windows, else one `sh` command.
fn hook_exe(hook: &Value) -> Option<String> {
    let command = hook.get("command")?.as_str()?;
    let exe = match hook.get("args") {
        Some(args) => (*args == json!(["hook"])).then(|| command.to_string())?,
        None => unquote(command.strip_suffix(" hook")?)?,
    };
    is_wings(&exe).then_some(exe)
}

/// The hooks of `event`'s entries that run `wings hook`.
fn hook_commands<'a>(settings: &'a mut Map<String, Value>, event: &str) -> Vec<&'a mut Value> {
    let Some(Value::Array(entries)) = settings.get_mut("hooks").and_then(|h| h.get_mut(event)) else { return vec![] };
    entries
        .iter_mut()
        .filter_map(|entry| entry.get_mut("hooks")?.as_array_mut())
        .flatten()
        .filter(|hook| hook_exe(hook).is_some())
        .collect()
}

/// Whether Claude Code's status line and hooks go through Wings.
pub fn connected(path: &Path) -> bool {
    read(path).is_ok_and(|mut s| {
        command(&s).and_then(unwrap).is_some() && HOOKS.iter().all(|(event, _, _)| !hook_commands(&mut s, event).is_empty())
    })
}

fn add_statusline(settings: &mut Map<String, Value>, exe: &Path, style: Style) -> Result<bool, String> {
    let next = match settings.get("statusLine") {
        None => wrap(exe, None, style),
        Some(_) => {
            let current = command(settings).ok_or("Claude Code's statusLine isn't a command, so Wings left it alone")?;
            let next = match unwrap(current) {
                Some((_, yours)) => wrap(exe, yours_only(yours).as_deref(), style),
                None => wrap(exe, Some(current), style),
            };
            if next == current {
                return Ok(false);
            }
            next
        }
    };
    let line = settings.entry("statusLine").or_insert_with(|| json!({ "type": "command" }));
    line["command"] = Value::String(next);
    Ok(true)
}

/// Adds `wings hook` after the hooks you have for each event, or repoints it when Wings moved.
fn add_hooks(settings: &mut Map<String, Value>, exe: &Path, style: Style) -> Result<bool, String> {
    let (ours, args) = match style {
        Style::Sh => (format!("{} hook", quote(&exe.to_string_lossy())), None),
        Style::GitBash | Style::PowerShell => (exe.to_string_lossy().into_owned(), Some(json!(["hook"]))),
    };
    let mut changed = false;
    for (event, matcher, background) in HOOKS {
        changed |= set_matcher(settings, event, matcher);
        let found = hook_commands(settings, event);
        if !found.is_empty() {
            // The first stays, repointed; any other Wings hook would run Wings twice, or a program that is gone.
            let extra = found.len() > 1;
            if let Some(first) = found.into_iter().next() {
                if first["command"] != ours.as_str() || first.get("args") != args.as_ref() {
                    first["command"] = Value::String(ours.clone());
                    match (&args, first.as_object_mut()) {
                        (Some(args), _) => first["args"] = args.clone(),
                        (None, Some(hook)) => _ = hook.shift_remove("args"),
                        (None, None) => {}
                    }
                    changed = true;
                }
                if background && first.get("async") != Some(&Value::Bool(true)) {
                    first["async"] = Value::Bool(true);
                    changed = true;
                }
            }
            if extra {
                drop_extra_hooks(settings, event);
                changed = true;
            }
            continue;
        }
        let hooks = settings.entry("hooks").or_insert_with(|| json!({}));
        let entries = hooks
            .as_object_mut()
            .ok_or("Claude Code's hooks isn't an object, so Wings left it alone")?
            .entry(event)
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .ok_or_else(|| format!("Claude Code's {event} hooks isn't a list, so Wings left it alone"))?;
        let mut entry = Map::new();
        if let Some(matcher) = matcher {
            entry.insert("matcher".into(), json!(matcher));
        }
        let mut hook = json!({ "type": "command", "command": ours });
        if let Some(args) = &args {
            hook["args"] = args.clone();
        }
        hook["timeout"] = json!(HOOK_TIMEOUT);
        if background {
            hook["async"] = Value::Bool(true);
        }
        entry.insert("hooks".into(), json!([hook]));
        entries.push(Value::Object(entry));
        changed = true;
    }
    Ok(changed)
}

/// Gives the entries of `event` that hold only `wings hook`, which Wings added, the matcher it adds them with now: an older
/// Wings ran `PreToolUse` for Bash alone. Yours keep theirs. Whether one changed.
fn set_matcher(settings: &mut Map<String, Value>, event: &str, matcher: Option<&str>) -> bool {
    let Some(Value::Array(entries)) = settings.get_mut("hooks").and_then(|h| h.get_mut(event)) else { return false };
    let mut changed = false;
    for entry in entries.iter_mut().filter_map(Value::as_object_mut) {
        let ours = entry.get("hooks").and_then(Value::as_array).is_some_and(|hooks| {
            !hooks.is_empty() && hooks.iter().all(|hook| hook_exe(hook).is_some())
        });
        if !ours || entry.get("matcher").and_then(Value::as_str) == matcher {
            continue;
        }
        match matcher {
            Some(matcher) => entry.insert("matcher".into(), json!(matcher)),
            None => entry.remove("matcher"),
        };
        changed = true;
    }
    changed
}

/// Leaves only the first `wings hook` of `event`, and drops an entry that held only one of the others.
fn drop_extra_hooks(settings: &mut Map<String, Value>, event: &str) {
    let Some(Value::Array(entries)) = settings.get_mut("hooks").and_then(|h| h.get_mut(event)) else { return };
    let mut seen = false;
    for entry in entries.iter_mut() {
        if let Some(list) = entry.get_mut("hooks").and_then(Value::as_array_mut) {
            list.retain(|hook| {
                let ours = hook_exe(hook).is_some();
                let keep = !ours || !seen;
                seen |= ours;
                keep
            });
        }
    }
    entries.retain(|entry| entry.get("hooks").and_then(Value::as_array).is_none_or(|list| !list.is_empty()));
}

/// Takes `wings hook` out of each event, and an entry or event that held only that. Yours stay as they were.
fn remove_hooks(settings: &mut Map<String, Value>) -> bool {
    let mut changed = false;
    for (event, _, _) in HOOKS {
        let Some(Value::Array(entries)) = settings.get_mut("hooks").and_then(|h| h.get_mut(event)) else { continue };
        let is_ours = |hook: &Value| hook_exe(hook).is_some();
        for entry in entries.iter_mut() {
            if let Some(list) = entry.get_mut("hooks").and_then(Value::as_array_mut) {
                let had = list.len();
                list.retain(|hook| !is_ours(hook));
                changed |= list.len() != had;
            }
        }
        entries.retain(|entry| entry.get("hooks").and_then(Value::as_array).is_none_or(|list| !list.is_empty()));
        if entries.is_empty() {
            if let Some(Value::Object(hooks)) = settings.get_mut("hooks") {
                hooks.shift_remove(event);
            }
        }
    }
    if settings.get("hooks").and_then(Value::as_object).is_some_and(|h| h.is_empty()) && changed {
        settings.shift_remove("hooks");
    }
    changed
}

/// Puts Wings in front of your status line and after your hooks, or repoints both when Wings moved. Returns
/// whether the file changed.
pub fn add(path: &Path, exe: &Path) -> Result<bool, String> {
    add_for(path, exe, style())
}

fn add_for(path: &Path, exe: &Path, style: Style) -> Result<bool, String> {
    let mut settings = read(path)?;
    let line = add_statusline(&mut settings, exe, style)?;
    let hooks = add_hooks(&mut settings, exe, style)?;
    if !(line || hooks) {
        return Ok(false);
    }
    write(path, &settings)?;
    Ok(true)
}

/// Puts back the status line and hooks you had before Wings, or removes the ones Wings added. Returns whether the
/// file changed.
pub fn remove(path: &Path) -> Result<bool, String> {
    let mut settings = read(path)?;
    let mut changed = false;
    if let Some((_, yours)) = command(&settings).and_then(unwrap) {
        match yours {
            Some(yours) => settings["statusLine"]["command"] = Value::String(yours),
            None => {
                settings.shift_remove("statusLine");
            }
        }
        changed = true;
    }
    changed |= remove_hooks(&mut settings);
    if changed {
        write(path, &settings)?;
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HUD: &str = r#"/opt/homebrew/bin/bun --env-file /dev/null "$HOME/.claude/plugins/claude-hud/statusline.mjs""#;

    /// The tests say what the Mac gets, wherever they run.
    fn add(path: &Path, exe: &Path) -> Result<bool, String> {
        add_for(path, exe, Style::Sh)
    }

    fn file(name: &str, text: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("wings-claude-settings-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        std::fs::write(&path, text).unwrap();
        path
    }

    #[test]
    fn keeps_your_status_line_and_puts_it_back() {
        let before = format!(
            "{}\n",
            serde_json::to_string_pretty(&json!({
                "model": "opus",
                "statusLine": { "type": "command", "command": HUD, "refreshInterval": 5 },
                "outputStyle": "concise"
            }))
            .unwrap()
        );
        let path = file("wrap", &before);
        let exe = Path::new("/Applications/Wings.app/Contents/MacOS/wings");

        assert!(add(&path, exe).unwrap());
        let settings = read(&path).unwrap();
        assert_eq!(settings.keys().collect::<Vec<_>>(), ["model", "statusLine", "outputStyle", "hooks"]);
        assert_eq!(settings["statusLine"]["refreshInterval"], 5);
        assert_eq!(command(&settings), Some(format!("'{}'{PASS}{HUD}\n}}", exe.display()).as_str()));
        assert!(connected(&path));
        assert!(!add(&path, exe).unwrap(), "a second start changes nothing");

        assert!(remove(&path).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
    }

    #[cfg(unix)]
    #[test]
    fn writes_the_file_whole_and_keeps_it_yours_only() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        let exe = Path::new("/Applications/Wings.app/Contents/MacOS/wings");
        let path = file("private", "{}\n");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(add(&path, exe).unwrap());
        assert_eq!(mode(&path), 0o600);
        assert!(!path.with_extension("json.wings-tmp").exists());
        let new = path.with_file_name("new-settings.json");
        let _ = std::fs::remove_file(&new);
        assert!(add(&new, exe).unwrap());
        assert_eq!(mode(&new), 0o600, "a new settings file is for you only");
    }

    #[test]
    fn repoints_a_moved_wings_without_wrapping_twice() {
        let path = file("move", &json!({ "statusLine": { "type": "command", "command": "it's mine" } }).to_string());
        add(&path, Path::new("/old/wings")).unwrap();
        add(&path, Path::new("/new place/Wings.app/Contents/MacOS/wings")).unwrap();
        let settings = read(&path).unwrap();
        assert_eq!(unwrap(command(&settings).unwrap()), Some(("/new place/Wings.app/Contents/MacOS/wings".into(), Some("it's mine".into()))));
    }

    #[test]
    fn adds_one_when_you_had_none_and_removes_it_again() {
        let path = file("none", "{\n  \"model\": \"opus\"\n}\n");
        add(&path, Path::new("/a/wings")).unwrap();
        assert_eq!(command(&read(&path).unwrap()), Some("'/a/wings' statusline"));
        remove(&path).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{\n  \"model\": \"opus\"\n}\n");
    }

    #[test]
    fn hooks_go_after_yours_once_and_come_off_again() {
        let before = format!(
            "{}\n",
            serde_json::to_string_pretty(&json!({
                "model": "opus",
                "hooks": {
                    "PreToolUse": [
                        { "matcher": "Bash", "hooks": [{ "type": "command", "command": "rtk hook claude" }] },
                        { "matcher": "Edit", "hooks": [{ "type": "command", "command": "fmt" }] }
                    ],
                    "PostToolUse": [{ "hooks": [{ "type": "command", "command": "after" }] }]
                },
                "outputStyle": "concise"
            }))
            .unwrap()
        );
        let path = file("hooks", &before);
        let exe = Path::new("/Applications/Wings.app/Contents/MacOS/wings");

        assert!(add(&path, exe).unwrap());
        let settings = read(&path).unwrap();
        assert_eq!(settings.keys().collect::<Vec<_>>(), ["model", "hooks", "outputStyle", "statusLine"]);
        let pre = settings["hooks"]["PreToolUse"].as_array().unwrap();
        assert_eq!(pre.len(), 3);
        assert_eq!(pre[0]["hooks"][0]["command"], "rtk hook claude");
        assert_eq!(pre[1]["hooks"][0]["command"], "fmt");
        assert_eq!(pre[2], json!({ "hooks": [{ "type": "command", "command": format!("'{}' hook", exe.display()), "timeout": 5 }] }));
        assert_eq!(settings["hooks"]["SessionStart"].as_array().unwrap().len(), 1);
        assert_eq!(settings["hooks"]["SessionStart"][0].get("matcher"), None);
        assert_eq!(settings["hooks"]["PostToolUse"], json!([{ "hooks": [{ "type": "command", "command": "after" }] }]));
        assert_eq!(settings["hooks"].as_object().unwrap().keys().collect::<Vec<_>>(), ["PreToolUse", "PostToolUse", "SessionStart", "UserPromptSubmit", "Stop"]);
        // `Stop` runs in the background, so Claude Code never waits on it.
        assert_eq!(settings["hooks"]["Stop"], json!([{ "hooks": [{ "type": "command", "command": format!("'{}' hook", exe.display()), "timeout": 5, "async": true }] }]));
        assert_eq!(settings["hooks"]["UserPromptSubmit"], json!([{ "hooks": [{ "type": "command", "command": format!("'{}' hook", exe.display()), "timeout": 5 }] }]));
        assert!(connected(&path));
        assert!(!add(&path, exe).unwrap(), "a second add changes nothing");

        // Moved: repointed, not duplicated.
        let moved = Path::new("/new place/Wings.app/Contents/MacOS/wings");
        assert!(add(&path, moved).unwrap());
        let settings = read(&path).unwrap();
        assert_eq!(settings["hooks"]["PreToolUse"].as_array().unwrap().len(), 3);
        assert_eq!(settings["hooks"]["PreToolUse"][2]["hooks"][0]["command"], format!("'{}' hook", moved.display()));

        assert!(remove(&path).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
        assert!(!connected(&path));
    }

    #[test]
    fn hooks_added_to_a_file_without_any_leave_no_trace() {
        let path = file("nohooks", "{\n  \"model\": \"opus\"\n}\n");
        add(&path, Path::new("/a/wings")).unwrap();
        assert_eq!(read(&path).unwrap()["hooks"]["SessionStart"][0]["hooks"][0]["command"], "'/a/wings' hook");
        remove(&path).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{\n  \"model\": \"opus\"\n}\n");
    }

    /// An older Wings ran `PreToolUse` for Bash alone, so the plan limit's note never reached an edit or a subagent: its
    /// entry runs for every tool now, and yours keep their matchers.
    #[test]
    fn an_older_wings_bash_only_hook_runs_for_every_tool_and_yours_keep_theirs() {
        let exe = Path::new("/Applications/Wings.app/Contents/MacOS/wings");
        let ours = json!({ "matcher": "Bash", "hooks": [{ "type": "command", "command": format!("'{}' hook", exe.display()), "timeout": 5 }] });
        let yours = json!({ "matcher": "Bash", "hooks": [{ "type": "command", "command": "rtk hook claude" }] });
        let path = file("bash-only", &json!({ "hooks": { "PreToolUse": [yours.clone(), ours] } }).to_string());
        assert!(add(&path, exe).unwrap());
        let pre = read(&path).unwrap()["hooks"]["PreToolUse"].clone();
        assert_eq!(pre[0], yours);
        assert_eq!(pre[1], json!({ "hooks": [{ "type": "command", "command": format!("'{}' hook", exe.display()), "timeout": 5 }] }));
        assert!(!add(&path, exe).unwrap(), "a second start changes nothing");
    }

    /// Someone connected before `Stop` was added has the three old hooks: the next start adds `Stop`, async, and sets
    /// `async` on a Wings `Stop` entry that lacks it. Not connected until then.
    #[test]
    fn a_connected_file_without_stop_gets_it_in_the_background() {
        let exe = Path::new("/a/wings");
        let hook = json!({ "type": "command", "command": "'/a/wings' hook", "timeout": 5 });
        let old = |extra: Value| {
            let mut hooks = json!({ "SessionStart": [{ "hooks": [hook.clone()] }], "PreToolUse": [{ "hooks": [hook.clone()] }], "UserPromptSubmit": [{ "hooks": [hook.clone()] }] });
            if !extra.is_null() {
                hooks["Stop"] = extra;
            }
            json!({ "statusLine": { "type": "command", "command": "'/a/wings' statusline" }, "hooks": hooks }).to_string()
        };
        let path = file("no-stop", &old(Value::Null));
        assert!(!connected(&path));
        assert!(add(&path, exe).unwrap());
        assert!(connected(&path));
        assert_eq!(read(&path).unwrap()["hooks"]["Stop"], json!([{ "hooks": [{ "type": "command", "command": "'/a/wings' hook", "timeout": 5, "async": true }] }]));

        let path = file("sync-stop", &old(json!([{ "hooks": [{ "type": "command", "command": "mine" }] }, { "hooks": [hook.clone()] }])));
        assert!(add(&path, exe).unwrap());
        let stop = read(&path).unwrap()["hooks"]["Stop"].clone();
        assert_eq!(stop[0], json!({ "hooks": [{ "type": "command", "command": "mine" }] }));
        assert_eq!(stop[1]["hooks"][0]["async"], true);
        assert!(!add(&path, exe).unwrap());
    }

    /// What a build in `target/release/deps` left behind: wrapped inside the app's status line and in a hook of
    /// its own, both running a program `cargo clean` had removed.
    #[test]
    fn a_build_copy_left_in_the_settings_is_taken_out() {
        let app = Path::new("/Applications/Wings.app/Contents/MacOS/wings");
        let build = "/w/target/release/deps/wings-224b4daf414bfdd7";
        let nested = format!("'{}'{PASS}'{build}'{PASS}{HUD}\n}}\n}}", app.display());
        let hook = |exe: &str| json!({ "hooks": [{ "type": "command", "command": format!("'{exe}' hook"), "timeout": 5 }] });
        let bash = |exe: &str| json!({ "matcher": "Bash", "hooks": [{ "type": "command", "command": format!("'{exe}' hook"), "timeout": 5 }] });
        let path = file(
            "build-copy",
            &json!({
                "statusLine": { "type": "command", "command": nested },
                "hooks": { "SessionStart": [hook(build), hook(&app.to_string_lossy())], "PreToolUse": [bash(build), bash(&app.to_string_lossy())] }
            })
            .to_string(),
        );
        assert!(add(&path, app).unwrap());
        let settings = read(&path).unwrap();
        assert_eq!(command(&settings), Some(format!("'{}'{PASS}{HUD}\n}}", app.display()).as_str()));
        assert_eq!(settings["hooks"]["SessionStart"], json!([hook(&app.to_string_lossy())]));
        assert_eq!(settings["hooks"]["PreToolUse"], json!([hook(&app.to_string_lossy())]));
        assert!(!add(&path, app).unwrap(), "a second start changes nothing");
        assert!(!is_wings("/usr/bin/wingspan") && !is_wings("/x/wings-tool") && is_wings("/x/wings-0af"));
    }

    #[test]
    fn on_windows_a_hook_needs_no_shell_and_the_status_line_reads_in_it() {
        let exe = Path::new(r"C:\Programs\Wings\wings.exe");
        let spaced = Path::new(r"C:\Jane O'Neil\Wings\wings.exe");
        for (style, exe, alone, with_yours) in [
            (Style::GitBash, exe, "C:/Programs/Wings/wings.exe statusline", format!("'C:/Programs/Wings/wings.exe'{PASS}mine\n}}")),
            (Style::PowerShell, exe, "C:/Programs/Wings/wings.exe statusline", format!("{PS_UTF8}& 'C:/Programs/Wings/wings.exe'{PS_PASS}mine\n}}")),
            (Style::GitBash, spaced, r"'C:/Jane O'\''Neil/Wings/wings.exe' statusline", format!(r"'C:/Jane O'\''Neil/Wings/wings.exe'{PASS}mine{}", "\n}")),
            (Style::PowerShell, spaced, "& 'C:/Jane O''Neil/Wings/wings.exe' statusline", format!("{PS_UTF8}& 'C:/Jane O''Neil/Wings/wings.exe'{PS_PASS}mine\n}}")),
        ] {
            let forward = exe.to_string_lossy().replace('\\', "/");
            assert_eq!(wrap(exe, None, style), alone);
            assert_eq!(unwrap(alone), Some((forward.clone(), None)), "{alone}");
            assert_eq!(wrap(exe, Some("mine"), style), with_yours);
            assert_eq!(unwrap(&with_yours), Some((forward, Some("mine".into()))), "{with_yours}");

            let path = file(&format!("windows-{style:?}-{}", alone.len()), "{\n  \"model\": \"opus\"\n}\n");
            assert!(add_for(&path, exe, style).unwrap());
            let hook = read(&path).unwrap()["hooks"]["SessionStart"][0]["hooks"][0].clone();
            assert_eq!(hook, json!({ "type": "command", "command": exe, "args": ["hook"], "timeout": 5 }));
            assert!(connected(&path));
            assert!(!add_for(&path, exe, style).unwrap(), "a second start changes nothing");
            // Moved: repointed, not duplicated.
            let moved = Path::new(r"C:\Else\wings.exe");
            assert!(add_for(&path, moved, style).unwrap());
            let settings = read(&path).unwrap();
            assert_eq!(settings["hooks"]["PreToolUse"].as_array().unwrap().len(), 1);
            assert_eq!(settings["hooks"]["PreToolUse"][0]["hooks"][0]["command"], r"C:\Else\wings.exe");
            assert!(remove(&path).unwrap());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "{\n  \"model\": \"opus\"\n}\n");
        }
        // One on a share is quoted, so it is known again as Wings' and not wrapped once more on each start.
        let share = Path::new(r"\\nas\tools\wings.exe");
        for style in [Style::GitBash, Style::PowerShell] {
            assert_eq!(unwrap(&wrap(share, None, style)), Some(("//nas/tools/wings.exe".into(), None)));
        }
        // Someone else's unquoted command isn't Wings'.
        assert_eq!(unwrap("/usr/local/bin/wings statusline"), None);
    }

    /// What only Windows can show: the written line starts the program in the shell, and yours gets the input.
    #[cfg(windows)]
    #[test]
    fn your_status_line_still_gets_the_input_in_windows_shells() {
        use std::{io::Write, process::Stdio};
        let folder = std::env::temp_dir().join(format!("wings pass {}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        // Stands in for `wings statusline --pass`, which hands its input on.
        let wings = folder.join("wings.cmd");
        std::fs::write(&wings, "@findstr \"^\"\r\n").unwrap();
        let run = |mut command: std::process::Command| {
            let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
            child.stdin.take().unwrap().write_all("{\"model\":\"š€\"}\n".as_bytes()).unwrap();
            let (send, receive) = std::sync::mpsc::channel();
            std::thread::spawn(move || send.send(child.wait_with_output()));
            let out = receive.recv_timeout(std::time::Duration::from_secs(60)).expect("the shell ended").unwrap();
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        let mut powershell = std::process::Command::new("powershell");
        powershell.args(["-NoProfile", "-NonInteractive", "-Command"]).arg(wrap(&wings, Some("findstr model"), Style::PowerShell));
        assert_eq!(run(powershell), r#"{"model":"š€"}"#);
        if let Some(git) = wings_plugins::exec::find_program("git") {
            let bash = git.parent().and_then(Path::parent).map(|dir| dir.join("bin").join("bash.exe")).filter(|bash| bash.is_file());
            if let Some(bash) = bash {
                let script = folder.join("line.sh");
                std::fs::write(&script, wrap(&wings, Some("cat"), Style::GitBash)).unwrap();
                let mut bash = std::process::Command::new(bash);
                bash.arg(script.to_string_lossy().replace('\\', "/"));
                assert_eq!(run(bash), r#"{"model":"š€"}"#);
            }
        }
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn leaves_a_file_it_cant_read_alone() {
        let path = file("broken", "{ not json");
        assert!(add(&path, Path::new("/a/wings")).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ not json");
    }

    #[cfg(unix)]
    #[test]
    fn your_status_line_still_runs_and_gets_the_input() {
        let wings = std::env::temp_dir().join(format!("wings-pass-{}", std::process::id())).join("wings");
        std::fs::create_dir_all(wings.parent().unwrap()).unwrap();
        // Stands in for `wings statusline --pass`, which hands its input on.
        std::fs::write(&wings, "#!/bin/sh\ncat\n").unwrap();
        std::process::Command::new("chmod").arg("+x").arg(&wings).status().unwrap();
        let line = wrap(&wings, Some(r#"read input; echo "yours: $input""#), Style::Sh);
        let out = std::process::Command::new("sh")
            .arg("-c")
            .arg(&line)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .and_then(|mut child| {
                use std::io::Write;
                child.stdin.take().unwrap().write_all(b"{\"model\":1}\n")?;
                child.wait_with_output()
            })
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "yours: {\"model\":1}\n");
    }
}

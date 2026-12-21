//! Which Claude Code the chats run, whether a newer one is out, and the button that runs `claude upgrade`. Shown in the
//! Chat page in Wings Settings (`settings_page.rs`) and as a small pill in every chat's header (`pill`).
//!
//! The installed version is what `claude --version` prints. The newest is what Claude Code itself asks for on a native
//! install: a plain-text version at `https://downloads.claude.ai/claude-code-releases/latest`. It is kept in the plugin's
//! storage with the time it was read, which every frame shares, so any number of open chats fetch it once an hour.

use serde_json::{Value, json};
use std::cell::RefCell;
use wings_plugin::{host, task::spawn, ui::Node};

/// Where the newest version is, as plain text, and the pages it may be read from (`permissions.fetch`).
const LATEST_URL: &str = "https://downloads.claude.ai/claude-code-releases/latest";

/// How long a read of the newest version is kept.
const KEEP_MS: f64 = 3_600_000.0;

/// How often a chat reads the installed version again while Wings is in front: Claude Code updates itself, and an idle
/// chat moves to the new one within this long. `claude --version` takes about 10 ms; the newest version is read from the
/// network only once `KEEP_MS` has passed.
const INSTALLED_MS: u32 = 60_000;

/// Where the newest version is kept in the plugin's storage, as `{ "version", "at" }`, for every frame.
const LATEST_KEY: &str = "claude-latest";

/// What a frame that updated Claude Code tells the others, with the version now installed.
const INSTALLED: &str = "claudeInstalled";

/// What a note about a finished update adds.
const OPEN_CHATS: &str = "Chats that are open keep running the version they started with until they restart.";

/// `claude upgrade` downloads a build: five minutes is the most a call may wait.
const UPGRADE_MS: u32 = 300_000;

/// The longest error text shown, so a stack of output doesn't fill the page.
const ERROR_CHARS: usize = 300;

#[derive(Clone, Debug, Default, PartialEq)]
struct State {
    /// What `claude --version` printed, the version only.
    current: Option<String>,
    /// The newest version, once read.
    latest: Option<String>,
    checking: bool,
    upgrading: bool,
    /// How the last click on the button ended: the line `claude upgrade` ended with, or why it failed.
    outcome: Option<Result<String, String>>,
    /// The version this chat's Claude Code started as, when its session didn't say (`Options::version`): one installed
    /// since needs a restart of the chat to be used.
    ran: Option<String>,
    /// The installed version this chat last restarted for by itself, so a Claude Code that still says an older version
    /// once started isn't started again every minute.
    moved_to: Option<String>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

/// How the installed version stands against the newest.
#[derive(Debug, PartialEq)]
enum Standing {
    UpToDate,
    Available(String),
    Unknown,
}

/// The version in `claude --version`'s line, like `2.1.329 (Claude Code)`, when it starts with one.
fn parse_version(line: &str) -> Option<String> {
    let version = line.split_whitespace().next()?;
    numbers(version).map(|_| version.to_owned())
}

/// A version's numbers, `None` when it isn't dotted digits alone.
fn numbers(version: &str) -> Option<Vec<u64>> {
    version.split('.').map(|part| part.parse().ok()).collect::<Option<Vec<u64>>>().filter(|parts| parts.len() >= 2)
}

fn standing(current: Option<&str>, latest: Option<&str>) -> Standing {
    let (Some(current), Some(latest)) = (current, latest) else {
        return Standing::Unknown;
    };
    match (numbers(current), numbers(latest)) {
        (Some(have), Some(newest)) if newest > have => Standing::Available(latest.to_owned()),
        (Some(_), Some(_)) => Standing::UpToDate,
        _ => Standing::Unknown,
    }
}

fn printed(out: Result<serde_json::Value, String>) -> Result<String, String> {
    let out = out?;
    let stdout = out["stdout"].as_str().unwrap_or_default().trim();
    if out["code"] == 0 {
        return Ok(stdout.to_owned());
    }
    let stderr = out["stderr"].as_str().unwrap_or_default().trim();
    let said = if stderr.is_empty() { stdout } else { stderr };
    Err(said.chars().take(ERROR_CHARS).collect::<String>())
}

/// The line `claude upgrade` ended with: what it did, or that nothing was newer.
fn last_line(output: &str) -> String {
    output.lines().rev().map(str::trim).find(|line| !line.is_empty()).unwrap_or("Done").to_owned()
}

fn with<T>(change: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|state| change(&mut state.borrow_mut()))
}

/// The newest version another frame (or this one) read within the hour, from the plugin's storage.
fn shared_latest(now: f64) -> Option<String> {
    fresh(&host::storage::get(LATEST_KEY).ok()?, now)
}

/// The version in what was kept, when it was read within the hour (and not in the future, as a changed clock leaves it).
fn fresh(kept: &Value, now: f64) -> Option<String> {
    let (version, at) = (kept["version"].as_str()?, kept["at"].as_f64()?);
    (at <= now && now - at < KEEP_MS && numbers(version).is_some()).then(|| version.to_owned())
}

fn keep_latest(version: &str, now: f64) {
    drop(host::storage::set(LATEST_KEY, &json!({ "version": version, "at": now })));
}

/// Reads the installed version and the newest, which comes from the storage when it was read within the hour and from the
/// network otherwise. Runs when a chat or the settings page opens, and then hourly while Wings is in front (`start`).
pub fn check() {
    let go = with(|state| {
        if state.checking || state.upgrading {
            return false;
        }
        state.checking = true;
        true
    });
    if !go {
        return;
    }
    spawn(async move {
        let current = printed(host::exec("claude", &["--version"]).await).ok().and_then(|line| parse_version(&line));
        let now = host::now();
        let latest = match shared_latest(now) {
            Some(version) => Some(version),
            None => {
                let read = match host::fetch(LATEST_URL, "GET", None, None).await {
                    Ok(answer) if answer.status == 200 => numbers(answer.body.trim()).map(|_| answer.body.trim().to_owned()),
                    _ => None,
                };
                if let Some(version) = &read {
                    keep_latest(version, now);
                }
                read
            }
        };
        with(|state| {
            state.checking = false;
            if state.ran.is_none() {
                state.ran = current.clone();
            }
            state.current = current;
            state.latest = latest;
        });
        #[cfg(feature = "chat")]
        move_on();
    });
}

/// Reads the versions as a chat starts, and again every minute while Wings is in front.
#[cfg(feature = "chat")]
#[cfg_attr(any(feature = "subagent", feature = "pane"), allow(dead_code))]
pub fn start() {
    check();
    wings_plugin::poll::while_focused(INSTALLED_MS, false, check);
    host::on_broadcast(heard);
}

/// Another chat updated Claude Code: this one still runs the version it started as.
#[cfg(feature = "chat")]
fn heard(message: &Value) {
    if let Some(version) = message[INSTALLED].as_str().filter(|version| numbers(version).is_some()) {
        with(|state| state.current = Some(version.to_owned()));
    }
}

/// The chat starts Claude Code again, which runs the version installed now.
#[cfg(feature = "chat")]
pub fn launched() {
    with(|state| state.ran = state.current.clone());
}

/// Starts this chat's Claude Code again on its conversation, from the pill, so it runs the version installed since.
#[cfg(feature = "chat")]
fn restart() {
    let kept = crate::chat::with(|c| crate::fork_view::busy(c).is_none().then(|| (c.session.id.clone(), c.session.models.clone())));
    if let Some((resume, models)) = kept {
        crate::chat::launch_with(resume.clone(), crate::fork::Launch::default());
        crate::chat::with(|c| {
            // The model menu has no rows without them, so an open one would vanish until Claude Code answers with its own.
            c.session.models = models;
            // What is picked in it meanwhile is kept for this session (`chat::keep_choice`).
            c.session.id = resume;
        });
    }
}

/// The version installed since this chat's Claude Code started, when there is one. `ran` is what its session says it runs.
#[cfg(feature = "chat")]
fn newer_installed<'a>(state: &'a State, ran: Option<&str>) -> Option<&'a str> {
    let (ran, current) = (numbers(ran.or(state.ran.as_deref())?)?, state.current.as_deref()?);
    (numbers(current)? > ran).then_some(current)
}

/// Whether the chat can start Claude Code again without you noticing more than its conversation loading again: Claude Code
/// runs and has nothing under way or in the background, and nothing is open that a restart closes.
#[cfg(feature = "chat")]
fn quiet(c: &crate::chat::Chat) -> bool {
    c.provider.is_none()
        && crate::fork_view::busy(c).is_none()
        && !c.session.tasks.iter().any(crate::session::Task::active)
        && c.panel.is_none()
        && c.drafts.is_empty()
        // A message sent while it restarts waits until Claude Code runs again.
        && c.draft.trim().is_empty()
        && c.images.is_empty()
        && !c.model_dialog
        && !c.fork_ask
        && c.help.is_none()
        && c.shown <= crate::chat::PAGE
}

/// Starts the chat's Claude Code again on its conversation once a newer one is installed and the chat is quiet, so it runs
/// the new one: what a version brings, like new models in the model menu, comes only with a start. Once per version.
#[cfg(feature = "chat")]
fn move_on() {
    let installed = crate::chat::with(|c| {
        if !quiet(c) {
            return None;
        }
        with(|state| newer_installed(state, c.session.options.version.as_deref()).filter(|installed| state.moved_to.as_deref() != Some(installed)).map(str::to_owned))
    });
    let Some(installed) = installed else { return };
    with(|state| state.moved_to = Some(installed));
    restart();
}

/// Runs `claude upgrade` from a click on its button, then reads the version again.
fn upgrade() {
    if !with(|state| {
        if state.upgrading {
            return false;
        }
        state.upgrading = true;
        state.outcome = None;
        true
    }) {
        return;
    }
    spawn(async move {
        let done = printed(host::exec_timeout("claude", &["upgrade"], UPGRADE_MS).await);
        let current = printed(host::exec("claude", &["--version"]).await).ok().and_then(|line| parse_version(&line));
        if let Some(version) = &current {
            host::broadcast(&json!({ INSTALLED: version }));
        }
        with(|state| {
            state.upgrading = false;
            if current.is_some() {
                state.current = current;
            }
            state.outcome = Some(done.map(|output| last_line(&output)));
        });
    });
}

/// The line and badge for where the installed version stands.
#[cfg(feature = "settings")]
fn headline(state: &State) -> Node {
    use wings_plugin::ui::{badge, row, spinner, text};
    let name = match &state.current {
        Some(version) => format!("Claude Code {version}"),
        None if state.checking => "Claude Code".to_owned(),
        None => "Claude Code is not installed, or its version could not be read".to_owned(),
    };
    let mut line = row().prop("gap", "s").prop("wrap", true).child(text(name).prop("weight", "medium"));
    if state.checking && state.current.is_none() {
        return line.child(spinner());
    }
    line = match standing(state.current.as_deref(), state.latest.as_deref()) {
        Standing::UpToDate => line.child(badge("Up to date", Some("success"))),
        Standing::Available(version) => line.child(badge(format!("{version} available"), Some("warn"))),
        Standing::Unknown if state.current.is_some() => {
            line.child(badge("Newest version unknown", None).prop("title", "The newest version could not be read, so this can't say whether it is up to date"))
        }
        Standing::Unknown => line,
    };
    line
}

/// What the button changes: a stack of the version line, the button and how its last run ended.
#[cfg(feature = "settings")]
pub fn section() -> Node {
    use wings_plugin::ui::{button, notice, row, stack};
    let state = with(|state| state.clone());
    let available = matches!(standing(state.current.as_deref(), state.latest.as_deref()), Standing::Available(_));
    let variant = if available { "default" } else { "outline" };
    let update = button(if state.upgrading { "Updating Claude Code" } else { "Update Claude Code" }, variant, state.upgrading, upgrade)
        .prop("title", "Runs `claude upgrade`")
        .key("update-claude-code");
    let mut section = stack().prop("gap", "s").child(headline(&state)).child(row().child(update));
    section = match &state.outcome {
        Some(Ok(line)) => section.child(notice("success", format!("{line}. {OPEN_CHATS}"))),
        Some(Err(why)) => section.child(notice("danger", format!("Claude Code could not update: {why}"))),
        None => section,
    };
    section
}

/// The chat header's pill: the version in muted text, or, with a newer one out, a warn-toned button that updates. Narrow, the
/// version is left out and only an update (or its result) shows. `None` while the version is unread or `claude` isn't there.
#[cfg(feature = "chat")]
pub fn pill(narrow: bool, busy: Option<&str>, ran: Option<&str>) -> Option<Node> {
    use wings_plugin::ui::{badge, button, muted};
    let state = with(|state| state.clone());
    let version = state.current.as_deref()?;
    if state.upgrading {
        return Some(button("Updating", "ghost", true, upgrade).prop("size", "sm").prop("title", "Running `claude upgrade`").key("claude-update"));
    }
    if let Some(installed) = newer_installed(&state, ran) {
        let label = if narrow { "Restart".to_owned() } else { format!("Restart to use {installed}") };
        let title = match busy {
            Some(why) => format!("Claude Code {installed} is installed. {why}"),
            None => format!("Claude Code {installed} is installed. Restart this chat to use it: the conversation goes on"),
        };
        return Some(
            button("", "ghost", busy.is_some(), restart)
                .prop("size", "sm")
                .prop("label", "Restart Claude Code")
                .prop("title", title.as_str())
                .child(badge(label, Some("success")))
                .key("claude-restart"),
        );
    }
    let again = |label: &str, tone: &str, title: String| {
        button("", "ghost", false, upgrade)
            .prop("size", "sm")
            .prop("label", "Update Claude Code")
            .prop("title", title.as_str())
            .child(badge(label, Some(tone)))
            .key("claude-update")
    };
    match &state.outcome {
        Some(Err(why)) => return Some(again("Update failed", "danger", format!("Claude Code could not update: {why}. Click to try again"))),
        Some(Ok(line)) => {
            // Narrow, the version is in the tooltip only, so the chat's title keeps its room.
            let label = if narrow { "Updated".to_owned() } else { format!("Updated to {version}") };
            return Some(badge(label, Some("success")).prop("title", format!("Updated to {version}. {line}. {OPEN_CHATS}").as_str()));
        }
        None => {}
    }
    match standing(Some(version), state.latest.as_deref()) {
        Standing::Available(newest) => {
            let label = if narrow { "Update".to_owned() } else { format!("Update to {newest}") };
            Some(again(&label, "warn", format!("Claude Code {version} is installed and {newest} is out. Click to run `claude upgrade`. {OPEN_CHATS}")))
        }
        _ if narrow => None,
        Standing::UpToDate => Some(muted(format!("Claude Code {version}")).prop("size", "small").prop("title", "Up to date")),
        Standing::Unknown => Some(muted(format!("Claude Code {version}")).prop("size", "small").prop("title", "The newest version could not be read")),
    }
}

/// The foot of the "…" menu: the installed version, small and muted, and the newer one when there is one. `None` while the
/// version is unread.
#[cfg(feature = "chat")]
pub fn menu_foot() -> Option<wings_plugin::ui::Node> {
    let state = with(|state| state.clone());
    let version = state.current.as_deref()?;
    let said = match standing(Some(version), state.latest.as_deref()) {
        Standing::Available(newest) => format!("Claude Code {version} · {newest} is out"),
        _ => format!("Claude Code {version}"),
    };
    Some(wings_plugin::ui::menu_heading(said).key("claude-version"))
}

#[cfg(all(test, feature = "chat"))]
pub(crate) fn set_for_tests(version: &str) {
    with(|state| (state.current, state.latest) = (Some(version.to_owned()), Some(version.to_owned())));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    #[cfg(feature = "chat")]
    fn the_more_menu_ends_with_the_version_and_the_newer_one_when_there_is_one() {
        let foot = |latest: &str| {
            with(|state| (state.current, state.latest) = (Some("2.1.329".into()), Some(latest.into())));
            wings_plugin::ui::tree_json(menu_foot().unwrap())
        };
        assert_eq!(foot("2.1.329")["type"], "Heading", "a small line, not a row to click");
        assert!(foot("2.1.329").to_string().contains("\"Claude Code 2.1.329\""));
        assert!(foot("2.1.330").to_string().contains("Claude Code 2.1.329 · 2.1.330 is out"));
    }

    #[test]
    fn the_version_is_the_first_word_of_what_claude_prints() {
        assert_eq!(parse_version("2.1.329 (Claude Code)\n").as_deref(), Some("2.1.329"));
        assert_eq!(parse_version("2.1.329").as_deref(), Some("2.1.329"));
        assert_eq!(parse_version("claude: command not found"), None);
        assert_eq!(parse_version(""), None);
    }

    #[test]
    fn versions_compare_by_their_numbers_not_their_text() {
        assert_eq!(standing(Some("2.1.329"), Some("2.1.331")), Standing::Available("2.1.331".into()));
        assert_eq!(standing(Some("2.1.99"), Some("2.1.100")), Standing::Available("2.1.100".into()));
        assert_eq!(standing(Some("2.1.329"), Some("2.1.329")), Standing::UpToDate);
        // Ahead of the channel it was read from, as a build from another channel can be.
        assert_eq!(standing(Some("2.1.329"), Some("2.1.311")), Standing::UpToDate);
        assert_eq!(standing(None, Some("2.1.329")), Standing::Unknown);
        assert_eq!(standing(Some("2.1.329"), Some("<html>")), Standing::Unknown);
    }

    #[test]
    fn a_failed_command_gives_its_error_and_a_good_one_its_last_line() {
        assert_eq!(printed(Ok(json!({ "code": 0, "stdout": "a\nb\n", "stderr": "" }))), Ok("a\nb".into()));
        assert_eq!(printed(Ok(json!({ "code": 1, "stdout": "", "stderr": "EACCES: permission denied\n" }))), Err("EACCES: permission denied".into()));
        assert_eq!(printed(Err("claude is not installed or not on PATH".into())), Err("claude is not installed or not on PATH".into()));
        let long = "x".repeat(ERROR_CHARS + 50);
        assert_eq!(printed(Ok(json!({ "code": 1, "stdout": "", "stderr": long }))).unwrap_err().len(), ERROR_CHARS);
        assert_eq!(last_line("Checking for updates\nSuccessfully updated to 2.1.331\n\n"), "Successfully updated to 2.1.331");
        assert_eq!(last_line(""), "Done");
    }

    #[cfg(feature = "settings")]
    fn page(state: State) -> String {
        STATE.with(|kept| *kept.borrow_mut() = state);
        wings_plugin::ui::tree_json(section()).to_string()
    }

    #[cfg(feature = "settings")]
    #[test]
    fn the_button_is_primary_only_when_a_newer_version_is_out_and_busy_while_it_runs() {
        let known = State { current: Some("2.1.329".into()), latest: Some("2.1.329".into()), ..State::default() };
        let page_ok = page(known.clone());
        assert!(page_ok.contains("Claude Code 2.1.329") && page_ok.contains("Up to date") && page_ok.contains("\"variant\":\"outline\""));
        let newer = page(State { latest: Some("2.1.331".into()), ..known.clone() });
        assert!(newer.contains("2.1.331 available") && newer.contains("\"variant\":\"default\""));
        let busy = page(State { upgrading: true, ..known.clone() });
        assert!(busy.contains("Updating Claude Code") && busy.contains("\"disabled\":true"));
        let unread = page(State { latest: None, ..known });
        assert!(unread.contains("Newest version unknown"));
    }

    #[cfg(feature = "settings")]
    #[test]
    fn the_result_line_says_what_happened_and_that_open_chats_keep_the_old_version() {
        let known = State { current: Some("2.1.331".into()), latest: Some("2.1.331".into()), ..State::default() };
        let done = page(State { outcome: Some(Ok("Successfully updated to 2.1.331".into())), ..known.clone() });
        assert!(done.contains("Successfully updated to 2.1.331") && done.contains("until they restart"));
        let failed = page(State { outcome: Some(Err("EACCES".into())), ..known });
        assert!(failed.contains("Claude Code could not update: EACCES") && failed.contains("danger"));
    }

    #[test]
    fn a_click_runs_claude_upgrade_with_no_flags_and_then_reads_the_version_again() {
        let calls = std::rc::Rc::new(RefCell::new(Vec::<Vec<String>>::new()));
        let seen = calls.clone();
        host::testing::answer(move |method, params| {
            assert_eq!(method, "exec");
            let args: Vec<String> = params["args"].as_array().unwrap().iter().map(|arg| arg.as_str().unwrap().to_owned()).collect();
            seen.borrow_mut().push(std::iter::once(params["program"].as_str().unwrap().to_owned()).chain(args.clone()).collect());
            Ok(match args[0].as_str() {
                "upgrade" => json!({ "code": 0, "stdout": "Successfully updated to 2.1.331\n", "stderr": "" }),
                _ => json!({ "code": 0, "stdout": "2.1.331 (Claude Code)\n", "stderr": "" }),
            })
        });
        STATE.with(|kept| *kept.borrow_mut() = State { current: Some("2.1.329".into()), latest: Some("2.1.331".into()), ..State::default() });
        upgrade();
        wings_plugin::task::block_on(async {});
        let state = with(|state| state.clone());
        assert_eq!(*calls.borrow(), [vec!["claude", "upgrade"], vec!["claude", "--version"]]);
        assert_eq!(state.current.as_deref(), Some("2.1.331"));
        assert_eq!(state.outcome, Some(Ok("Successfully updated to 2.1.331".into())));
        assert!(!state.upgrading);
    }

    #[test]
    fn a_read_within_the_hour_is_shared_and_an_old_or_odd_one_is_not() {
        let kept = json!({ "version": "2.1.331", "at": 1000.0 });
        assert_eq!(fresh(&kept, 1000.0 + KEEP_MS - 1.0).as_deref(), Some("2.1.331"));
        assert_eq!(fresh(&kept, 1000.0 + KEEP_MS), None);
        assert_eq!(fresh(&kept, 500.0), None);
        assert_eq!(fresh(&json!({ "version": "<html>", "at": 1000.0 }), 1001.0), None);
        assert_eq!(fresh(&Value::Null, 1001.0), None);
    }

    #[cfg(feature = "chat")]
    fn pill_of(state: State, narrow: bool) -> Option<String> {
        STATE.with(|kept| *kept.borrow_mut() = state);
        pill(narrow, None, None).map(|node| wings_plugin::ui::tree_json(node).to_string())
    }

    /// Claude Code was updated after the chat's started: the pill offers a restart that goes on with the conversation,
    /// which waits while Claude works. Another chat's update counts too.
    #[cfg(feature = "chat")]
    #[test]
    fn once_a_newer_claude_code_is_installed_the_pill_offers_to_restart_the_chat() {
        let ran = State { current: Some("2.1.329".into()), latest: Some("2.1.331".into()), ran: Some("2.1.329".into()), ..State::default() };
        let updated = State { current: Some("2.1.331".into()), outcome: Some(Ok("Successfully updated to 2.1.331".into())), ..ran.clone() };
        let restart = pill_of(updated.clone(), true).unwrap();
        assert!(restart.contains("\"text\":\"Restart\"") && restart.contains("Button") && !restart.contains("\"disabled\":true"), "{restart}");
        let wide = pill_of(updated.clone(), false).unwrap();
        assert!(wide.contains("Restart to use 2.1.331"), "{wide}");
        STATE.with(|kept| *kept.borrow_mut() = updated);
        let working = wings_plugin::ui::tree_json(pill(true, Some("Claude is working. Do that when its turn has ended."), None).unwrap()).to_string();
        assert!(working.contains("\"disabled\":true") && working.contains("Claude is working"), "{working}");

        STATE.with(|kept| *kept.borrow_mut() = ran.clone());
        heard(&json!({ INSTALLED: "2.1.331" }));
        assert!(pill(true, None, None).map(|node| wings_plugin::ui::tree_json(node).to_string()).unwrap().contains("Restart"), "another chat's update");
        launched();
        let after = pill_of(with(|state| state.clone()), true);
        assert!(!after.as_deref().unwrap_or_default().contains("Restart"), "a restarted chat runs the new one: {after:?}");
    }

    /// Claude Code updates itself, and a chat's model menu lists what the version its process started as knows: Opus 5.6
    /// came with 2.1.354, and chats started on 2.1.353 never listed it. A quiet chat starts again on the new one by itself,
    /// on its conversation, and only once per version; a chat that is working waits.
    #[cfg(feature = "chat")]
    #[test]
    fn a_quiet_chat_moves_to_a_newer_claude_code_by_itself_once() {
        use crate::chat::{self, State as Run};
        let calls = std::rc::Rc::new(RefCell::new(Vec::<(String, Value)>::new()));
        let kept = calls.clone();
        host::testing::answer(move |method, params| {
            kept.borrow_mut().push((method.to_owned(), params.clone()));
            if let Some(answer) = crate::link::testing::answer(method, params) {
                return Ok(answer);
            }
            match params["program"].as_str() {
                Some("claude") => Ok(json!({ "code": 0, "stdout": "2.1.354 (Claude Code)\n", "stderr": "" })),
                _ => Ok(Value::Null),
            }
        });
        let on_old = |working: bool| {
            chat::with(|c| {
                c.cwd = "/work/shop".into();
                c.state = Run::Running;
                c.session = crate::session::Session::default();
                c.session.id = Some("abc".into());
                c.session.options.version = Some("2.1.353".into());
                c.session.models = vec![crate::session::Model {
                    value: "opus".into(),
                    name: "Opus 5.5".into(),
                    efforts: Vec::new(),
                    resolved: "claude-opus-5-5".into(),
                    fast: false,
                    description: String::new(),
                    overflow: false,
                }];
                c.session.working = working;
            })
        };
        let started = || crate::link::testing::spawned(&calls.borrow()).len();
        let read = || {
            check();
            wings_plugin::task::block_on(async {});
        };
        STATE.with(|kept| *kept.borrow_mut() = State::default());
        on_old(true);
        read();
        assert_eq!(started(), 0, "it waits while Claude works");
        on_old(false);
        chat::with(|c| c.draft = "And the totals".into());
        read();
        assert_eq!(started(), 0, "it waits for the message you are typing");
        chat::with(|c| c.draft.clear());
        read();
        let spawned = crate::link::testing::spawned(&calls.borrow());
        assert_eq!(spawned.len(), 1, "{:?}", calls.borrow());
        assert!(spawned[0]["flags"].as_array().unwrap().iter().any(|arg| arg == "--resume=abc"), "{}", spawned[0]["flags"]);
        assert_eq!(chat::with(|c| c.session.models.len()), 1, "an open model menu keeps its rows while the new one starts");
        // A model picked while it starts has no Claude Code to go to: it is kept for the session and sent once one runs.
        chat::with(|c| (c.input, c.state, c.choice_due) = (None, Run::Starting, false));
        let kept = std::rc::Rc::new(std::cell::RefCell::new(crate::prefs::Choices::new()));
        let heard = kept.clone();
        crate::prefs::session_choice().on_change(move |choices| *heard.borrow_mut() = choices.clone());
        chat::pick_model("opus");
        assert!(chat::with(|c| c.choice_due));
        assert_eq!(kept.borrow()["abc"]["model"], "opus");
        on_old(false);
        read();
        assert_eq!(started(), 1, "a Claude Code that still says the old version isn't started again every minute");
    }

    #[cfg(feature = "chat")]
    #[test]
    fn the_header_pill_is_muted_when_up_to_date_and_a_warn_button_when_a_newer_one_is_out() {
        let known = State { current: Some("2.1.329".into()), latest: Some("2.1.329".into()), ..State::default() };
        let ok = pill_of(known.clone(), false).unwrap();
        assert!(ok.contains("Claude Code 2.1.329") && ok.contains("Up to date") && !ok.contains("Button"), "{ok}");
        let newer = pill_of(State { latest: Some("2.1.331".into()), ..known.clone() }, false).unwrap();
        assert!(
            newer.contains("Update to 2.1.331") && newer.contains("\"warn\"") && newer.contains("Button") && newer.contains("until they restart"),
            "{newer}"
        );
        let unknown = pill_of(State { latest: None, ..known.clone() }, false).unwrap();
        assert!(unknown.contains("Claude Code 2.1.329") && unknown.contains("could not be read") && !unknown.contains("Button"), "{unknown}");
        assert_eq!(pill_of(State::default(), false), None);
    }

    #[cfg(feature = "chat")]
    #[test]
    fn the_header_pill_is_busy_while_it_updates_and_then_says_how_it_went() {
        let known = State { current: Some("2.1.329".into()), latest: Some("2.1.331".into()), ..State::default() };
        let busy = pill_of(State { upgrading: true, ..known.clone() }, false).unwrap();
        assert!(busy.contains("Updating") && busy.contains("\"disabled\":true"), "{busy}");
        let done =
            pill_of(State { current: Some("2.1.331".into()), outcome: Some(Ok("Successfully updated to 2.1.331".into())), ..known.clone() }, false).unwrap();
        assert!(done.contains("Updated to 2.1.331") && done.contains("until they restart") && !done.contains("Button"), "{done}");
        let failed = pill_of(State { outcome: Some(Err("EACCES".into())), ..known }, false).unwrap();
        assert!(failed.contains("Update failed") && failed.contains("EACCES") && failed.contains("danger"), "{failed}");
    }

    #[cfg(feature = "chat")]
    #[test]
    fn narrow_the_header_pill_keeps_only_an_update_and_its_result() {
        let known = State { current: Some("2.1.329".into()), latest: Some("2.1.329".into()), ..State::default() };
        assert_eq!(pill_of(known.clone(), true), None);
        assert_eq!(pill_of(State { latest: None, ..known.clone() }, true), None);
        let newer = pill_of(State { latest: Some("2.1.331".into()), ..known.clone() }, true).unwrap();
        assert!(newer.contains("\"text\":\"Update\"") && !newer.contains("Update to") && newer.contains("Button"), "{newer}");
        let done = pill_of(State { outcome: Some(Ok("done".into())), ..known }, true).unwrap();
        assert!(done.contains("\"text\":\"Updated\"") && !done.contains("\"text\":\"Updated to"), "the version is in the tooltip only: {done}");
    }

    #[cfg(feature = "chat")]
    #[test]
    fn the_header_pill_button_runs_claude_upgrade() {
        STATE.with(|kept| *kept.borrow_mut() = State { current: Some("2.1.329".into()), latest: Some("2.1.331".into()), ..State::default() });
        let calls = std::rc::Rc::new(RefCell::new(Vec::<String>::new()));
        let seen = calls.clone();
        host::testing::answer(move |_, params| {
            let args: Vec<&str> = params["args"].as_array().unwrap().iter().map(|arg| arg.as_str().unwrap()).collect();
            seen.borrow_mut().push(args.join(" "));
            Ok(json!({ "code": 0, "stdout": "2.1.331 (Claude Code)\n", "stderr": "" }))
        });
        let (tree, handlers) = wings_plugin::ui::export(vec![pill(false, None, None).unwrap()]);
        let click = tree[0]["props"]["onClick"].as_str().expect("the pill has a click");
        assert!(handlers.call(click, &json!({})));
        wings_plugin::task::block_on(async {});
        assert_eq!(*calls.borrow(), ["upgrade", "--version"]);
    }
}

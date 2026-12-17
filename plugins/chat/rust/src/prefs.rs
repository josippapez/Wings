//! What you set for every chat, kept in the plugin's storage: the page in Wings Settings (`settings_page.rs`) changes
//! it, and each chat page reads it. They are not a chat's own, so a new chat and another tab follow them too.

use serde_json::{Value, json};
use wings_plugin::settings::Setting;

use crate::{folds::Kind, session::MODES};

/// The agent your last chat sent its first message to, as its `<plugin>/<id>` provider: the one a new chat starts with. Kept when
/// a first message goes, not when the picker changes, so a pick you never used doesn't stay.
pub const LAST_AGENT: &str = "last-agent";

pub fn last_agent() -> Setting<String> {
    Setting::new(LAST_AGENT, String::new(), |stored| stored.as_str().map(str::to_owned), |agent| json!(agent))
}

/// The permission mode a chat starts in.
pub const MODE: &str = "default-mode";
/// Every run of tool calls shows open with each call's output, as Claude Code's own verbose transcript does.
pub const DETAILED: &str = "detailed-output";

/// Claude is told to pause in every Claude Code session when your plan's usage nears its limit (`plan_limit.rs`).
pub const PAUSE_NEAR_LIMIT: &str = "pause-near-limit";

pub fn pause_near_limit() -> Setting<bool> {
    Setting::boolean(PAUSE_NEAR_LIMIT, true)
}

/// A chat stops Claude's turn, as its Stop button does, when your plan's usage nears its limit (`plan_limit::stop_for`).
pub const STOP_NEAR_LIMIT: &str = "stop-near-limit";

pub fn stop_near_limit() -> Setting<bool> {
    Setting::boolean(STOP_NEAR_LIMIT, false)
}

/// The share of a limit (percent) at which Claude is told to pause, and at which a chat stops its turn.
pub const PAUSE_AT: &str = "pause-at";
pub const STOP_AT: &str = "stop-at";
pub const LIMIT_SHARES: [(&str, &str); 5] = [("70", "70%"), ("80", "80%"), ("90", "90%"), ("95", "95%"), ("100", "100%")];

fn share_of(stored: &Value) -> Option<String> {
    stored.as_str().filter(|share| LIMIT_SHARES.iter().any(|(value, _)| value == share)).map(str::to_owned)
}

pub fn pause_at() -> Setting<String> {
    Setting::new(PAUSE_AT, "90".to_owned(), share_of, |share| json!(share))
}

pub fn stop_at() -> Setting<String> {
    Setting::new(STOP_AT, "90".to_owned(), share_of, |share| json!(share))
}

/// The percent a value of those settings stands for.
pub fn percent(share: &str) -> f64 {
    share.parse().unwrap_or(90.0)
}

/// The share an account has of its own, where it differs from the shared `PAUSE_AT`/`STOP_AT`: by the account's name ("" for
/// the default account), each `{ "pause": "80", "stop": "95" }` with only the ones set. With more than one account Settings
/// shows a row for each (`settings_page.rs`).
pub const ACCOUNT_AT: &str = "account-at";
/// The model and effort you last picked in a chat, by Claude Code account, which a new chat under that account starts on.
pub const MODEL_CHOICE: &str = "model-choice";

/// Which of an account's two shares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limit {
    Pause,
    Stop,
}

impl Limit {
    fn key(self) -> &'static str {
        match self {
            Limit::Pause => "pause",
            Limit::Stop => "stop",
        }
    }
}

/// An account's own value that turns the limit off for it, whatever the shared one is.
pub const OFF: &str = "off";

pub type AccountShares = std::collections::BTreeMap<String, std::collections::BTreeMap<String, String>>;

fn account_shares_of(stored: &Value) -> Option<AccountShares> {
    let accounts = stored.as_object()?;
    Some(
        accounts
            .iter()
            .map(|(name, shares)| {
                let valid = shares.as_object().into_iter().flatten().filter_map(|(key, share)| Some((key.clone(), share_of(share).or_else(|| (share.as_str() == Some(OFF)).then(|| OFF.to_owned()))?))).collect();
                (name.clone(), valid)
            })
            .collect(),
    )
}

pub fn account_at() -> Setting<AccountShares> {
    Setting::new(ACCOUNT_AT, AccountShares::new(), account_shares_of, |shares| json!(shares))
}

/// The share `account` (None for the default one) has of its own for `limit`, if it was picked.
pub fn own_share(shares: &AccountShares, account: Option<&str>, limit: Limit) -> Option<String> {
    shares.get(account.unwrap_or_default())?.get(limit.key()).cloned()
}

/// The percent of `limit` an account is held to, or None when it is off for it: its own pick when there is one ("off", or a
/// share), else the shared one (`shared_on`, the shared checkbox, and `shared`, a value of `pause_at()` or `stop_at()`).
pub fn percent_for(shares: &AccountShares, account: Option<&str>, limit: Limit, shared_on: bool, shared: &str) -> Option<f64> {
    match own_share(shares, account, limit) {
        Some(own) if own == OFF => None,
        Some(own) => Some(percent(&own)),
        None => shared_on.then(|| percent(shared)),
    }
}

/// `percent_for` from what is kept.
pub fn pause_percent(account: Option<&str>) -> Option<f64> {
    percent_for(&account_at().get(), account, Limit::Pause, pause_near_limit().get(), &pause_at().get())
}

pub fn stop_percent(account: Option<&str>) -> Option<f64> {
    percent_for(&account_at().get(), account, Limit::Stop, stop_near_limit().get(), &stop_at().get())
}

/// Keeps `share` as `account`'s own for `limit`, or None to follow the shared one again.
pub fn set_own_share(account: Option<&str>, limit: Limit, share: Option<String>) {
    let mut shares = account_at().get();
    let own = shares.entry(account.unwrap_or_default().to_owned()).or_default();
    match share {
        Some(share) => drop(own.insert(limit.key().to_owned(), share)),
        None => drop(own.remove(limit.key())),
    }
    shares.retain(|_, own| !own.is_empty());
    drop(account_at().set(shares));
}

/// Whether each account is signed in to claude.ai, by its web view's key (`artifact::account_key`), as the `artifact` view
/// last saw it: Settings shows Sign in or Open claude.ai from it. An account the view never loaded a page of isn't in it.
pub const CLAUDE_AI_SIGNED_IN: &str = "claude-ai-signed-in";

pub type SignedIn = std::collections::BTreeMap<String, bool>;

pub fn claude_ai_signed_in() -> Setting<SignedIn> {
    Setting::new(
        CLAUDE_AI_SIGNED_IN,
        SignedIn::new(),
        |stored| Some(stored.as_object()?.iter().filter_map(|(key, on)| Some((key.clone(), on.as_bool()?))).collect()),
        |kept| json!(kept),
    )
}

/// Keeps what the `artifact` view saw of the account `key`, writing only when it differs from what is kept.
pub fn note_claude_ai(key: &str, signed_in: bool) {
    let mut kept = claude_ai_signed_in().get();
    if kept.insert(key.to_owned(), signed_in) != Some(signed_in) {
        drop(claude_ai_signed_in().set(kept));
    }
}

/// What `MODEL_CHOICE` keeps: by account name ("" for the default account), its `model` and `effort`.
pub type Choices = std::collections::BTreeMap<String, std::collections::BTreeMap<String, String>>;

pub fn model_choice() -> Setting<Choices> {
    Setting::new(MODEL_CHOICE, Choices::new(), |stored| serde_json::from_value(stored.clone()).ok(), |choices| json!(choices))
}

/// Keeps `value` as `account`'s (None for the default one) `model` or `effort`.
pub fn keep_choice(account: Option<&str>, key: &str, value: &str) {
    let mut choices = model_choice().get();
    choices.entry(account.unwrap_or_default().to_owned()).or_default().insert(key.to_owned(), value.to_owned());
    drop(model_choice().set(choices));
}

/// What `SESSION_CHOICE` keeps: by session id, its `model` and `effort`, which a chat resuming it comes back on.
pub const SESSION_CHOICE: &str = "session-choice";

pub fn session_choice() -> Setting<Choices> {
    Setting::new(SESSION_CHOICE, Choices::new(), |stored| serde_json::from_value(stored.clone()).ok(), |choices| json!(choices))
}

/// Keeps `value` as session `id`'s `model` or `effort`.
pub fn keep_session_choice(id: &str, key: &str, value: &str) {
    let mut choices = session_choice().get();
    choices.entry(id.to_owned()).or_default().insert(key.to_owned(), value.to_owned());
    drop(session_choice().set(choices));
}

/// Every new chat turns Remote Control on as it starts (`remote.rs`), so you can go on with it on claude.ai or in the Claude
/// app.
/// Whether a subagent's report to the chat starts folded to its first line. Off: a report shows in full, in every view
/// mode, as Claude Code says to show it.
pub fn fold_reports() -> Setting<bool> {
    Setting::boolean("fold-reports", false)
}

/// Claude gets Claude Code's checklist tools (TaskCreate and the rest), which the chat shows as its checklist card. Claude
/// Code gives them only to older models unless this asks for them.
pub fn checklist() -> Setting<bool> {
    Setting::boolean("checklist", true)
}

pub const REMOTE_ON_START: &str = "remote-on-start";

pub fn remote_on_start() -> Setting<bool> {
    Setting::boolean(REMOTE_ON_START, true)
}

/// The session panel shows, in every chat.
pub const SIDE_PANEL: &str = "side-panel";

/// What lies behind the conversation, in every chat (Ember haze unless you pick another): the page's plain ground, or a slow
/// shader Wings draws there (`backdrop: "gradient:<preset>"` on the page, `ember`, `ink`, `contour`, `dither` (Wings 0.2.186) and
/// `sunrise`, `low-mist`, `marble`, `terraces` and `ember-pixels` (the Wings after it); an older Wings draws the plain ground
/// for a look it doesn't have). A value saved before them still
/// stands for a look: a pixel pattern is Dither dusk, any old gradient Ember haze (`background_of`).
pub const BACKGROUND: &str = "background";
pub const BACKGROUNDS: [(&str, &str); 10] = [
    ("plain", "Plain"),
    ("gradient:ember", "Ember haze"),
    ("gradient:ink", "Ink current"),
    ("gradient:contour", "Contour drift"),
    ("gradient:dither", "Dither dusk"),
    ("gradient:sunrise", "Sunrise"),
    ("gradient:low-mist", "Low mist"),
    ("gradient:marble", "Marble"),
    ("gradient:terraces", "Terraces"),
    ("gradient:ember-pixels", "Ember pixels"),
];

/// How big the conversation's text is, in every chat.
pub const TEXT_SIZE: &str = "text-size";
pub const TEXT_SIZES: [(&str, &str); 3] = [("small", "Small"), ("default", "Default"), ("large", "Large")];

/// A mode the chat knows, else the stored value is ignored and Claude Code's own default stands.
fn mode_of(stored: &Value) -> Option<String> {
    stored.as_str().filter(|mode| MODES.iter().any(|(value, _)| value == mode)).map(str::to_owned)
}

pub fn mode() -> Setting<String> {
    Setting::new(MODE, "default".to_owned(), mode_of, |mode| json!(mode))
}

pub fn side_panel() -> Setting<bool> {
    Setting::boolean(SIDE_PANEL, true)
}

/// The card of where the chat works is open, in every chat (`place::toggle`).
pub fn place_card() -> Setting<bool> {
    Setting::boolean("place-card", false)
}

/// Whether the session panel, while it shows in the chat, is collapsed to a slim rail (true) or open (false). Unset until
/// you press the panel's own collapse or expand button: then a narrow tab, where the panel would cover the conversation,
/// starts with the rail and a wide one with the panel open.
pub const SIDE_RAIL: &str = "side-rail";

pub fn side_rail() -> Setting<Option<bool>> {
    Setting::new(SIDE_RAIL, None, |stored| Some(stored.as_bool()), |rail| json!(rail))
}

/// How wide the conversation's column is, in every chat: as a page meant for reading (760 points), wider (1000), or all
/// the room the tab and the panels leave (`view::Width`).
pub const CHAT_WIDTH: &str = "chat-width";
pub const CHAT_WIDTHS: [(&str, &str); 3] = [("reading", "Reading"), ("wide", "Wide"), ("full", "Full")];

fn chat_width_of(stored: &Value) -> Option<String> {
    stored.as_str().filter(|width| CHAT_WIDTHS.iter().any(|(value, _)| value == width)).map(str::to_owned)
}

pub fn chat_width() -> Setting<String> {
    Setting::new(CHAT_WIDTH, "reading".to_owned(), chat_width_of, |width| json!(width))
}


/// The header's ring shows the usage numbers beside it: this chat's context and the 5-hour and weekly limits.
pub fn usage_in_ring() -> Setting<bool> {
    Setting::boolean("usage-in-ring", false)
}

/// The background a stored value stands for: one of the list, else, for a value saved before the shaders, the look that
/// replaced it (any pixel pattern is `gradient:dither`, any old gradient `gradient:ember`), else none.
fn background_of(stored: &Value) -> Option<String> {
    let kind = stored.as_str()?;
    let kind = match kind {
        "pixels" => "gradient:dither",
        _ if kind.starts_with("pixels:") => "gradient:dither",
        _ if kind.starts_with("gradient:") && !BACKGROUNDS.iter().any(|(value, _)| *value == kind) => "gradient:ember",
        _ => kind,
    };
    BACKGROUNDS.iter().any(|(value, _)| *value == kind).then(|| kind.to_owned())
}

pub fn background() -> Setting<String> {
    Setting::new(BACKGROUND, "gradient:ember".to_owned(), background_of, |kind| json!(kind))
}

/// Whether you have seen, or put away, the hint under a new chat's prompt that Settings can turn the background plain.
pub fn background_hint_seen() -> Setting<bool> {
    Setting::boolean("background-hint-seen", false)
}

/// The page's `backdrop` for a value of the background setting: none for the plain ground, else the value itself.
pub fn backdrop(kind: &str) -> Option<String> {
    (kind != "plain").then(|| kind.to_owned())
}

/// The login's end you put away, and how close it was (`signin::ending_line`): closer, it shows again.
pub fn login_hidden() -> Setting<String> {
    Setting::new("login-hidden", String::new(), |stored| stored.as_str().map(str::to_owned), |key| json!(key))
}

/// Diffs in the chat (a permission card's, a finished edit's) show the old lines on the left and the new on the right, in every
/// chat. Off, they are one column.
pub const DIFF_SPLIT: &str = "diff-split";

pub fn diff_split() -> Setting<bool> {
    Setting::boolean(DIFF_SPLIT, false)
}

/// A long line of a reply's code wraps, in every chat. Off, it stays whole and the block scrolls sideways.
pub const WRAP_CODE: &str = "wrap-code";

pub fn wrap_code() -> Setting<bool> {
    Setting::boolean(WRAP_CODE, false)
}

/// The session panel's sections you folded, by key (`view::fold`): one list for every chat, so a section stays as you left
/// it across chats and restarts. Empty reads as all open.
pub const PANEL_CLOSED: &str = "panel-closed";

fn closed_of(stored: &Value) -> Option<Vec<String>> {
    stored.as_array().map(|keys| keys.iter().filter_map(Value::as_str).map(str::to_owned).collect())
}

pub fn panel_closed() -> Setting<Vec<String>> {
    Setting::new(PANEL_CLOSED, Vec::new(), closed_of, |keys| json!(keys))
}

pub fn detailed() -> Setting<bool> {
    Setting::boolean(DETAILED, false)
}

/// What Claude thought shows open, with tool calls as they are: Claude Code's Thinking view mode (`view_mode.rs`). The other
/// modes are `DETAILED` off (Normal) and on (Verbose).
pub const THINKING: &str = "show-thinking";

pub fn thinking() -> Setting<bool> {
    Setting::boolean(THINKING, false)
}

/// Whether a kind of fold starts open in Detailed (`folds.rs`): on, as Detailed has always opened everything.
pub fn opens(kind: Kind) -> Setting<bool> {
    Setting::boolean(kind.key(), true)
}

fn text_size_of(stored: &Value) -> Option<String> {
    stored.as_str().filter(|size| TEXT_SIZES.iter().any(|(value, _)| value == size)).map(str::to_owned)
}

pub fn text_size() -> Setting<String> {
    Setting::new(TEXT_SIZE, "default".to_owned(), text_size_of, |size| json!(size))
}

/// What a text size multiplies the conversation's text by.
pub fn scale_of(size: &str) -> f32 {
    match size {
        "small" => 0.9,
        "large" => 1.2,
        _ => 1.0,
    }
}

/// The text size Wings' font keys take `size` to while a chat has the keyboard: one size up or down, held at the ends,
/// or back to the default.
pub fn stepped(size: &str, step: &str) -> &'static str {
    let at = TEXT_SIZES.iter().position(|(value, _)| *value == size).unwrap_or(1);
    let to = match step {
        "bigger" => (at + 1).min(TEXT_SIZES.len() - 1),
        "smaller" => at.saturating_sub(1),
        _ => 1,
    };
    TEXT_SIZES[to].0
}

/// Cmd-Option-+, Cmd-Option-- and Cmd-Option-0 in a chat, as the page's `onTextScale` hears them: the text size of every chat, as in Settings.
pub fn step_text_size(step: &str) {
    drop(text_size().set(stepped(&text_size().get(), step).to_owned()));
}

/// When Claude gets its tools: as Claude Code's own settings say, all at the start, all at the start while they fit in a
/// tenth of its context and searched for above that (`auto`), or as it needs them, when it searches for them. For every chat, and for the chats of one project, by its id.
pub const TOOLS: &str = "tools";
pub const PROJECT_TOOLS: &str = "project-tools";
pub const TOOL_LOADS: [(&str, &str); 4] = [("default", "Claude Code decides"), ("start", "At the start"), ("fit", "While they fit"), ("needed", "As needed")];

pub type ProjectTools = std::collections::BTreeMap<String, String>;

fn tools_of(stored: &Value) -> Option<String> {
    stored.as_str().filter(|load| TOOL_LOADS.iter().any(|(value, _)| value == load)).map(str::to_owned)
}

pub fn tools() -> Setting<String> {
    Setting::new(TOOLS, "default".to_owned(), tools_of, |load| json!(load))
}

pub fn project_tools() -> Setting<ProjectTools> {
    let read = |stored: &Value| Some(stored.as_object()?.iter().filter_map(|(id, load)| Some((id.clone(), tools_of(load)?))).collect());
    Setting::new(PROJECT_TOOLS, ProjectTools::new(), read, |tools| json!(tools))
}

/// Keeps `load` as the project's own, or an empty one to follow every chat's again.
pub fn set_project_tools(id: &str, load: &str) {
    let mut tools = project_tools().get();
    match load {
        "" => drop(tools.remove(id)),
        load => drop(tools.insert(id.to_owned(), load.to_owned())),
    }
    drop(project_tools().set(tools));
}

/// A command kept for a folder, which the card of where the chat works runs in a terminal beside the chat (`place.rs`).
#[derive(Clone, Debug, PartialEq)]
pub struct Script {
    pub name: String,
    pub command: String,
}

/// The project scripts, by the folder they were added in.
pub const PROJECT_SCRIPTS: &str = "project-scripts";

pub type ProjectScripts = std::collections::BTreeMap<String, Vec<Script>>;

fn scripts_read(stored: &Value) -> Option<ProjectScripts> {
    let script = |entry: &Value| Some(Script { name: entry["name"].as_str()?.to_owned(), command: entry["command"].as_str()?.to_owned() });
    Some(stored.as_object()?.iter().map(|(folder, list)| (folder.clone(), list.as_array().into_iter().flatten().filter_map(script).collect())).collect())
}

fn scripts_write(all: &ProjectScripts) -> Value {
    Value::Object(all.iter().map(|(folder, list)| (folder.clone(), json!(list.iter().map(|script| json!({ "name": script.name, "command": script.command })).collect::<Vec<_>>()))).collect())
}

pub fn project_scripts() -> Setting<ProjectScripts> {
    Setting::new(PROJECT_SCRIPTS, ProjectScripts::new(), scripts_read, scripts_write)
}

/// What a chat in the folder `cwd` sets Claude Code's `ENABLE_TOOL_SEARCH` to as it starts: the choice of the project it is in,
/// else every chat's. A worktree goes by the project it is one of. None leaves Claude Code's own setting.
pub fn tool_search(all: &str, own: &ProjectTools, projects: &[Value], cwd: &str) -> Option<&'static str> {
    let holds = |path: &str| cwd == path || cwd.strip_prefix(path.trim_end_matches('/')).is_some_and(|rest| rest.starts_with('/'));
    let project = projects.iter().filter(|project| project["path"].as_str().is_some_and(holds)).max_by_key(|project| project["path"].as_str().map_or(0, str::len));
    let id = project.and_then(|project| project["parentId"].as_str().or(project["id"].as_str()));
    match id.and_then(|id| own.get(id)).map_or(all, String::as_str) {
        "start" => Some("false"),
        "fit" => Some("auto"),
        "needed" => Some("true"),
        _ => None,
    }
}

/// The mode to ask Claude Code for as a chat starts. None while it is Claude Code's own default, which it starts in.
pub fn start_mode() -> Option<String> {
    Some(mode().get()).filter(|mode| mode != "default")
}

/// Whether a fold shows open: Compact folds everything and Detailed opens everything, and each click on one flips that.
pub fn is_open(detailed: bool, clicked: bool) -> bool {
    detailed != clicked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chat_starts_in_claude_codes_own_mode_unless_you_picked_another() {
        // Outside Wings nothing is kept, so nothing is picked.
        assert_eq!(start_mode(), None);
        assert!(!detailed().get());
        assert_eq!(mode_of(&json!("auto")).as_deref(), Some("auto"));
        assert_eq!(mode_of(&json!("bypassEverything")), None);
        assert_eq!(mode_of(&json!(3)), None);
    }

    #[test]
    fn a_chat_loads_its_tools_as_its_project_says_and_a_worktree_as_the_project_it_is_one_of() {
        let projects = [
            json!({ "id": "/w/shop", "path": "/w/shop" }),
            json!({ "id": "/w/shop/api", "path": "/w/shop/api" }),
            json!({ "id": "/w/trees/fix", "path": "/w/trees/fix", "parentId": "/w/shop" }),
        ];
        let own = ProjectTools::from([("/w/shop".into(), "start".into()), ("/w/shop/api".into(), "default".into())]);
        let search = |all: &str, cwd: &str| tool_search(all, &own, &projects, cwd);
        assert_eq!(search("needed", "/w/shop"), Some("false"));
        assert_eq!(search("needed", "/w/shop/src"), Some("false"));
        assert_eq!(search("needed", "/w/trees/fix"), Some("false"));
        assert_eq!(search("needed", "/w/shop/api"), None, "its own choice is Claude Code's");
        assert_eq!(search("needed", "/w/shopping"), Some("true"), "another folder, as every chat");
        assert_eq!(search("default", "/w/other"), None);
        assert_eq!(search("fit", "/w/other"), Some("auto"), "at the start while they fit in a tenth of the context");
    }

    #[test]
    fn the_chat_is_as_wide_as_for_reading_unless_you_picked_otherwise() {
        assert_eq!(chat_width().get(), "reading");
        assert_eq!(chat_width_of(&json!("full")).as_deref(), Some("full"));
        assert_eq!(chat_width_of(&json!("huge")), None);
    }

    #[test]
    fn the_background_is_ember_haze_unless_you_picked_another_and_a_change_reaches_the_chats() {
        assert_eq!(background().get(), "gradient:ember");
        assert_eq!(backdrop(&background().get()).as_deref(), Some("gradient:ember"));
        assert!(!background_hint_seen().get());
        assert_eq!(background_of(&json!("plain")).as_deref(), Some("plain"));
        for (kind, _) in BACKGROUNDS {
            assert_eq!(background_of(&json!(kind)).as_deref(), Some(kind), "a listed look stands for itself");
        }
        // What was saved before the shaders: every pixel pattern is Dither dusk, every old gradient Ember haze.
        for old in ["pixels", "pixels:rain", "pixels:checker", "pixels:embers", "pixels:mono", "pixels:ocean", "pixels:meadow", "pixels:dusk", "pixels:blocks", "pixels:bayer", "pixels:grain", "pixels:grain-lagoon", "pixels:snow"] {
            assert_eq!(background_of(&json!(old)).as_deref(), Some("gradient:dither"), "{old}");
        }
        for old in ["halo", "pensive", "mint", "interstella", "nighty-night", "topo", "flow", "grid", "dots", "silk", "cells", "moire", "aurora"] {
            assert_eq!(background_of(&json!(format!("gradient:{old}"))).as_deref(), Some("gradient:ember"), "{old}");
        }
        assert_eq!(background_of(&json!("aurora")), None);
        assert_eq!(background_of(&json!(true)), None);
        assert_eq!(backdrop("gradient:dither").as_deref(), Some("gradient:dither"));
        // The five newer looks are saved and read back as they are.
        for kind in ["gradient:sunrise", "gradient:low-mist", "gradient:marble", "gradient:terraces", "gradient:ember-pixels"] {
            assert_eq!(background_of(&json!(kind)).as_deref(), Some(kind), "{kind}");
            assert_eq!(backdrop(kind).as_deref(), Some(kind), "{kind}");
        }
        assert_eq!(backdrop("plain"), None);
        // What a set stores (`json!(kind)`) reads back as it was, and a listener hears the set.
        let setting = background();
        let heard = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen = heard.clone();
        setting.on_change(move |kind| seen.borrow_mut().push(kind.clone()));
        setting.set("gradient:ink".to_owned()).unwrap();
        assert_eq!(*heard.borrow(), ["gradient:ink"]);
    }

    #[test]
    fn a_text_size_is_one_the_chat_knows_and_scales_the_text() {
        assert_eq!(text_size().get(), "default");
        assert_eq!(text_size_of(&json!("large")).as_deref(), Some("large"));
        assert_eq!(text_size_of(&json!("huge")), None);
        assert_eq!(text_size_of(&json!(1)), None);
        assert_eq!(scale_of("default"), 1.0);
        assert!(scale_of("small") < 1.0 && scale_of("large") > 1.0);
        assert_eq!(scale_of("anything else"), 1.0);
    }

    #[test]
    fn the_font_keys_step_the_text_size_and_stop_at_its_ends() {
        assert_eq!(stepped("default", "bigger"), "large");
        assert_eq!(stepped("large", "bigger"), "large");
        assert_eq!(stepped("default", "smaller"), "small");
        assert_eq!(stepped("small", "smaller"), "small");
        assert_eq!(stepped("large", "reset"), "default");
    }

    #[test]
    fn the_folded_panel_sections_read_back_as_a_list_of_keys_and_anything_else_as_none_folded() {
        assert_eq!(closed_of(&json!(["tasks", "refs", 3])), Some(vec!["tasks".to_owned(), "refs".to_owned()]));
        assert_eq!(closed_of(&json!("tasks")), None);
        assert!(panel_closed().get().is_empty());
    }

    #[test]
    fn an_account_follows_the_shared_share_unless_it_has_its_own() {
        let mut shares = AccountShares::new();
        assert_eq!(percent_for(&shares, Some("work"), Limit::Pause, true, "90"), Some(90.0));
        shares.entry("work".to_owned()).or_default().insert("pause".to_owned(), "70".to_owned());
        shares.entry(String::new()).or_default().insert("stop".to_owned(), "100".to_owned());
        // The account's own wins for it, and only for the limit it set.
        assert_eq!(percent_for(&shares, Some("work"), Limit::Pause, true, "90"), Some(70.0));
        assert_eq!(percent_for(&shares, Some("work"), Limit::Stop, true, "95"), Some(95.0));
        // Other accounts fall back to the shared one; the default account is kept under "".
        assert_eq!(percent_for(&shares, Some("home"), Limit::Pause, true, "90"), Some(90.0));
        assert_eq!(percent_for(&shares, None, Limit::Stop, true, "80"), Some(100.0));
        assert_eq!(percent_for(&shares, None, Limit::Pause, true, "80"), Some(80.0));
        // What is kept reads back, dropping shares that are not one of the listed, and keeping "off".
        let read = account_shares_of(&json!({ "work": { "pause": "70", "stop": "55" }, "": 3 })).unwrap();
        assert_eq!(own_share(&read, Some("work"), Limit::Pause).as_deref(), Some("70"));
        assert_eq!(own_share(&read, Some("work"), Limit::Stop), None);
        assert_eq!(account_shares_of(&json!("x")), None);
        let read = account_shares_of(&json!({ "work": { "pause": "off" } })).unwrap();
        assert_eq!(own_share(&read, Some("work"), Limit::Pause).as_deref(), Some("off"));
    }

    #[test]
    fn an_account_can_turn_a_limit_off_or_on_whatever_the_shared_one_is() {
        let mut shares = AccountShares::new();
        // Following: the shared one's on/off and percent, both ways.
        assert_eq!(percent_for(&shares, Some("work"), Limit::Pause, true, "95"), Some(95.0));
        assert_eq!(percent_for(&shares, Some("work"), Limit::Pause, false, "95"), None);
        shares.entry("work".to_owned()).or_default().insert("pause".to_owned(), OFF.to_owned());
        shares.entry("work".to_owned()).or_default().insert("stop".to_owned(), "80".to_owned());
        // Off wins over the shared one being on; a percent wins over it being off.
        assert_eq!(percent_for(&shares, Some("work"), Limit::Pause, true, "95"), None);
        assert_eq!(percent_for(&shares, Some("work"), Limit::Stop, false, "95"), Some(80.0));
        // Another account still follows.
        assert_eq!(percent_for(&shares, Some("home"), Limit::Pause, true, "95"), Some(95.0));
    }

    #[test]
    fn a_click_flips_what_the_output_setting_shows() {
        assert!(!is_open(false, false));
        assert!(is_open(false, true));
        assert!(is_open(true, false));
        assert!(!is_open(true, true));
    }

    #[test]
    fn project_scripts_are_kept_by_folder_and_read_back() {
        let mut all = ProjectScripts::new();
        all.insert("/work/shop".into(), vec![Script { name: "Check".into(), command: "make check".into() }]);
        let kept = scripts_write(&all);
        assert_eq!(kept, json!({ "/work/shop": [{ "name": "Check", "command": "make check" }] }));
        assert_eq!(scripts_read(&kept), Some(all));
        assert_eq!(scripts_read(&json!("x")), None);
    }
}
